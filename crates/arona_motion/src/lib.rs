//! Spring physics and motion choreography primitives for `arc-gpui`.
//!
//! Uses sub-stepped semi-implicit Euler integration (`MAX_SUBSTEP = 1 / 240s`)
//! so spring curves remain unconditionally stable across 60Hz–360Hz displays.

use std::time::{Duration, Instant};

mod tokens;
pub use tokens::*;

/// Scales a tween duration in milliseconds; reduced motion or zero scale returns zero.
pub fn scale_duration_ms(base_ms: u64, duration_scale: f32, reduced: bool) -> Duration {
    if reduced || duration_scale <= 0.0 || duration_scale.is_nan() {
        return Duration::ZERO;
    }
    let scaled = (base_ms as f32 * duration_scale.clamp(0.0, 2.0)).round().max(0.0) as u64;
    Duration::from_millis(scaled)
}

const MAX_SUBSTEP_SECS: f32 = 1.0 / 360.0;
const MAX_FRAME_DT_SECS: f32 = 0.033;

/// Tuning parameters for a damped harmonic oscillator spring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringConfig {
    pub stiffness: f32,
    pub damping: f32,
    pub mass: f32,
    pub rest_epsilon: f32,
    pub velocity_epsilon: f32,
}

impl SpringConfig {
    /// Creates a spring configuration with custom physical constants and tight settle thresholds.
    pub const fn new(stiffness: f32, damping: f32, mass: f32) -> Self {
        Self {
            stiffness,
            damping,
            mass,
            rest_epsilon: 0.001,
            velocity_epsilon: 0.005,
        }
    }

    /// Creates a critically damped configuration (`damping = 2 * sqrt(stiffness * mass)`).
    pub fn critically_damped(stiffness: f32, mass: f32) -> Self {
        let damping = 2.0 * (stiffness * mass).sqrt();
        Self::new(stiffness, damping, mass)
    }

    /// Overrides the rest position and velocity thresholds (useful for pixel vs 0..1 scales).
    pub const fn with_epsilon(mut self, rest_epsilon: f32, velocity_epsilon: f32) -> Self {
        self.rest_epsilon = rest_epsilon;
        self.velocity_epsilon = velocity_epsilon;
        self
    }
}

/// Orbit-tuned spring presets for distinct motion roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpringPreset {
    /// Crisp interactive transitions: active pills, icon feedback.
    Snappy,
    /// Orbit's underdamped "poured" entrance (period=0.30s, ζ=0.76): Command Bar, popovers.
    Poured,
    /// Structural layout motion: Orbit's ~260ms silky sidebar slide, drawer slide, find bar.
    Sidebar,
    /// Ambient Space transitions: theme color morphing and Space carousel feel.
    SpaceSwipe,
    /// Split View divider snaps and pane swaps.
    SplitDivider,
    /// Subtle status toast entrance/exit.
    Toast,
}

impl SpringPreset {
    /// Returns the physical `SpringConfig` for this preset.
    pub const fn config(self) -> SpringConfig {
        match self {
            Self::Snappy => SpringConfig::new(320.0, 36.0, 1.0),
            Self::Poured => SpringConfig::new(438.65, 31.83, 1.0),
            Self::Sidebar => SpringConfig::new(240.0, 31.0, 1.0).with_epsilon(0.05, 0.2),
            Self::SpaceSwipe => SpringConfig::new(200.0, 28.3, 1.0),
            Self::SplitDivider => SpringConfig::new(300.0, 34.6, 1.0),
            Self::Toast => SpringConfig::new(280.0, 33.0, 1.0),
        }
    }
}

