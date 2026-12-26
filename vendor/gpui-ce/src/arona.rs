//! Arona's own additions to GPUI: gliding mouse-wheel scrolling, and repainting something that has
//! just disappeared so it can fade out.

use std::cell::Cell;
use std::ops::Range;
use std::time::Instant;

use crate::scene::{PaintOperation, Primitive, Scene};
use crate::{Pixels, Point, Window, px};

thread_local! {
    /// Time constant of wheel scrolling in milliseconds; zero scrolls at once.
    static WHEEL_GLIDE_MS: Cell<f32> = const { Cell::new(0.0) };
}

/// Lets mouse-wheel steps glide: after `ms` about two thirds of a step are done, after three times
/// that nearly all of it. Zero turns it off. Touchpads already send small steps and stay direct.
pub fn set_wheel_glide(ms: f32) {
    WHEEL_GLIDE_MS.set(ms.max(0.0));
}

/// Wheel distance that hasn't been scrolled yet.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct WheelGlide {
    pending: Point<Pixels>,
    last: Option<Instant>,
}

impl WheelGlide {
    /// Takes over a wheel step. Returns `false` when gliding is off and the caller must scroll.
    pub(crate) fn push(&mut self, delta: Point<Pixels>, now: Instant) -> bool {
        if WHEEL_GLIDE_MS.get() == 0.0 {
            return false;
        }
        if self.last.is_none() {
            self.last = Some(now);
        }
        // Turning the wheel back takes effect at once instead of finishing the old way first.
        let join = |old: Pixels, new: Pixels| {
            if f32::from(old) * f32::from(new) < 0.0 { new } else { old + new }
        };
        self.pending = Point { x: join(self.pending.x, delta.x), y: join(self.pending.y, delta.y) };
        true
    }

    /// The distance to scroll in this frame.
    pub(crate) fn step(&mut self, now: Instant) -> Point<Pixels> {
        let Some(last) = self.last else { return Point::default() };
        let tau = WHEEL_GLIDE_MS.get() / 1000.0;
        let dt = now.saturating_duration_since(last).as_secs_f32().min(0.05);
        let share = if tau > 0.0 { 1.0 - (-dt / tau).exp() } else { 1.0 };
        let mut step = Point { x: self.pending.x * share, y: self.pending.y * share };
        self.pending = self.pending - step;
        self.last = Some(now);
        if self.pending.x.abs() < px(0.5) && self.pending.y.abs() < px(0.5) {
            step = step + self.pending;
            *self = Self::default();
        }
        step
    }

    pub(crate) fn is_moving(&self) -> bool {
        self.last.is_some()
    }

    /// The end of the content was reached: nothing left to scroll on that axis.
    pub(crate) fn stop(&mut self, x: bool, y: bool) {
        if x {
            self.pending.x = px(0.);
        }
        if y {
            self.pending.y = px(0.);
        }
        if self.pending == Point::default() {
            self.last = None;
        }
    }
}

/// Where something was painted, kept up to date while its frame is reused.
#[derive(Debug, Clone)]
pub(crate) struct SceneMark {
    range: Range<usize>,
    frame: u64,
}

impl Window {
    /// Remembers under `key` what `paint` draws, for [`Self::repaint_faded`] in the next frame.
    pub fn paint_marked(&mut self, key: u64, paint: impl FnOnce(&mut Self)) {
        let start = self.next_frame.scene.len();
        paint(self);
        let range = start..self.next_frame.scene.len();
        self.scene_marks.insert(key, SceneMark { range, frame: self.frame_number });
    }

    /// Whether everything drawn under `inner` was part of what `outer` drew, in the last frame.
    pub fn is_marked_inside(&self, inner: u64, outer: u64) -> bool {
        match (self.last_mark(inner), self.last_mark(outer)) {
            (Some(i), Some(o)) => inner != outer && o.start <= i.start && i.end <= o.end,
            _ => false,
        }
    }

    /// Paints what the last frame drew under `key` once more, `fade` times as opaque as then.
    /// Returns `false` when it wasn't drawn in the last frame.
    pub fn repaint_faded(&mut self, key: u64, fade: f32) -> bool {
        let Some(range) = self.last_mark(key) else { return false };
        let start = self.next_frame.scene.len();
        self.next_frame.scene.replay_faded(range, &self.rendered_frame.scene, fade);
        let range = start..self.next_frame.scene.len();
        self.scene_marks.insert(key, SceneMark { range, frame: self.frame_number });
        true
    }

    fn last_mark(&self, key: u64) -> Option<Range<usize>> {
        let mark = self.scene_marks.get(&key).filter(|m| m.frame + 1 == self.frame_number)?;
        Some(mark.range.clone())
    }

    /// Part of the last frame's scene is about to be reused at `to`: moves the marks in it along.
    pub(crate) fn rebase_scene_marks(&mut self, from: Range<usize>, to: usize) {
        let frame = self.frame_number;
        for mark in self.scene_marks.values_mut() {
            if mark.frame + 1 == frame && from.start <= mark.range.start && mark.range.end <= from.end {
                mark.range = mark.range.start - from.start + to..mark.range.end - from.start + to;
                mark.frame = frame;
            }
        }
    }

    /// Forgets everything that isn't on screen any more. Called once a frame is complete.
    pub(crate) fn trim_scene_marks(&mut self) {
        let frame = self.frame_number;
        self.scene_marks.retain(|_, m| m.frame == frame);
    }
}

impl Scene {
    fn replay_faded(&mut self, range: Range<usize>, prev: &Scene, fade: f32) {
        for operation in &prev.paint_operations[range] {
            let PaintOperation::Primitive(primitive) = operation else {
                match operation {
                    PaintOperation::StartLayer(bounds) => self.push_layer(*bounds),
                    _ => self.pop_layer(),
                }
                continue;
            };
            let mut primitive = primitive.clone();
            match &mut primitive {
                Primitive::Quad(q) => {
                    q.background = q.background.opacity(fade);
                    q.border_color = q.border_color.opacity(fade);
                }
                Primitive::Shadow(s) => s.color = s.color.opacity(fade),
                Primitive::Path(p) => p.color = p.color.opacity(fade),
                Primitive::Underline(u) => u.color.a *= fade,
                Primitive::MonochromeSprite(s) => s.color.a *= fade,
                Primitive::SubpixelSprite(s) => s.color.a *= fade,
                Primitive::PolychromeSprite(s) => s.opacity *= fade,
                // Video surfaces and blur groups can't be dimmed on their own.
                Primitive::Surface(_) | Primitive::BackdropFilter(_) | Primitive::FilterBoundary(_) => continue,
            }
            self.insert_primitive(primitive);
        }
    }
}
