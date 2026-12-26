//! The motion language: every tween, spring and chrome delay the UI uses, named once.
//!
//! UI code asks for a token (`Tween::Pop`, `SpringToken::Reveal`, `timing::HOVER_DWELL`); it never
//! writes a literal duration or easing. `MotionPreset` and `duration_scale`/`reduced` rescale all of them.

use std::time::Duration;

use crate::{SpringConfig, ease_out_cubic, poured_spring_curve};

/// Easing curve for a [`Tween`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ease {
    Linear,
    OutQuint,
    OutCubic,
    /// Orbit's underdamped "poured" entrance.
    Poured,
}

impl Ease {
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::OutQuint => ease_out_quint(t),
            Self::OutCubic => ease_out_cubic(t),
            Self::Poured => poured_spring_curve(t),
        }
    }
}

/// `1 - (1 - t)^5`.
pub fn ease_out_quint(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv * inv * inv
}

/// Named time-based transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tween {
    /// Tiny opacity/hover feedback (drag preview).
    Fade,
    /// Fast structural motion (drawer, peek chrome).
    Quick,
    /// Standard enter/reposition (peek body, extension bubbles).
    Enter,
    /// Selection and highlight settle (active tab).
    Settle,
    /// Backdrop dim.
    Dim,
    /// Menu pop-in.
    Pop,
    /// Floating panel pop-in (site info, tab switcher).
    Panel,
    /// Command bar hero entrance.
    Hero,
    /// Horizontal scroll/slide of a list.
    Slide,
    /// Indeterminate spinner loop; never rescaled, so a loading indicator stays legible.
    Spin,
}

impl Tween {
    pub const ALL: [Tween; 10] = [
        Self::Fade, Self::Quick, Self::Enter, Self::Settle, Self::Dim,
        Self::Pop, Self::Panel, Self::Hero, Self::Slide, Self::Spin,
    ];

    pub const fn base_ms(self) -> u64 {
        match self {
            Self::Fade => 110,
            Self::Quick => 170,
            Self::Enter => 210,
            Self::Settle => 240,
            Self::Dim => 240,
            Self::Pop => 210,
            Self::Panel => 280,
            Self::Hero => 340,
            Self::Slide => 360,
            Self::Spin => 850,
        }
    }

    pub const fn ease(self) -> Ease {
        match self {
            Self::Fade | Self::Quick | Self::Enter | Self::Settle => Ease::OutQuint,
            Self::Dim | Self::Spin => Ease::Linear,
            Self::Pop | Self::Panel | Self::Hero => Ease::Poured,
            Self::Slide => Ease::OutCubic,
        }
    }

    pub const fn is_loop(self) -> bool {
        matches!(self, Self::Spin)
    }

    /// Duration after `duration_scale`; zero when `reduced` (loops ignore both).
    pub fn duration(self, duration_scale: f32, reduced: bool) -> Duration {
        self.duration_from(self.base_ms(), duration_scale, reduced)
    }

    /// Like [`Self::duration`] for a computed base (e.g. a staggered row), same scaling rules.
    pub fn duration_from(self, base_ms: u64, duration_scale: f32, reduced: bool) -> Duration {
        if self.is_loop() {
            return Duration::from_millis(base_ms);
        }
        crate::scale_duration_ms(base_ms, duration_scale, reduced)
    }
}

/// Per-item delay for staggered lists, in ms; the sum is capped so long lists never feel slow.
pub const fn stagger_ms(index: usize) -> u64 {
    let ms = index as u64 * 24;
    if ms > 240 { 240 } else { ms }
}

/// Named springs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpringToken {
    /// Collapsible hosts and chevrons.
    Reveal,
    /// Space-dot highlight.
    Dot,
    /// Edge-anchored panel fade/slide.
    Edge,
}

impl SpringToken {
    pub const ALL: [SpringToken; 3] = [Self::Reveal, Self::Dot, Self::Edge];