/// Orbit's cubic ease-out (`1 - (1 - t)^3`), used for 280ms Space horizontal slides.
pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Analytical underdamped spring response (`ζ = 0.76`) over normalized `t` in `0.0..=1.0`,
/// giving GPUI `.with_animation(...)` popups Orbit's signature "poured" slight-overshoot settle.
pub fn poured_spring_curve(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    // Natural frequency scaled to settle cleanly within t in [0, 1] with ~2.5% overshoot.
    let zeta = 0.76_f32;
    let omega = 7.2_f32;
    let omega_d = omega * (1.0 - zeta * zeta).sqrt();
    let decay = (-zeta * omega * t).exp();
    let raw = 1.0 - decay * ((omega_d * t).cos() + (zeta / (1.0 - zeta * zeta).sqrt()) * (omega_d * t).sin());
    // Normalize endpoint slightly so t=1.0 lands smoothly on 1.0 without a jump.
    let end_decay = (-zeta * omega).exp();
    let end_raw = 1.0
        - end_decay
            * (omega_d.cos() + (zeta / (1.0 - zeta * zeta).sqrt()) * omega_d.sin());
    if end_raw.abs() > 1e-4 {
        raw / end_raw
    } else {
        raw
    }
}

/// Orbit's 480ms reload icon nudge: turns swiftly to +0.2 turn in the first third, then eases back.
pub fn reload_nudge_turn(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.34 {
        let p = t / 0.34;
        0.2 * ease_out_cubic(p)
    } else {
        let p = (t - 0.34) / 0.66;
        0.2 * (1.0 - ease_out_cubic(p))
    }
}

/// 1D damped harmonic oscillator spring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    value: f32,
    target: f32,
    velocity: f32,
    config: SpringConfig,
    settled: bool,
}

impl Spring {
    /// Initializes a settled spring at `initial` with a `SpringPreset`.
    pub const fn new(initial: f32, preset: SpringPreset) -> Self {
        Self::with_config(initial, preset.config())
    }

    /// Initializes a settled spring with an explicit `SpringConfig`.
    pub const fn with_config(initial: f32, config: SpringConfig) -> Self {
        Self {
            value: initial,
            target: initial,
            velocity: 0.0,
            config,
            settled: true,
        }
    }

    /// Sets a new target value, waking the spring if it differs beyond `rest_epsilon`.
    pub fn set_target(&mut self, target: f32) {
        self.target = target;
        if (self.value - self.target).abs() >= self.config.rest_epsilon
            || self.velocity.abs() >= self.config.velocity_epsilon
        {
            self.settled = false;
        } else {
            self.value = target;
            self.velocity = 0.0;
            self.settled = true;
        }
    }

    /// Immediately snaps position and target to `value` and zeroes velocity.
    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
        self.settled = true;
    }

    /// Snaps the spring directly to its current target.
    pub fn snap_to_target(&mut self) {
        self.snap(self.target);
    }

    /// Adds an instantaneous velocity impulse (e.g. from drag release).
    pub fn impulse(&mut self, delta_velocity: f32) {
        self.velocity += delta_velocity;
        if self.velocity.abs() >= self.config.velocity_epsilon {
            self.settled = false;
        }
    }

    pub const fn value(&self) -> f32 {
        self.value
    }

    pub const fn target(&self) -> f32 {
        self.target
    }

    pub const fn velocity(&self) -> f32 {
        self.velocity
    }

    pub const fn is_settled(&self) -> bool {
        self.settled
    }

    /// Advances the spring simulation by `dt_secs`. Returns `true` if still animating.
    pub fn step(&mut self, dt_secs: f32) -> bool {
        self.step_with_cap(dt_secs, MAX_FRAME_DT_SECS)
    }

    /// Advances the spring scaled by `duration_scale` (smaller = faster), or snaps if `reduced`
    /// or `duration_scale <= 0.0`.
    pub fn step_scaled(&mut self, dt_secs: f32, duration_scale: f32, reduced: bool) -> bool {
        if reduced || duration_scale <= 0.0 || duration_scale.is_nan() {
            self.snap_to_target();
            return false;
        }
        let scale = duration_scale.clamp(0.1, 2.0);
        self.step_with_cap(dt_secs / scale, MAX_FRAME_DT_SECS / scale)
    }

    fn step_with_cap(&mut self, dt_secs: f32, max_dt: f32) -> bool {
        if self.settled {
            return false;
        }
        let mut remaining = dt_secs.clamp(0.0, max_dt);
        if remaining <= 0.0 {
            return !self.settled;
        }

        let inv_mass = 1.0 / self.config.mass.max(0.001);
        while remaining > 0.0 {
            let h = remaining.min(MAX_SUBSTEP_SECS);
            let displacement = self.value - self.target;
            let force = -self.config.stiffness * displacement - self.config.damping * self.velocity;
            let accel = force * inv_mass;
            self.velocity += accel * h;
            self.value += self.velocity * h;
            remaining -= h;
        }

        if (self.value - self.target).abs() < self.config.rest_epsilon
            && self.velocity.abs() < self.config.velocity_epsilon
        {
            self.value = self.target;
            self.velocity = 0.0;
            self.settled = true;
            false
        } else {
            true
        }
    }
}

