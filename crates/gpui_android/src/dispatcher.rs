//! Worker pool, timer thread and main-thread queue. The main queue is drained by the
//! event loop in `platform.rs`; `AndroidAppWaker` interrupts `poll_events` when work arrives.

use android_activity::AndroidAppWaker;
use gpui::{PlatformDispatcher, Priority, RunnableVariant, profiler};
use parking_lot::{Condvar, Mutex};
use std::{
    cmp::Ordering,
    collections::{BinaryHeap, VecDeque},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

const MIN_THREADS: usize = 2;

/// Two-level FIFO (high priority first); `gpui`'s own priority queue is not exported on Android.
pub(crate) struct Queue {
    items: Mutex<[VecDeque<RunnableVariant>; 2]>,
    condvar: Condvar,
}

impl Queue {
    fn new() -> Arc<Self> {
        Arc::new(Self { items: Mutex::default(), condvar: Condvar::new() })
    }

    fn push(&self, priority: Priority, r: RunnableVariant) {
        let lane = usize::from(!matches!(priority, Priority::High | Priority::RealtimeAudio));
        self.items.lock()[lane].push_back(r);
        self.condvar.notify_one();
    }

    pub fn try_pop(&self) -> Option<RunnableVariant> {
        self.items.lock().iter_mut().find_map(VecDeque::pop_front)
    }

    fn pop_blocking(&self) -> RunnableVariant {
        let mut g = self.items.lock();
        loop {
            if let Some(r) = g.iter_mut().find_map(VecDeque::pop_front) {
                return r;
            }
            self.condvar.wait(&mut g);
        }
    }
}


struct TimerEntry {
    due: Instant,
    seq: u64,
    runnable: RunnableVariant,
}
impl PartialEq for TimerEntry {
    fn eq(&self, o: &Self) -> bool {
        self.due == o.due && self.seq == o.seq
    }
}
impl Eq for TimerEntry {}
impl PartialOrd for TimerEntry {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for TimerEntry {
    // Reversed: earliest due time on top of the max-heap.
    fn cmp(&self, o: &Self) -> Ordering {
        o.due.cmp(&self.due).then_with(|| o.seq.cmp(&self.seq))
    }
}

#[derive(Default)]
struct Timers {
    state: Mutex<(BinaryHeap<TimerEntry>, u64)>,
    condvar: Condvar,
}

fn run(runnable: RunnableVariant) {
    let (location, spawned) = (runnable.metadata().location, runnable.metadata().spawned);
    profiler::update_running_task(spawned, location);
    runnable.run();
    profiler::save_task_timing();
}

pub(crate) struct AndroidDispatcher {
    background: Arc<Queue>,
    main: Arc<Queue>,
    timers: Arc<Timers>,
    waker: AndroidAppWaker,
    main_thread: thread::ThreadId,
}

impl AndroidDispatcher {
    /// Must be called on the thread that will run the event loop.
    pub fn new(waker: AndroidAppWaker) -> (Self, Arc<Queue>) {
        let (background, main) = (Queue::new(), Queue::new());
        let main_rx = main.clone();
        let n = thread::available_parallelism().map_or(MIN_THREADS, |n| n.get().max(MIN_THREADS));
        for i in 0..n {
            let rx = background.clone();
            thread::Builder::new()
                .name(format!("Worker-{i}"))
                .spawn(move || loop { run(rx.pop_blocking()) })
                .expect("spawn worker");
        }

        let timers = Arc::new(Timers::default());
        let t = timers.clone();
        let w = waker.clone();
        thread::Builder::new()
            .name("Timer".into())
            .spawn(move || {
                let mut guard = t.state.lock();
                loop {
                    let now = Instant::now();
                    match guard.0.peek().map(|e| e.due) {
                        Some(due) if due <= now => {
                            let e = guard.0.pop().unwrap();
                            drop(guard);
                            run(e.runnable);
                            w.wake();
                            guard = t.state.lock();
                        }
                        Some(due) => {
                            t.condvar.wait_until(&mut guard, due);
                        }
                        None => t.condvar.wait(&mut guard),
                    }
                }
            })
            .expect("spawn timer");

        let this = Self {
            background,
            main,
            timers,
            waker,
            main_thread: thread::current().id(),
        };
        (this, main_rx)
    }
}

impl PlatformDispatcher for AndroidDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.main_thread
    }

    fn dispatch(&self, runnable: RunnableVariant, priority: Priority) {
        self.background.push(priority, runnable);
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, priority: Priority) {
        self.main.push(priority, runnable);
        self.waker.wake();
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        let mut s = self.timers.state.lock();
        s.1 += 1;
        let seq = s.1;
        s.0.push(TimerEntry { due: Instant::now() + duration, seq, runnable });
        self.timers.condvar.notify_one();
    }

    fn spawn_realtime(&self, f: Box<dyn FnOnce() + Send>) {
        thread::spawn(move || {
            let mut p: libc::sched_param = unsafe { std::mem::zeroed() };
            p.sched_priority = 65;
            // SAFETY: valid thread handle and initialised sched_param.
            if unsafe { libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &p) } != 0 {
                log::warn!("failed to set realtime thread priority");
            }
            f();
        });
    }
}
