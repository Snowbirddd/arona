//! Drives the real browser window without a screen or web engine: every transition must settle,
//! nothing may redraw while idle, and motion "Off" must be instant.
//!
//! `cargo test --profile fast -p arona_ui --test motion -- --nocapture` prints the frame times
//! (layout and drawing on the CPU; the graphics card's share can't be measured here).

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arona_core::{AdblockEngine, BrowserData, DownloadEntry, TabId};
use arona_engine::{ParentWindowHandle, WebEngine, WebEvent, WebRect, WebViewConfig};
use arona_ui::peek_window::PeekMode;
use arona_ui::state::{DrawerTab, SettingsSection};
use arona_ui::{BrowserController, BrowserWindow, SharedBrowser};
use gpui::{Context, Entity, TestApp, TestAppWindow};

struct NoEngine(flume::Sender<WebEvent>, flume::Receiver<WebEvent>, Pages);

/// Where the engine was last told to put each page, and which pages count as loaded.
#[derive(Clone, Default)]
struct Pages {
    placed: Rc<std::cell::RefCell<std::collections::HashMap<TabId, (WebRect, bool)>>>,
    live: Rc<std::cell::RefCell<std::collections::HashSet<TabId>>>,
}

#[rustfmt::skip]
impl WebEngine for NoEngine {
    fn backend_name(&self) -> &'static str { "none" }
    fn event_receiver(&self) -> flume::Receiver<WebEvent> { self.1.clone() }
    fn is_environment_ready(&self) -> bool { let _ = &self.0; false }
    fn create_view(&self, _: ParentWindowHandle, _: WebViewConfig) -> Result<(), String> { Ok(()) }
    fn navigate(&self, _: TabId, _: &str) {}
    fn go_back(&self, _: TabId) {}
    fn go_forward(&self, _: TabId) {}
    fn reload(&self, _: TabId) {}
    fn set_bounds(&self, id: TabId, rect: WebRect, visible: bool) { self.2.placed.borrow_mut().insert(id, (rect, visible)); }
    fn focus_view(&self, _: TabId) {}
    fn toggle_maximize(&self, _: ParentWindowHandle) {}
    fn set_muted(&self, _: TabId, _: bool) {}
    fn set_zoom(&self, _: TabId, _: f64) {}
    fn execute_script(&self, _: TabId, _: &str) {}
    fn update_init_script(&self, _: TabId, _: &str) {}
    fn open_devtools(&self, _: TabId) {}
    fn find_in_page(&self, _: TabId, _: &str, _: bool) {}
    fn clear_find(&self, _: TabId) {}
    fn close_view(&self, _: TabId) {}
    fn update_adblock(&self, _: Arc<AdblockEngine>) {}
    fn has_view(&self, id: TabId) -> bool { self.2.live.borrow().contains(&id) }
    fn is_view_live(&self, _: TabId) -> bool { false }
    fn list_extensions(&self, _: &str) {}
    fn add_extension(&self, _: &str, _: &str) {}
    fn set_extension_enabled(&self, _: &str, _: &str, _: bool) {}
    fn remove_extension(&self, _: &str, _: &str) {}
}

struct Browser {
    window: TestAppWindow<BrowserWindow>,
    controller: Entity<BrowserController>,
    pages: Pages,
    dir: std::path::PathBuf,
    /// Never dropped: its leak check trips over a controller handle Arona keeps for the whole run.
    app: std::mem::ManuallyDrop<TestApp>,
}

const FRAME: Duration = Duration::from_millis(4);