/// Linear-space RGBA color (`0.0..=1.0`) for spring color morphing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorRgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl ColorRgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Parses a `0xRRGGBB` integer with full opacity.
    pub fn from_hex(rgb: u32) -> Self {
        let r = ((rgb >> 16) & 0xff) as f32 / 255.0;
        let g = ((rgb >> 8) & 0xff) as f32 / 255.0;
        let b = (rgb & 0xff) as f32 / 255.0;
        Self { r, g, b, a: 1.0 }
    }

    /// Returns a copy with overridden alpha (`0.0..=1.0`).
    pub const fn with_alpha(mut self, a: f32) -> Self {
        self.a = a;
        self
    }

    /// Converts back to `0xRRGGBB`, clamping channels cleanly.
    pub fn to_u32_rgb(self) -> u32 {
        let r = (self.r.clamp(0.0, 1.0) * 255.0).round() as u32;
        let g = (self.g.clamp(0.0, 1.0) * 255.0).round() as u32;
        let b = (self.b.clamp(0.0, 1.0) * 255.0).round() as u32;
        (r << 16) | (g << 8) | b
    }

    /// Linearly interpolates between `self` and `other` at `t` in `0.0..=1.0`.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }
}

/// 4-channel coupled spring for smooth Space theme palette transitions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorSpring {
    r: Spring,
    g: Spring,
    b: Spring,
    a: Spring,
}

impl ColorSpring {
    pub fn new(initial: ColorRgba, preset: SpringPreset) -> Self {
        let cfg = preset.config().with_epsilon(0.002, 0.01);
        Self {
            r: Spring::with_config(initial.r, cfg),
            g: Spring::with_config(initial.g, cfg),
            b: Spring::with_config(initial.b, cfg),
            a: Spring::with_config(initial.a, cfg),
        }
    }

    pub fn from_hex(rgb: u32, preset: SpringPreset) -> Self {
        Self::new(ColorRgba::from_hex(rgb), preset)
    }

    pub fn set_target(&mut self, target: ColorRgba) {
        self.r.set_target(target.r);
        self.g.set_target(target.g);
        self.b.set_target(target.b);
        self.a.set_target(target.a);
    }

    pub fn set_target_hex(&mut self, rgb: u32) {
        self.set_target(ColorRgba::from_hex(rgb));
    }

    pub fn snap(&mut self, color: ColorRgba) {
        self.r.snap(color.r);
        self.g.snap(color.g);
        self.b.snap(color.b);
        self.a.snap(color.a);
    }

    pub fn snap_to_target(&mut self) {
        self.r.snap_to_target();
        self.g.snap_to_target();
        self.b.snap_to_target();
        self.a.snap_to_target();
    }

    pub fn value(&self) -> ColorRgba {
        ColorRgba {
            r: self.r.value().clamp(0.0, 1.0),
            g: self.g.value().clamp(0.0, 1.0),
            b: self.b.value().clamp(0.0, 1.0),
            a: self.a.value().clamp(0.0, 1.0),
        }
    }

    pub fn is_settled(&self) -> bool {
        self.r.is_settled() && self.g.is_settled() && self.b.is_settled() && self.a.is_settled()
    }