    pub const fn base(self) -> SpringConfig {
        match self {
            Self::Reveal => SpringConfig::new(240.0, 31.0, 1.0),
            Self::Dot => SpringConfig::new(280.0, 33.5, 1.0),
            Self::Edge => SpringConfig::new(280.0, 33.5, 1.0),
        }
    }

    /// Rescaled spring: time stretches by `duration_scale` at constant damping ratio. Reduced or zero
    /// scale gives a critically damped, effectively instant spring (no overshoot, settles in a frame).
    pub fn config(self, duration_scale: f32, reduced: bool) -> SpringConfig {
        let b = self.base();
        let s = if duration_scale.is_nan() { 1.0 } else { duration_scale.clamp(0.0, 2.0) };
        if reduced || s <= 0.01 {
            return SpringConfig::new(INSTANT_STIFFNESS, 2.0 * INSTANT_STIFFNESS.sqrt(), 1.0);
        }
        SpringConfig::new(b.stiffness / (s * s), b.damping / s, b.mass)
    }
}

const INSTANT_STIFFNESS: f32 = 40_000.0;

/// Interaction delays that are part of how chrome feels (not network or housekeeping timers).
pub mod timing {
    use std::time::Duration;

    /// Pointer must rest this long on an edge before the sidebar reveals.
    pub const HOVER_DWELL: Duration = Duration::from_millis(90);
    /// Pointer may leave a revealed panel this long before it hides.
    pub const HOVER_GRACE: Duration = Duration::from_millis(300);
    /// Popups ignore focus loss this long after opening.
    pub const ACTIVATION_GRACE: Duration = Duration::from_millis(250);
    /// How long a "delete everything" button must be held. A safety check, so never rescaled.
    pub const HOLD_CONFIRM: Duration = Duration::from_millis(1000);
    /// Time constant of mouse-wheel scrolling: nearly there after three times this.
    pub const WHEEL_GLIDE: Duration = Duration::from_millis(50);
    /// How long the download button shows its tick.
    pub const DONE_TICK: Duration = Duration::from_millis(1800);
}

/// One-tap motion profiles; they set `duration_scale` and `reduced_motion` only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionPreset {
    Snappy,
    Standard,
    Soft,
    Off,
}

impl MotionPreset {
    pub const ALL: [MotionPreset; 4] = [Self::Snappy, Self::Standard, Self::Soft, Self::Off];

    pub const fn duration_scale(self) -> f32 {
        match self {
            Self::Snappy => 0.7,
            Self::Standard => 1.0,
            Self::Soft => 1.4,
            Self::Off => 0.0,
        }
    }

    pub const fn reduced(self) -> bool {
        matches!(self, Self::Off)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Snappy => "Snappy",
            Self::Standard => "Standard",
            Self::Soft => "Soft",
            Self::Off => "Off",
        }
    }

    /// The preset these values correspond to, if any.
    pub fn from_values(duration_scale: f32, reduced: bool) -> Option<Self> {
        if reduced {
            return Some(Self::Off);
        }
        Self::ALL.into_iter().find(|p| !p.reduced() && (p.duration_scale() - duration_scale).abs() < 1e-3)
            .or((duration_scale <= 0.0).then_some(Self::Off))
    }
}

/// What a surface animates with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionRef {
    Tween(Tween),
    Spring(SpringToken),
    /// Physics spring in `BrowserWindow` (`arona_motion::Spring`), already scaled by `step_scaled`.
    Physics(crate::SpringPreset),
}

/// One row of the coverage table: a chrome surface, what triggers motion, and what runs.
#[derive(Debug, Clone, Copy)]
pub struct Coverage {
    pub surface: &'static str,
    pub trigger: &'static str,
    pub motion: MotionRef,
}

use MotionRef::{Physics as P, Spring as S, Tween as T};
use crate::SpringPreset as Pre;