impl Browser {
    fn open(name: &str, setup: impl FnOnce(&mut BrowserData)) -> Self {
        let dir = std::env::temp_dir().join(format!("arona-motion-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut data = BrowserData::default_workspace();
        for i in 0..40 {
            data.open_tab_in_active_space(format!("https://site{i}.example/"), format!("Tab number {i}"), i == 0);
        }
        for i in 0..12u64 {
            data.downloads.push(DownloadEntry {
                id: Default::default(),
                filename: format!("file{i}.zip"),
                url: format!("https://files.example/{i}"),
                started_at: Default::default(),
                save_path: String::new(),
                received_bytes: 1 << 20,
                total_bytes: 2 << 20,
                status: Default::default(),
                speed_bps: 0,
                cef_download_id: None,
                paused: false,
            });
        }
        // Real downloads never share an id.
        for (i, d) in data.downloads.iter_mut().enumerate() {
            d.id = format!("00000000-0000-0000-0000-{i:012}").parse().unwrap();
        }
        setup(&mut data);
        let store = dir.join("state.json");
        let blocker = Arc::new(data.adblock_build_job(false)());
        let mut app = TestApp::new();
        let pages = Pages::default();
        let engine_pages = pages.clone();
        let controller = app.new_entity(|_| {
            let (tx, rx) = flume::unbounded();
            BrowserController::new(data, store, Rc::new(NoEngine(tx, rx, engine_pages)), Arc::new(parking_lot::RwLock::new(blocker)))
        });
        app.set_global(SharedBrowser(controller.clone()));
        let root = controller.clone();
        let window = app.open_window(move |window, cx| BrowserWindow::new(root, window, cx));
        let mut b = Self { app: std::mem::ManuallyDrop::new(app), window, controller, pages, dir };
        b.window.draw();
        b.settle("start");
        b
    }

    fn act(&mut self, f: impl FnOnce(&mut BrowserController, &mut Context<BrowserController>)) {
        let c = self.controller.clone();
        self.app.update(|cx| c.update(cx, f));
    }

    /// Runs what the screen would run before its next frame; returns how much was waiting.
    fn next_frame(&mut self) -> usize {
        let window: gpui::AnyWindowHandle = self.window.handle().into();
        self.app.update(|cx| window.update(cx, |_, window, cx| window.simulate_next_frame(cx)).unwrap())
    }

    /// One frame at real speed; `None` when nothing asked for it. Otherwise its CPU time.
    fn frame(&mut self) -> Option<Duration> {
        std::thread::sleep(FRAME);
        self.app.advance_clock(FRAME);
        (self.next_frame() > 0).then(|| {
            let t = Instant::now();
            self.window.draw();
            t.elapsed()
        })
    }

    /// Plays frames until none was asked for during 200 ms, and returns their CPU times.
    fn settle(&mut self, what: &str) -> Vec<Duration> {
        let (mut costs, mut quiet) = (Vec::new(), 0);
        for _ in 0..2500 {
            match self.frame() {
                Some(cost) => {
                    costs.push(cost);
                    quiet = 0;
                }
                None => quiet += 1,
            }
            if quiet == 50 {
                return costs;
            }
        }
        panic!("{what}: still animating after {} frames", costs.len());
    }

    fn tab(&self, i: usize) -> TabId {
        self.app.read(|cx| self.controller.read(cx).data.active_space().unwrap().today[i])
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

type Step = (&'static str, fn(&mut Browser));

const STEPS: &[Step] = &[
    ("open a tab", |b| b.act(|c, cx| c.open_url_in_new_tab("https://new.example/".into(), true, cx))),
    ("close a tab", |b| {
        let t = b.tab(2);
        b.act(|c, cx| c.close_tab(t, cx));
    }),
    ("move a tab", |b| {
        let (t, before) = (b.tab(9), b.tab(1));
        b.act(|c, cx| c.move_tab_to_today(t, Some(before), cx));
    }),
    ("pin a tab", |b| {
        let t = b.tab(4);
        b.act(|c, cx| c.pin_tab(t, None, cx));
    }),
    ("switch Space", |b| {
        b.act(|c, cx| {
            let other = c.data.spaces.iter().map(|s| s.id).find(|id| *id != c.data.active_space_id).unwrap();
            c.switch_space(other, cx);
        });
        b.settle("other Space");
        b.act(|c, cx| {
            let first = c.data.spaces[0].id;
            c.switch_space(first, cx);
        });
    }),
    ("collapse and open the sidebar", |b| {
        b.act(|c, cx| c.toggle_sidebar(cx));
        b.settle("sidebar");
        b.act(|c, cx| c.toggle_sidebar(cx));
    }),
    ("open the Library drawer", |b| b.act(|c, cx| c.toggle_drawer(DrawerTab::Library, cx))),
    ("open Settings", |b| b.act(|c, cx| c.open_settings_page(Some(SettingsSection::General), cx))),
    ("change Settings section", |b| {
        b.act(|c, cx| c.open_settings_page(Some(SettingsSection::Appearance), cx));
    }),
    ("open Downloads", |b| b.act(|c, cx| c.open_downloads_page(cx))),
    ("remove a download", |b| {
        b.act(|c, cx| {
            c.data.downloads.remove(6);
            cx.notify();
        });
    }),
    ("show a message", |b| b.act(|c, cx| c.show_toast("Copied URL to clipboard", cx))),
];

#[test]
fn every_transition_settles_and_idle_means_idle() {
    let mut b = Browser::open("on", |_| {});
    println!("{:<32}{:>8}{:>10}{:>10}{:>10}", "transition", "frames", "median", "99%", "worst");
    for (name, step) in STEPS {
        step(&mut b);
        let mut costs = b.settle(name);
        costs.sort();
        let ms = |q: f64| costs.get(((costs.len() as f64 * q) as usize).min(costs.len().saturating_sub(1)))
            .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
        println!("{name:<32}{:>8}{:>8.2}ms{:>8.2}ms{:>8.2}ms", costs.len(), ms(0.5), ms(0.99), ms(1.0));
    }
    // Let messages run out first; then nothing may ask for a frame for a minute.
    for _ in 0..100 {
        b.app.advance_clock(Duration::from_millis(100));
    }
    b.settle("after the last message");
    let mut asked = 0;
    for _ in 0..600 {
        b.app.advance_clock(Duration::from_millis(100));
        asked += b.next_frame();
    }
    println!("frames asked for during 60 idle seconds: {asked}");
    assert_eq!(asked, 0, "redraws while idle");
}

#[test]
fn every_page_draws() {
    let mut b = Browser::open("pages", |_| {});
    for &section in SettingsSection::ALL {
        b.act(|c, cx| c.open_settings_page(Some(section), cx));
        b.settle(section.label());
    }
    b.act(|c, cx| c.open_history_page(cx));
    b.settle("history");
    b.act(|c, cx| c.open_easels_page(cx));
    b.settle("easels");
}

#[test]
fn motion_off_is_instant() {
    let mut b = Browser::open("off", |d| d.appearance.reduced_motion = Some(true));
    let slow: Vec<_> = STEPS.iter().filter_map(|(name, step)| {
        step(&mut b);
        let frames = b.settle(name).len();
        (frames > 3).then(|| format!("{name}: {frames} frames"))
    }).collect();
    assert!(slow.is_empty(), "motion off, but: {slow:#?}");
}

/// Single toolbar layout: the title bar is hidden by default and stays on screen when asked to, also
/// with the pointer far away from the top edge.
#[test]
fn title_bar_can_stay_in_single_toolbar_layout() {
    let mut b = Browser::open("title", |d| d.toolbar_layout = Some(arona_core::ToolbarLayout::SingleToolbar));
    let height = |b: &Browser| b.window.read(|w, _| w.top_bar_height_spring.value());
    assert!(height(&b) < 0.5);
    for (show, name) in [(true, "shown"), (false, "hidden")] {
        b.act(|c, cx| {
            c.data.show_title_bar = show;
            cx.notify();
        });
        b.settle(name);
        b.window.simulate_mouse_move(gpui::point(gpui::px(600.), gpui::px(400.)));
        b.settle(name);
        assert_eq!(height(&b) > 20.0, show, "{name}: {}", height(&b));
    }
    // It starts out shown, too, without sliding in.
    let b = Browser::open("title2", |d| {
        d.toolbar_layout = Some(arona_core::ToolbarLayout::SingleToolbar);
        d.show_title_bar = true;
    });
    assert!(height(&b) > 20.0);
}

/// Expanding a Peek is one movement: the page starts where the Peek showed it, never turns back or
/// leaps, slows down at the end, and lands exactly where the tab shows it.
#[test]
fn peek_grows_into_its_tab_in_one_movement() {
    for (split, wait) in [(false, true), (true, true), (false, false)] {
        let what = format!("split {split}, after opening {wait}");
        let mut b = Browser::open("peek", |_| {});
        b.act(|c, cx| c.open_peek_window("https://peek.example/".into(), PeekMode::Peek, cx));
        let id = b.app.read(|cx| b.controller.read(cx).inline_peek.as_ref().unwrap().tab_id);
        b.pages.live.borrow_mut().insert(id);
        if wait {
            b.settle("open peek");
        } else {
            // Expanded while the card is still opening.
            (0..12).for_each(|_| _ = b.frame());
        }
        let place = |b: &Browser| {
            let (r, visible) = b.pages.placed.borrow()[&id];
            assert!(visible, "{what}: the page stays visible");
            [r.x, r.y, r.width, r.height]
        };
        let mut path = vec![place(&b)];
        b.act(|c, cx| c.expand_peek_to_tab(id, split, cx));
        for _ in 0..400 {
            if b.frame().is_some() {
                path.push(place(&b));
            }
        }
        b.settle("expanded");
        assert!(b.window.read(|w, _| w.closing_inline_peek.is_none()), "{what}: over");
        let end = place(&b);
        let total: Vec<i32> = (0..4).map(|i| end[i] - path[0][i]).collect();
        assert!(total.iter().any(|d| d.abs() > 40), "{what}: it really moves: {total:?}");
        for i in 0..4 {
            let steps: Vec<i32> = path.windows(2).map(|p| p[1][i] - p[0][i]).collect();
            assert!(steps.iter().all(|s| s * total[i].signum() >= -1), "{what}: turns back: {steps:?}");
            // A frame that comes late on a busy PC may cover more of the way, but never most of it.
            assert!(steps.iter().all(|s| s.abs() <= 3 + total[i].abs() * 2 / 5), "{what}: leaps: {steps:?} of {}", total[i]);
            let last = path.last().unwrap()[i];
            assert!((end[i] - last).abs() <= 1, "{what}: snaps from {last} to {} at the end", end[i]);
        }
    }
}

type Painted = std::collections::HashMap<(String, usize), [f32; 4]>;

/// What every rectangle on screen adds to the picture: alpha, and colour weighted by it.
fn painted(b: &mut Browser) -> Painted {
    let quads = b.window.update(|_, w, _| w.painted_quads());
    let mut twins = std::collections::HashMap::new();
    quads
        .iter()
        .filter_map(|q| {
            let c = q.background.as_solid()?;
            let key = format!("{:?}", q.bounds);
            let twin = *twins.entry(key.clone()).and_modify(|n| *n += 1).or_insert(0);
            let (h, s, l) = (c.color.hue.into_positive_degrees() / 30.0, c.color.saturation, c.color.lightness);
            let ch = |n: f32| {
                let k = (n + h) % 12.0;
                (l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * c.alpha
            };
            Some(((key, twin), [ch(0.0), ch(8.0), ch(4.0), c.alpha]))
        })
        .collect()
}

/// Sweeps the mouse over the whole window: no rectangle may pass through a colour that isn't between
/// where it started and where it ends.
#[test]
fn hovering_never_flashes() {
    let mut b = Browser::open("hover", |_| {});
    b.act(|c, cx| c.open_settings_page(Some(SettingsSection::General), cx));
    b.settle("settings");
    let size = b.window.update(|_, w, _| w.viewport_size());
    let (w, h) = (f32::from(size.width), f32::from(size.height));
    let (mut flashes, mut eased) = (Vec::new(), 0);
    for i in 0..90 {
        let at = gpui::point(gpui::px(w * ((i * 37 % 90) as f32 + 0.5) / 90.0), gpui::px(h * (i as f32 + 0.5) / 90.0));
        let before = painted(&mut b);
        b.window.simulate_mouse_move(at);
        let mut frames = vec![painted(&mut b)];
        for _ in 0..60 {
            if b.frame().is_some() {
                frames.push(painted(&mut b));
            }
        }
        b.settle("hover");
        let after = painted(&mut b);
        for frame in &frames {
            for (key, now) in frame {
                // Rectangles that move or appear meanwhile have no fixed start and end to compare.
                let (Some(from), Some(to)) = (before.get(key), after.get(key)) else { continue };
                eased += usize::from(now != from && now != to);
                if (0..4).any(|i| now[i] < from[i].min(to[i]) - 0.01 || now[i] > from[i].max(to[i]) + 0.01) {
                    flashes.push(format!("{at:?} {key:?}: {from:.2?} -> {now:.2?} -> {to:.2?}"));
                }
            }
        }
    }
    assert!(eased > 20, "the sweep really crosses easing elements: {eased}");
    assert!(flashes.is_empty(), "{} flashes, first: {:#?}", flashes.len(), &flashes[..flashes.len().min(8)]);
}

/// Random actions at random moments, in the middle of whatever is still moving.
#[test]
fn interrupting_anything_still_settles() {
    let mut b = Browser::open("chaos", |_| {});
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    for _ in 0..80 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        // The Space and sidebar steps wait in between, so they aren't interruptions.
        let (name, step) = STEPS[(seed % STEPS.len() as u64) as usize];
        if name == "remove a download" && b.app.read(|cx| b.controller.read(cx).data.downloads.len()) < 8 {
            continue;
        }
        step(&mut b);
        for _ in 0..(seed >> 32) % 12 {
            b.frame();
        }
    }
    b.settle("after 80 interruptions");
}