    pub fn step(&mut self, dt_secs: f32) -> bool {
        let mut active = false;
        active |= self.r.step(dt_secs);
        active |= self.g.step(dt_secs);
        active |= self.b.step(dt_secs);
        active |= self.a.step(dt_secs);
        active
    }

    pub fn step_scaled(&mut self, dt_secs: f32, duration_scale: f32, reduced: bool) -> bool {
        let mut active = false;
        active |= self.r.step_scaled(dt_secs, duration_scale, reduced);
        active |= self.g.step_scaled(dt_secs, duration_scale, reduced);
        active |= self.b.step_scaled(dt_secs, duration_scale, reduced);
        active |= self.a.step_scaled(dt_secs, duration_scale, reduced);
        active
    }
}

/// Frame delta-time tracker that cleanly resets when animations go idle.
#[derive(Debug)]
pub struct MotionClock {
    last_tick: Option<Instant>,
    refresh_hz: f32,
}

impl Default for MotionClock {
    fn default() -> Self {
        Self::new()
    }
}

impl MotionClock {
    pub const fn new() -> Self {
        Self {
            last_tick: None,
            refresh_hz: 60.0,
        }
    }

    /// Updates the active monitor refresh rate (`30.0..=360.0` Hz) for the initial step after idle.
    pub fn set_refresh_hz(&mut self, hz: f32) {
        if hz.is_finite() {
            self.refresh_hz = hz.clamp(30.0, 360.0);
        }
    }

    pub const fn refresh_hz(&self) -> f32 {
        self.refresh_hz
    }

    pub const fn is_idle(&self) -> bool {
        self.last_tick.is_none()
    }

    /// Returns elapsed seconds since the previous tick, clamped to `MAX_FRAME_DT_SECS`.
    /// On the first frame after idle (`reset()`), uses `1.0 / refresh_hz` so motion starts smoothly.
    pub fn tick(&mut self) -> f32 {
        let now = Instant::now();
        let dt = match self.last_tick.replace(now) {
            Some(prev) => now.saturating_duration_since(prev).as_secs_f32(),
            None => 1.0 / self.refresh_hz,
        };
        dt.clamp(0.0005, MAX_FRAME_DT_SECS)
    }