/// Every animated chrome surface. Reduced motion maps each row to zero duration / instant spring.
pub const COVERAGE: &[Coverage] = &[
    Coverage { surface: "tab drag preview", trigger: "drag start", motion: T(Tween::Fade) },
    Coverage { surface: "drawer panel", trigger: "open", motion: T(Tween::Quick) },
    Coverage { surface: "peek chrome", trigger: "open", motion: T(Tween::Quick) },
    Coverage { surface: "peek body", trigger: "open", motion: T(Tween::Enter) },
    Coverage { surface: "extension cluster", trigger: "open / bubble spawn", motion: T(Tween::Enter) },
    Coverage { surface: "active tab highlight", trigger: "tab select", motion: T(Tween::Settle) },
    Coverage { surface: "command bar backdrop", trigger: "open", motion: T(Tween::Dim) },
    Coverage { surface: "context menu", trigger: "open", motion: T(Tween::Pop) },
    Coverage { surface: "site info popover", trigger: "open", motion: T(Tween::Panel) },
    Coverage { surface: "tab switcher", trigger: "open", motion: T(Tween::Panel) },
    Coverage { surface: "command bar", trigger: "open", motion: T(Tween::Hero) },
    Coverage { surface: "tab list scroll", trigger: "overflow scroll", motion: T(Tween::Slide) },
    Coverage { surface: "loading spinner", trigger: "tab loading", motion: T(Tween::Spin) },
    Coverage { surface: "downloads / media flyouts", trigger: "hover, pin", motion: S(SpringToken::Reveal) },
    Coverage { surface: "folder chevron", trigger: "expand / collapse", motion: S(SpringToken::Reveal) },
    Coverage { surface: "space dot", trigger: "space switch", motion: S(SpringToken::Dot) },
    Coverage { surface: "switches", trigger: "toggle", motion: S(SpringToken::Dot) },
    Coverage { surface: "every clickable", trigger: "hover, press, select", motion: T(Tween::Fade) },
    Coverage { surface: "lists (tabs, favorites, cards, rows)", trigger: "add, move, remove a neighbour", motion: T(Tween::Settle) },
    Coverage { surface: "appearing content", trigger: "banner, note, form, section", motion: T(Tween::Enter) },
    Coverage { surface: "popup windows, removed items", trigger: "close, remove", motion: T(Tween::Quick) },
    Coverage { surface: "settings section highlight", trigger: "section change", motion: S(SpringToken::Dot) },
    Coverage { surface: "download ring", trigger: "progress", motion: S(SpringToken::Reveal) },
    Coverage { surface: "copied / downloaded tick", trigger: "copy, download end", motion: T(Tween::Pop) },
    Coverage { surface: "edge panel", trigger: "reveal", motion: S(SpringToken::Edge) },
    Coverage { surface: "sidebar width", trigger: "toggle / drag", motion: P(Pre::Sidebar) },
    Coverage { surface: "drawer width", trigger: "toggle", motion: P(Pre::Sidebar) },
    Coverage { surface: "find bar", trigger: "toggle", motion: P(Pre::Sidebar) },
    Coverage { surface: "top bar height", trigger: "toggle", motion: P(Pre::Sidebar) },
    Coverage { surface: "toast", trigger: "show / hide", motion: P(Pre::Toast) },
    Coverage { surface: "zoom badge", trigger: "zoom change", motion: P(Pre::Toast) },
    Coverage { surface: "settings, history, downloads, easels and new tab pages", trigger: "page open or tab select", motion: P(Pre::Toast) },
    Coverage { surface: "split drag", trigger: "divider drag", motion: P(Pre::Snappy) },
    Coverage { surface: "space theme colors", trigger: "space switch", motion: P(Pre::SpaceSwipe) },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Spring;

    #[test]
    fn reduced_and_zero_scale_make_every_tween_instant() {
        for t in Tween::ALL.into_iter().filter(|t| !t.is_loop()) {
            assert_eq!(t.duration(1.0, true), Duration::ZERO, "{t:?}");
            assert_eq!(t.duration(0.0, false), Duration::ZERO, "{t:?}");
            assert_eq!(t.duration(f32::NAN, false), Duration::ZERO, "{t:?}");
            assert!(t.duration(1e30, false) <= Duration::from_millis(t.base_ms() * 2), "{t:?}");
        }
        assert_eq!(Tween::Spin.duration(0.0, true), Duration::from_millis(850));
    }

    #[test]
    fn easings_are_bounded_and_anchored() {
        for e in [Ease::Linear, Ease::OutQuint, Ease::OutCubic, Ease::Poured] {
            assert!(e.apply(0.0).abs() < 1e-4 && (e.apply(1.0) - 1.0).abs() < 1e-3, "{e:?}");
            for i in -10..=110 {
                let v = e.apply(i as f32 / 100.0);
                assert!(v.is_finite() && (-0.5..=1.5).contains(&v), "{e:?} {v}");
                assert!(matches!(e, Ease::Poured) || (-1e-4..=1.0001).contains(&v), "{e:?} {v}");
            }
        }
    }

    #[test]
    fn springs_are_finite_and_instant_when_reduced() {
        for s in SpringToken::ALL {
            for (scale, reduced) in [(1.0, false), (0.0, false), (2.0, false), (f32::NAN, false),
                (f32::INFINITY, false), (-3.0, false), (1.0, true)] {
                let c = s.config(scale, reduced);
                assert!(c.stiffness.is_finite() && c.damping.is_finite() && c.stiffness > 0.0 && c.damping > 0.0);
            }
            let c = s.config(1.0, true);
            assert!(c.damping * c.damping >= 4.0 * c.stiffness * c.mass * 0.999, "critically damped");
        }
    }

    #[test]
    fn physics_springs_settle_without_nan_at_extreme_scales() {
        for m in COVERAGE.iter().filter_map(|c| match c.motion { MotionRef::Physics(p) => Some(p), _ => None }) {
            for (scale, reduced) in [(0.0, false), (0.25, false), (1.0, false), (2.0, false), (1e9, false), (f32::NAN, false), (1.0, true)] {
                let mut sp = Spring::new(0.0, m);
                sp.set_target(100.0);
                for _ in 0..2000 {
                    sp.step_scaled(1.0 / 60.0, scale, reduced);
                    assert!(sp.value().is_finite(), "{m:?} {scale}");
                }
                assert!(sp.is_settled() && (sp.value() - 100.0).abs() < 0.5, "{m:?} {scale} {}", sp.value());
            }
        }
    }

    #[test]
    fn coverage_lists_every_required_surface_once() {
        for need in ["drawer", "command bar", "context menu", "peek", "site info", "tab switcher", "sidebar", "toast", "extension", "tab drag"] {
            assert!(COVERAGE.iter().any(|c| c.surface.contains(need)), "{need}");
        }
        for (i, a) in COVERAGE.iter().enumerate() {
            assert!(COVERAGE[i + 1..].iter().all(|b| b.surface != a.surface), "dup {}", a.surface);
        }
        for t in Tween::ALL { assert!(COVERAGE.iter().any(|c| c.motion == MotionRef::Tween(t)), "unused {t:?}"); }
        for s in SpringToken::ALL { assert!(COVERAGE.iter().any(|c| c.motion == MotionRef::Spring(s)), "unused {s:?}"); }
    }

    #[test]
    fn presets_round_trip_and_stagger_is_capped() {
        for p in MotionPreset::ALL {
            assert_eq!(MotionPreset::from_values(p.duration_scale(), p.reduced()), Some(p));
        }
        assert_eq!(MotionPreset::from_values(1.23, false), None);
        assert_eq!(stagger_ms(1_000_000), 240);
    }
}