    /// Clears the timestamp when all springs settle so the next wake-up doesn't jump.
    pub fn reset(&mut self) {
        self.last_tick = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn critically_damped_converges_without_overshoot() {
        let cfg = SpringConfig::critically_damped(300.0, 1.0).with_epsilon(0.01, 0.05);
        let mut s = Spring::with_config(0.0, cfg);
        s.set_target(100.0);

        let mut max_val = 0.0_f32;
        for _ in 0..300 {
            s.step(1.0 / 60.0);
            max_val = max_val.max(s.value());
        }
        assert!(s.is_settled(), "spring did not settle");
        assert!((s.value() - 100.0).abs() < 1e-4);
        assert!(max_val <= 100.05, "unexpected overshoot: {max_val}");
    }

    #[test]
    fn underdamped_overshoots_then_settles() {
        let cfg = SpringConfig::new(400.0, 12.0, 1.0).with_epsilon(0.01, 0.05);
        let mut s = Spring::with_config(0.0, cfg);
        s.set_target(100.0);

        let mut max_val = 0.0_f32;
        for _ in 0..600 {
            s.step(1.0 / 60.0);
            max_val = max_val.max(s.value());
        }
        assert!(max_val > 105.0, "expected underdamped overshoot, got {max_val}");
        assert!(s.is_settled(), "underdamped spring should eventually settle");
        assert!((s.value() - 100.0).abs() < 1e-4);
    }

    #[test]
    fn large_dt_clamps_stably() {
        let mut s = Spring::new(0.0, SpringPreset::Sidebar);
        s.set_target(260.0);
        for _ in 0..120 {
            s.step(5.0);
            assert!(s.value().is_finite());
            assert!(s.value() >= -50.0 && s.value() <= 350.0);
        }
        assert!(s.is_settled());
        assert_eq!(s.value(), 260.0);
    }

    #[test]
    fn color_spring_interpolates_and_settles() {
        let mut cs = ColorSpring::from_hex(0x101428, SpringPreset::SpaceSwipe);
        cs.set_target_hex(0x281038);
        assert!(!cs.is_settled());

        let mut saw_intermediate = false;
        for _ in 0..180 {
            cs.step(1.0 / 60.0);
            let cur = cs.value().to_u32_rgb();
            if cur != 0x101428 && cur != 0x281038 {
                saw_intermediate = true;
            }
        }
        assert!(saw_intermediate);
        assert!(cs.is_settled());
        assert_eq!(cs.value().to_u32_rgb(), 0x281038);
    }

    #[test]
    fn snap_immediately_settles() {
        let mut s = Spring::new(0.0, SpringPreset::Snappy);
        s.set_target(250.0);
        s.impulse(500.0);
        assert!(!s.is_settled());
        s.snap(120.0);
        assert!(s.is_settled());
        assert_eq!(s.value(), 120.0);
        assert_eq!(s.target(), 120.0);
        assert_eq!(s.velocity(), 0.0);
    }

    #[test]
    fn orbit_poured_spring_and_curves() {
        let mut s = Spring::new(0.0, SpringPreset::Poured);
        s.set_target(1.0);
        let mut max_val = 0.0_f32;
        for _ in 0..180 {
            s.step(1.0 / 60.0);
            max_val = max_val.max(s.value());
        }
        assert!(max_val > 1.01 && max_val < 1.08, "expected subtle poured overshoot, got {max_val}");
        assert!(s.is_settled());

        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert!(ease_out_cubic(0.5) > 0.8);

        assert_eq!(poured_spring_curve(0.0), 0.0);
        assert_eq!(poured_spring_curve(1.0), 1.0);
        let peak = (1..=20)
            .map(|i| poured_spring_curve(i as f32 / 20.0))
            .fold(0.0_f32, f32::max);
        assert!(peak > 1.005, "expected slight poured curve overshoot, got {peak}");

        assert_eq!(reload_nudge_turn(0.0), 0.0);
        assert!((reload_nudge_turn(0.34) - 0.2).abs() < 1e-3);
        assert!(reload_nudge_turn(1.0).abs() < 1e-4);
    }

    #[test]
    fn scaled_motion_and_reduced_motion() {
        assert_eq!(scale_duration_ms(200, 1.0, false), Duration::from_millis(200));
        assert_eq!(scale_duration_ms(200, 0.5, false), Duration::from_millis(100));
        assert_eq!(scale_duration_ms(200, 2.0, false), Duration::from_millis(400));
        assert_eq!(scale_duration_ms(200, 1.0, true), Duration::ZERO);
        assert_eq!(scale_duration_ms(200, 0.0, false), Duration::ZERO);

        let mut s = Spring::new(0.0, SpringPreset::Sidebar);
        s.set_target(100.0);
        assert!(!s.step_scaled(1.0 / 60.0, 1.0, true));
        assert_eq!(s.value(), 100.0);
        assert!(s.is_settled());

        let mut cs = ColorSpring::from_hex(0x000000, SpringPreset::SpaceSwipe);
        cs.set_target_hex(0xFFFFFF);
        assert!(!cs.step_scaled(1.0 / 60.0, 0.0, false));
        assert_eq!(cs.value().to_u32_rgb(), 0xFFFFFF);
    }

    #[test]
    fn motion_clock_first_tick_uses_configured_refresh_hz() {
        let mut clock = MotionClock::new();
        assert!(clock.is_idle());
        clock.set_refresh_hz(240.0);
        let dt_240 = clock.tick();
        assert!((dt_240 - (1.0 / 240.0)).abs() < 1e-6);

        clock.reset();
        clock.set_refresh_hz(235.0);
        let dt_235 = clock.tick();
        assert!((dt_235 - (1.0 / 235.0)).abs() < 1e-6);
    }
}
