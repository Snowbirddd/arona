//! Unified appearance settings (see `CUSTOMIZATION_PLAN.md`): schema, limits and `resolve`.
//! Pure data and functions, no GPUI.
//!
//! Every field is optional and parses leniently: a wrong type or unknown value becomes the default
//! and numbers are clamped, so this data can never make `store::load_checked` reject a workspace.

use std::sync::OnceLock;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use crate::model::{BrowserData, SpaceId, SpaceTheme, default_sidebar_width};

/// Browser chrome style preset: bundles frame padding, corner radii and default row height.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiStyle {
    #[default]
    Default,
    Arc,
    /// Sidebar measurements and fills from Zendia (github.com/Planckify-Labs/zendia-desktop, BSD-2-Clause).
    Zendia,
}

impl UiStyle {
    pub const ALL: [Self; 3] = [Self::Default, Self::Arc, Self::Zendia];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Arc => "Arc-Like",
            Self::Zendia => "Zendia-Like",
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::Default
    }
}

/// OS-level translucent window material behind browser chrome.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowBackdrop {
    #[default]
    Opaque,
    Transparent,
    FrostedGlass,
}

impl WindowBackdrop {
    pub const ALL: [Self; 3] = [Self::Opaque, Self::Transparent, Self::FrostedGlass];

    pub fn label(self) -> &'static str {
        match self {
            Self::Opaque => "Off",
            Self::Transparent => "Transparent",
            Self::FrostedGlass => "Frosted Glass",
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::Opaque
    }

    /// True when the material relies on Windows' "Transparency effects" setting (Acrylic).
    pub fn needs_windows_transparency(self) -> bool {
        matches!(self, Self::FrostedGlass)
    }
}

/// Acrylic frost density when `WindowBackdrop::FrostedGlass` is active.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrostIntensity {
    Light,
    #[default]
    Medium,
    Heavy,
}

impl FrostIntensity {
    pub const ALL: [Self; 3] = [Self::Light, Self::Medium, Self::Heavy];

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Medium => "Medium",
            Self::Heavy => "Heavy",
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::Medium
    }

    /// DWM Acrylic gradient alpha (`1..=255`).
    pub fn acrylic_alpha(self) -> u8 {
        match self {
            Self::Light => 1,
            Self::Medium => 85,
            Self::Heavy => 165,
        }
    }
}

/// Global appearance. `None` everywhere (the default) is today's look and is not written to disk.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    #[serde(deserialize_with = "lenient", skip_serializing_if = "UiStyle::is_default")]
    pub ui_style: UiStyle,
    /// Translucent OS window backdrop behind chrome (Transparent / Frosted Glass).
    #[serde(deserialize_with = "lenient", skip_serializing_if = "WindowBackdrop::is_default")]
    pub window_backdrop: WindowBackdrop,
    /// Acrylic frost density when `window_backdrop` is `FrostedGlass`.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "FrostIntensity::is_default")]
    pub frost_intensity: FrostIntensity,
    /// Chrome tint opacity (`0.0..=0.95`) when `window_backdrop` is not `Opaque` (`None` = 0.58).
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub backdrop_opacity: Option<f32>,
    /// Surface opacity (`0.0..=1.0`) for sidebar tiles, address bar, drawer, and built-in pages (`None` = 0.68).
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub surface_opacity: Option<f32>,
    /// Colour pins for every Space; a Space's own `SpaceTheme::overrides` win over these.
    #[serde(deserialize_with = "de_colors", skip_serializing_if = "ColorOverrides::is_empty")]
    pub colors: ColorOverrides,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub sidebar_min: Option<f32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub sidebar_max: Option<f32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub row_h: Option<f32>,
    /// Multiplies the rem size (rem-based text).
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub text_scale: Option<f32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub duration_scale: Option<f32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub reduced_motion: Option<bool>,
    /// Adapt spring timing to the active monitor's refresh rate (`None` = true).
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub smooth_animations: Option<bool>,
    /// Use grayscale font antialiasing (UI immediately, websites via `--disable-lcd-text` on restart)
    /// to avoid RGB/BGR subpixel color fringing on OLED panels (`None` = false).
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub oled_font_fix: Option<bool>,
    #[serde(deserialize_with = "de_ntp", skip_serializing_if = "NewTabPrefs::is_empty")]
    pub ntp: NewTabPrefs,
    #[serde(deserialize_with = "de_cmdbar", skip_serializing_if = "CommandBarPrefs::is_empty")]
    pub cmdbar: CommandBarPrefs,
}

/// Sparse New Tab Page options; `None` keeps the built-in default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewTabPrefs {
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub show_favorites: Option<bool>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub show_history: Option<bool>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub show_clock: Option<bool>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub show_hint: Option<bool>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub max_favorites: Option<u8>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub max_history: Option<u8>,
}

/// Sparse Command Bar options; `None` keeps the built-in default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandBarPrefs {
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub max_results: Option<u8>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
}

/// Sparse colour pins (`0x00RRGGBB`); `None` keeps the theme's or the derived value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorOverrides {
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub frame: Option<u32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub sidebar: Option<u32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub surface: Option<u32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub text: Option<u32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub text_muted: Option<u32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub accent: Option<u32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub border: Option<u32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub on_accent: Option<u32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub success: Option<u32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub warning: Option<u32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub danger: Option<u32>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub tile_bg: Option<u32>,
}

/// An RGB colour with a separate alpha (old colours are `0x00RRGGBB`, never RGBA).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba8 {
    pub rgb: u32,
    pub alpha: u8,
}

/// Resolved, clamped values every component reads.
#[derive(Debug, Clone, PartialEq)]
pub struct Tokens {
    pub frame: u32,
    pub sidebar: u32,
    pub surface: u32,
    pub text: u32,
    pub text_muted: u32,
    pub accent: u32,
    pub border: u32,
    pub on_accent: u32,
    pub success: u32,
    pub warning: u32,
    pub danger: u32,
    pub tile_bg: Option<u32>,
    /// Glass fill, hover, active, hairline stroke, top rim light, raised shadow.
    pub glass: Rgba8,
    pub glass_hover: Rgba8,
    pub glass_active: Rgba8,
    pub stroke: Rgba8,
    pub highlight: Rgba8,
    pub shadow: Rgba8,
    pub light: bool,
    pub sidebar_w: f32,
    pub sidebar_min: f32,
    pub sidebar_max: f32,
    pub row_h: f32,
    pub top_bar_h: f32,
    pub frame_pad: f32,
    pub ui_style: UiStyle,
    pub window_backdrop: WindowBackdrop,
    pub frost_intensity: FrostIntensity,
    /// Effective chrome background alpha (`1.0` when `Opaque`, else `backdrop_opacity`).
    pub chrome_alpha: f32,
    /// Effective surface alpha (`1.0` when `Opaque`, else `surface_opacity`).
    pub surface_alpha: f32,
    /// Viewport corner radius (0 = square, today's look), active-tab row and Favorites tile radii.
    pub content_radius: f32,
    pub tab_radius: f32,
    pub fav_radius: f32,
    pub rem_px: f32,
    pub font_family: Option<String>,
    pub duration_scale: f32,
    pub reduced_motion: bool,
    pub ntp_show_favorites: bool,
    pub ntp_show_history: bool,
    pub ntp_show_clock: bool,
    pub ntp_show_hint: bool,
    pub ntp_max_favorites: usize,
    pub ntp_max_history: usize,
    pub cmdbar_width: f32,
    pub cmdbar_max_results: usize,
    pub cmdbar_placeholder: Option<String>,
}

/// `(min, default, max)` per numeric setting.
pub const SIDEBAR_MIN: (f32, f32, f32) = (160.0, 180.0, 420.0);
pub const SIDEBAR_MAX: (f32, f32, f32) = (160.0, 380.0, 420.0);
pub const ROW_H: (f32, f32, f32) = (24.0, 32.0, 48.0);
pub const TEXT_SCALE: (f32, f32, f32) = (0.85, 1.0, 1.5);
pub const BACKDROP_OPACITY: (f32, f32, f32) = (0.0, 0.58, 0.95);
pub const SURFACE_OPACITY: (f32, f32, f32) = (0.0, 0.68, 1.0);
pub const DURATION_SCALE: (f32, f32, f32) = (0.0, 1.0, 2.0);
pub const CMDBAR_WIDTH: (f32, f32, f32) = (420.0, 620.0, 860.0);
pub const CMDBAR_MAX_RESULTS: (u8, u8, u8) = (3, 8, 15);
pub const NTP_MAX_FAVORITES: (u8, u8, u8) = (1, 8, 16);
pub const NTP_MAX_HISTORY: (u8, u8, u8) = (0, 5, 12);
pub const FONT_FAMILY_MAX_CHARS: usize = 64;
pub const PACK_FORMAT: &str = "arona-appearance";
pub const PACK_VERSION: u32 = 1;
pub const MAX_PACK_BYTES: usize = 65_536;
/// Minimum contrast of text and of accents against the surface they sit on.
pub const MIN_TEXT_CONTRAST: f32 = 4.5;
pub const MIN_ACCENT_CONTRAST: f32 = 3.0;

const TOP_BAR_H: f32 = 38.0;
const FRAME_PAD: f32 = 6.0;
const REM_PX: f32 = 16.0;
const RGB: u32 = 0x00FF_FFFF;

fn clamp_opt(v: Option<f32>, (lo, _, hi): (f32, f32, f32)) -> Option<f32> {
    v.filter(|v| !v.is_nan()).map(|v| v.clamp(lo, hi))
}

fn value(v: Option<f32>, limits: (f32, f32, f32)) -> f32 {
    clamp_opt(v, limits).unwrap_or(limits.1)
}

fn sanitize_label(raw: Option<&str>, max_chars: usize) -> Option<String> {
    raw.and_then(|f| {
        let f: String = f.chars().filter(|c| !c.is_control()).take(max_chars).collect();
        let f = f.trim();
        (!f.is_empty()).then(|| f.to_owned())
    })
}

impl Appearance {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Clamps every number (NaN is unset, infinities clamp), masks colours and trims the font name. Run on load and in `resolve`.
    pub fn sanitize(&mut self) {
        self.colors.sanitize();
        self.sidebar_min = clamp_opt(self.sidebar_min, SIDEBAR_MIN);
        self.sidebar_max = clamp_opt(self.sidebar_max, SIDEBAR_MAX);
        self.row_h = clamp_opt(self.row_h, ROW_H);
        self.text_scale = clamp_opt(self.text_scale, TEXT_SCALE);
        self.backdrop_opacity = clamp_opt(self.backdrop_opacity, BACKDROP_OPACITY);
        self.surface_opacity = clamp_opt(self.surface_opacity, SURFACE_OPACITY);
        self.duration_scale = clamp_opt(self.duration_scale, DURATION_SCALE);
        self.font_family = sanitize_label(self.font_family.as_deref(), FONT_FAMILY_MAX_CHARS);
        self.ntp.sanitize();
        self.cmdbar.sanitize();
    }
}

impl NewTabPrefs {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn sanitize(&mut self) {
        self.max_favorites = self.max_favorites.map(|v| v.clamp(NTP_MAX_FAVORITES.0, NTP_MAX_FAVORITES.2));
        self.max_history = self.max_history.map(|v| v.clamp(NTP_MAX_HISTORY.0, NTP_MAX_HISTORY.2));
    }
}

impl CommandBarPrefs {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn sanitize(&mut self) {
        self.width = clamp_opt(self.width, CMDBAR_WIDTH);
        self.max_results = self.max_results.map(|v| v.clamp(CMDBAR_MAX_RESULTS.0, CMDBAR_MAX_RESULTS.2));
        self.placeholder = sanitize_label(self.placeholder.as_deref(), FONT_FAMILY_MAX_CHARS);
    }
}

impl ColorOverrides {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn fields(&mut self) -> [&mut Option<u32>; 12] {
        [
            &mut self.frame,
            &mut self.sidebar,
            &mut self.surface,
            &mut self.text,
            &mut self.text_muted,
            &mut self.accent,
            &mut self.border,
            &mut self.on_accent,
            &mut self.success,
            &mut self.warning,
            &mut self.danger,
            &mut self.tile_bg,
        ]
    }

    pub fn sanitize(&mut self) {
        for c in self.fields().into_iter().flatten() {
            *c &= RGB;
        }
    }
}

/// Parses `T` or falls back to its default: a bad value never fails the surrounding file.
fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or_default())
}

pub(crate) fn de_appearance<'de, D: Deserializer<'de>>(d: D) -> Result<Appearance, D::Error> {
    let mut a: Appearance = lenient(d)?;
    a.sanitize();
    Ok(a)
}

pub(crate) fn de_colors<'de, D: Deserializer<'de>>(d: D) -> Result<ColorOverrides, D::Error> {
    let mut c: ColorOverrides = lenient(d)?;
    c.sanitize();
    Ok(c)
}

pub(crate) fn de_ntp<'de, D: Deserializer<'de>>(d: D) -> Result<NewTabPrefs, D::Error> {
    let mut n: NewTabPrefs = lenient(d)?;
    n.sanitize();
    Ok(n)
}

pub(crate) fn de_cmdbar<'de, D: Deserializer<'de>>(d: D) -> Result<CommandBarPrefs, D::Error> {
    let mut c: CommandBarPrefs = lenient(d)?;
    c.sanitize();
    Ok(c)
}

/// WCAG relative luminance of `0x00RRGGBB`.
pub fn luminance(rgb: u32) -> f32 {
    let ch = |shift: u32| {
        let c = ((rgb >> shift) & 0xFF) as f32 / 255.0;
        if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
}

/// WCAG contrast ratio, `1.0..=21.0`.
pub fn contrast(a: u32, b: u32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Black reads better than white on `bg`.
fn is_light(bg: u32) -> bool {
    contrast(0, bg) > contrast(0xFF_FFFF, bg)
}

/// `a` moved toward `b` by `t` (`0..=1`), per channel.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xFF) as f32, ((b >> s) & 0xFF) as f32);
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

/// Default favorite-tile / address-bar backdrop derived from a theme's sidebar and surface colors.
pub fn default_tile_bg(sidebar_bg: u32, surface_bg: u32) -> u32 {
    mix(sidebar_bg, surface_bg, 0.65)
}

/// Moves `fg` toward black or white (whichever `bg` contrasts more with) until it reaches `min`.
pub fn ensure_contrast(fg: u32, bg: u32, min: f32) -> u32 {
    if contrast(fg, bg) >= min {
        return fg;
    }
    let target = if is_light(bg) { 0 } else { 0xFF_FFFF };
    (1..=20)
        .map(|i| mix(fg, target, i as f32 / 20.0))
        .find(|&c| contrast(c, bg) >= min)
        .unwrap_or(target)
}

/// Built-in defaults, then legacy fields, then the Space theme, then global colour pins, then the
/// Space's own pins, then clamps. A Space that does not exist resolves the active one.
static OS_REDUCED_MOTION: OnceLock<bool> = OnceLock::new();

#[cfg(windows)]
fn query_os_reduced_motion() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let mut anim_enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut anim_enabled as *mut i32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    ok && anim_enabled == 0
}

#[cfg(not(windows))]
fn query_os_reduced_motion() -> bool {
    false
}

/// Cached OS animation preference (`true` when OS animations are disabled).
pub fn os_prefers_reduced_motion() -> bool {
    *OS_REDUCED_MOTION.get_or_init(|| {
        if cfg!(test) {
            false
        } else {
            query_os_reduced_motion()
        }
    })
}

/// Resolves the live token bag for one Space (`sidebar_w`, colours, motion, NTP, etc.).
pub fn resolve(data: &BrowserData, space_id: SpaceId) -> Tokens {
    resolve_with_os_motion(data, space_id, os_prefers_reduced_motion())
}

/// Pure resolver accepting an explicit OS reduced-motion baseline (`SPI_GETCLIENTAREAANIMATION`).
pub fn resolve_with_os_motion(data: &BrowserData, space_id: SpaceId, os_reduced: bool) -> Tokens {
    let fallback;
    let theme = match data.spaces.iter().find(|s| s.id == space_id).or_else(|| data.active_space()) {
        Some(space) => &space.theme,
        None => {
            fallback = SpaceTheme::presets().swap_remove(0);
            &fallback
        }
    };
    let mut a = data.appearance.clone();
    a.sanitize();
    let mut own = theme.overrides;
    own.sanitize();
    let pin = |f: fn(&ColorOverrides) -> Option<u32>| f(&own).or(f(&a.colors));
    let pick = |f: fn(&ColorOverrides) -> Option<u32>, base: u32| pin(f).unwrap_or(base);

    let surface = pick(|c| c.surface, theme.surface_bg);
    let light = is_light(surface);
    // Legacy colours are kept as they are; only pinned colours (or pinned backgrounds) are nudged.
    let nudge = |f: fn(&ColorOverrides) -> Option<u32>, base: u32, bg_pinned: bool, bg: u32, min: f32| {
        let c = pick(f, base);
        if pin(f).is_some() || bg_pinned { ensure_contrast(c, bg, min) } else { c }
    };
    let surface_pinned = pin(|c| c.surface).is_some();
    let accent = nudge(|c| c.accent, theme.accent, surface_pinned, surface, MIN_ACCENT_CONTRAST);
    let accent_pinned = pin(|c| c.accent).is_some();
    let text = nudge(|c| c.text, theme.text_primary, surface_pinned, surface, MIN_TEXT_CONTRAST);
    // A pinned surface or text re-derives the theme colours that hang off them (unless pinned).
    let derive = surface_pinned || pin(|c| c.text).is_some();
    let base = |legacy: u32, derived: u32| if derive { derived } else { legacy };
    let shade = |dark: f32, lite: f32| mix(surface, 0, if light { lite } else { dark });
    let overlay = if light { 0 } else { 0xFF_FFFF };
    let over = |alpha| Rgba8 { rgb: overlay, alpha };

    let sidebar_min = value(a.sidebar_min, SIDEBAR_MIN);
    let sidebar_max = value(a.sidebar_max, SIDEBAR_MAX).max(sidebar_min);
    let sidebar_w = if data.sidebar_width.is_nan() { default_sidebar_width() } else { data.sidebar_width };
    // (frame_pad, content_radius, tab_radius, fav_radius, row_h) per style; Default = today's look.
    let (pad, content_radius, tab_radius, fav_radius, row_h) = match a.ui_style {
        UiStyle::Default => (FRAME_PAD, 0.0, 8.0, 10.0, ROW_H.1),
        UiStyle::Arc => (8.0, 10.0, 10.0, 12.0, 34.0),
        UiStyle::Zendia => (8.0, 8.0, 8.0, 14.0, 36.0),
    };
    Tokens {
        frame: pick(|c| c.frame, base(theme.frame_bg, shade(0.45, 0.06))),
        sidebar: pick(|c| c.sidebar, base(theme.sidebar_bg, shade(0.3, 0.03))),
        surface,
        text,
        text_muted: nudge(
            |c| c.text_muted,
            base(theme.text_muted, mix(text, surface, 0.35)),
            derive,
            surface,
            MIN_ACCENT_CONTRAST,
        ),
        accent,
        border: pick(|c| c.border, base(theme.border, mix(surface, text, 0.15))),
        on_accent: nudge(|c| c.on_accent, 0x10_1114, accent_pinned, accent, MIN_TEXT_CONTRAST),
        success: nudge(|c| c.success, 0x34_D399, surface_pinned, surface, MIN_ACCENT_CONTRAST),
        warning: nudge(|c| c.warning, 0xFB_BF24, surface_pinned, surface, MIN_ACCENT_CONTRAST),
        danger: nudge(|c| c.danger, 0xF8_7171, surface_pinned, surface, MIN_ACCENT_CONTRAST),
        tile_bg: pin(|c| c.tile_bg),
        glass: over(0x0F),
        glass_hover: over(0x1A),
        glass_active: over(0x24),
        stroke: over(0x17),
        highlight: over(0x21),
        shadow: Rgba8 { rgb: 0, alpha: 0x1F },
        light,
        sidebar_w: sidebar_w.clamp(sidebar_min, sidebar_max),
        sidebar_min,
        sidebar_max,
        row_h: clamp_opt(a.row_h, ROW_H).unwrap_or(row_h),
        top_bar_h: if a.ui_style == UiStyle::Arc { 34.0 } else { TOP_BAR_H },
        frame_pad: if data.hide_frame { 0.0 } else { pad },
        ui_style: a.ui_style,
        window_backdrop: a.window_backdrop,
        frost_intensity: a.frost_intensity,
        chrome_alpha: if a.window_backdrop.is_default() {
            1.0
        } else {
            value(a.backdrop_opacity, BACKDROP_OPACITY)
        },
        surface_alpha: if a.window_backdrop.is_default() {
            1.0
        } else {
            value(a.surface_opacity, SURFACE_OPACITY)
        },
        content_radius,
        tab_radius,
        fav_radius,
        rem_px: REM_PX * value(a.text_scale, TEXT_SCALE),
        font_family: a
            .font_family
            .or_else(|| data.retard_mode.then(|| "Comic Sans MS".to_owned())),
        duration_scale: value(a.duration_scale, DURATION_SCALE),
        reduced_motion: a.reduced_motion.unwrap_or(os_reduced),
        ntp_show_favorites: theme.ntp.show_favorites.or(a.ntp.show_favorites).unwrap_or(true),
        ntp_show_history: theme.ntp.show_history.or(a.ntp.show_history).unwrap_or(true),
        ntp_show_clock: theme.ntp.show_clock.or(a.ntp.show_clock).unwrap_or(true),
        ntp_show_hint: theme.ntp.show_hint.or(a.ntp.show_hint).unwrap_or(true),
        ntp_max_favorites: usize::from(
            theme
                .ntp
                .max_favorites
                .or(a.ntp.max_favorites)
                .unwrap_or(NTP_MAX_FAVORITES.1)
                .clamp(NTP_MAX_FAVORITES.0, NTP_MAX_FAVORITES.2),
        ),
        ntp_max_history: usize::from(
            theme
                .ntp
                .max_history
                .or(a.ntp.max_history)
                .unwrap_or(NTP_MAX_HISTORY.1)
                .clamp(NTP_MAX_HISTORY.0, NTP_MAX_HISTORY.2),
        ),
        cmdbar_width: value(a.cmdbar.width, CMDBAR_WIDTH),
        cmdbar_max_results: usize::from(
            a.cmdbar
                .max_results
                .unwrap_or(CMDBAR_MAX_RESULTS.1)
                .clamp(CMDBAR_MAX_RESULTS.0, CMDBAR_MAX_RESULTS.2),
        ),
        cmdbar_placeholder: a.cmdbar.placeholder,
    }
}

/// Shareable appearance preset pack (JSON).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppearancePack {
    pub format: String,
    pub version: u32,
    pub name: String,
    #[serde(default, deserialize_with = "de_appearance", skip_serializing_if = "Appearance::is_default")]
    pub appearance: Appearance,
    #[serde(default, deserialize_with = "de_colors", skip_serializing_if = "ColorOverrides::is_empty")]
    pub space_colors: ColorOverrides,
    #[serde(default, deserialize_with = "de_ntp", skip_serializing_if = "NewTabPrefs::is_empty")]
    pub space_ntp: NewTabPrefs,
}

/// Exports the current global appearance and active Space overrides as a compact JSON pack.
pub fn export_pack(data: &BrowserData, space_id: SpaceId, name: &str) -> Result<String, serde_json::Error> {
    let space = data.spaces.iter().find(|s| s.id == space_id).or_else(|| data.active_space());
    let pack = AppearancePack {
        format: PACK_FORMAT.to_owned(),
        version: PACK_VERSION,
        name: sanitize_label(Some(name), FONT_FAMILY_MAX_CHARS).unwrap_or_else(|| "Custom Pack".to_owned()),
        appearance: data.appearance.clone(),
        space_colors: space.map(|s| s.theme.overrides).unwrap_or_default(),
        space_ntp: space.map(|s| s.theme.ntp).unwrap_or_default(),
    };
    serde_json::to_string_pretty(&pack)
}

/// Parses and validates an untrusted appearance pack JSON string.
pub fn import_pack(raw: &str) -> Result<AppearancePack, String> {
    if raw.len() > MAX_PACK_BYTES {
        return Err(format!("Pack exceeds {} KiB limit", MAX_PACK_BYTES / 1024));
    }
    let mut pack: AppearancePack =
        serde_json::from_str(raw).map_err(|e| format!("Invalid pack JSON: {e}"))?;
    if pack.format != PACK_FORMAT {
        return Err("Not an Arona appearance pack".to_owned());
    }
    if pack.version != PACK_VERSION {
        return Err(format!("Unsupported pack version {}", pack.version));
    }
    pack.name = sanitize_label(Some(&pack.name), FONT_FAMILY_MAX_CHARS).unwrap_or_else(|| "Imported Pack".to_owned());
    pack.appearance.sanitize();
    pack.space_colors.sanitize();
    pack.space_ntp.sanitize();
    Ok(pack)
}

/// Applies a validated `AppearancePack` to `BrowserData` (global appearance + active Space overrides).
pub fn apply_pack(data: &mut BrowserData, pack: &AppearancePack) {
    data.appearance = pack.appearance.clone();
    if let Some(sp) = data.active_space_mut() {
        sp.theme.overrides = pack.space_colors;
        sp.theme.ntp = pack.space_ntp;
    }
}

/// Resets all global and per-Space appearance overrides back to defaults.
pub fn reset_all(data: &mut BrowserData) {
    data.appearance = Appearance::default();
    for sp in &mut data.spaces {
        sp.theme.overrides = ColorOverrides::default();
        sp.theme.ntp = NewTabPrefs::default();
    }
}

/// The active Space's theme with the 7 colours `resolve` gives (pins applied) and no pins of its
/// own, for drawing code that reads a `SpaceTheme`. Never store it back into a Space.
pub fn active_theme(data: &BrowserData) -> SpaceTheme {
    let t = resolve(data, data.active_space_id);
    let base = data.active_space().map_or_else(|| SpaceTheme::presets().swap_remove(0), |s| s.theme.clone());
    SpaceTheme {
        frame_bg: t.frame,
        sidebar_bg: t.sidebar,
        surface_bg: t.surface,
        accent: t.accent,
        text_primary: t.text,
        text_muted: t.text_muted,
        border: t.border,
        overrides: ColorOverrides::default(),
        ..base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store;
    use serde_json::json;

    fn legacy_theme(name: &str, sidebar: u32, accent: u32) -> serde_json::Value {
        json!({
            "name": name, "frame_bg": 0x0d1020, "sidebar_bg": sidebar, "surface_bg": 0x1c2240,
            "accent": accent, "text_primary": 0xf5f7ff, "text_muted": 0x9aa3c0, "border": 0x2a3155
        })
    }

    /// A state file as an older build wrote it: no `appearance`, no `overrides`, old theme names.
    fn legacy_state() -> serde_json::Value {
        let pid = "6f1c2a3b-0000-4000-8000-000000000001";
        let space = |id: &str, theme| {
            json!({
                "id": id, "name": "S", "icon": "✦", "profile_id": pid, "theme": theme,
                "pinned": [], "today": [], "active_tab": null, "split": null
            })
        };
        json!({
            "profiles": [{
                "id": pid, "name": "Default", "webview_profile": "Default", "incognito": false,
                "search_engine": "Google", "adblock_enabled": true, "auto_archive_hours": 12
            }],
            "spaces": [
                space("6f1c2a3b-0000-4000-8000-000000000002", legacy_theme("Midnight Indigo", 0x151930, 0x6c8cff)),
                space("6f1c2a3b-0000-4000-8000-000000000003", legacy_theme("Obsidian Black", 0x000000, 0x6c8cff)),
                space("6f1c2a3b-0000-4000-8000-000000000004", legacy_theme("Mine", 0x123456, 0x654321)),
            ],
            "active_space_id": "6f1c2a3b-0000-4000-8000-000000000002",
            "favorites": [],
            "tabs": {},
            "sidebar_width": 300.0,
            "hide_frame": true,
            "theme_names": { "Midnight Indigo": "Home" }
        })
    }

    fn parse(v: serde_json::Value) -> BrowserData {
        serde_json::from_value(v).expect("parses")
    }

    #[test]
    fn legacy_state_loads_upgrades_and_round_trips_without_new_keys() {
        let mut data = parse(legacy_state());
        assert!(data.appearance.is_default());
        assert!(data.spaces.iter().all(|s| s.theme.overrides.is_empty()));
        data.upgrade_themes();
        let presets = SpaceTheme::presets();
        assert_eq!(data.spaces[0].theme, presets[0]);
        assert_eq!(data.spaces[1].theme, presets[8]);
        assert_eq!(data.spaces[2].theme.accent, 0x654321);
        assert_eq!(data.theme_label("Arona"), "Home");

        let first = serde_json::to_value(&data).unwrap();
        let second = serde_json::to_value(parse(first.clone())).unwrap();
        assert_eq!(first, second);
        let text = second.to_string();
        assert!(!text.contains("\"appearance\"") && !text.contains("\"overrides\""));
        let fresh = serde_json::to_string(&BrowserData::default_workspace()).unwrap();
        assert!(!fresh.contains("\"appearance\"") && !fresh.contains("\"overrides\""));
    }

    #[test]
    fn set_values_round_trip() {
        let mut data = BrowserData::default_workspace();
        data.appearance.row_h = Some(40.0);
        data.appearance.font_family = Some("Segoe UI".into());
        data.appearance.colors.danger = Some(0xff0000);
        data.spaces[0].theme.overrides.accent = Some(0x00ff00);
        let v = serde_json::to_value(&data).unwrap();
        let back = parse(v.clone());
        assert_eq!(back.appearance, data.appearance);
        assert_eq!(back.spaces[0].theme, data.spaces[0].theme);
        assert_eq!(serde_json::to_value(&back).unwrap(), v);
    }

    #[test]
    fn hostile_values_never_fail_the_real_loader() {
        let dir = std::env::temp_dir().join(format!("arc_gpui_appearance_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("state.json");
        let hostile_appearance = [
            json!(null),
            json!("x"),
            json!(5),
            json!([]),
            json!({ "mode": "neon", "unknown": { "deep": [1, 2] } }),
            json!({ "row_h": "big", "text_scale": null, "reduced_motion": "yes", "font_family": 7 }),
            json!({ "row_h": 1e300, "sidebar_min": -1e300, "sidebar_max": 0, "duration_scale": -5 }),
            json!({ "colors": "red" }),
            json!({ "colors": { "accent": "red", "text": -1, "surface": 4294967295u32, "danger": 1.5, "x": 1 } }),
            json!({ "font_family": "\u{0}\u{7}   ", "colors": { "frame": 4294967296u64 } }),
        ];
        let hostile_overrides =
            [json!(5), json!(null), json!("x"), json!({ "accent": "red" }), json!({ "accent": 4294967295u32 })];
        for (i, appearance) in hostile_appearance.iter().enumerate() {
            let mut v = legacy_state();
            v["appearance"] = appearance.clone();
            v["spaces"][0]["theme"]["overrides"] = hostile_overrides[i % hostile_overrides.len()].clone();
            std::fs::write(&file, v.to_string()).unwrap();
            let data = store::load_checked(&file).unwrap_or_else(|e| panic!("case {i}: {e}"));
            let t = resolve(&data, data.active_space_id);
            assert!(t.row_h >= ROW_H.0 && t.row_h <= ROW_H.2, "case {i}");
            assert!(t.sidebar_min <= t.sidebar_max && t.sidebar_w <= t.sidebar_max, "case {i}");
            assert!(t.rem_px.is_finite() && t.duration_scale >= 0.0, "case {i}");
            for c in [t.frame, t.sidebar, t.surface, t.text, t.accent, t.danger, t.on_accent] {
                assert_eq!(c & !RGB, 0, "case {i}");
            }
        }
        assert!(!dir.join("state.json.corrupt").exists());

        let mut v = legacy_state();
        v["appearance"] = json!({ "row_h": 1e300, "sidebar_min": 9, "colors": { "surface": 4294967295u32 } });
        v["spaces"][0]["theme"]["overrides"] = json!({ "accent": 4294967295u32 });
        let data = parse(v);
        assert_eq!(data.appearance.row_h, Some(ROW_H.2));
        assert_eq!(data.appearance.sidebar_min, Some(SIDEBAR_MIN.0));
        assert_eq!(data.appearance.colors.surface, Some(0xFF_FFFF));
        assert_eq!(data.spaces[0].theme.overrides.accent, Some(0xFF_FFFF));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn boundaries_clamp() {
        let mut data = BrowserData::default_workspace();
        let sid = data.active_space_id;
        for (raw, want) in [(23.0, 24.0), (24.0, 24.0), (48.0, 48.0), (49.0, 48.0), (f32::NAN, 32.0), (f32::INFINITY, 48.0)] {
            data.appearance.row_h = Some(raw);
            assert_eq!(resolve(&data, sid).row_h, want, "{raw}");
        }
        data.appearance.row_h = None;
        data.appearance.text_scale = Some(10.0);
        data.appearance.duration_scale = Some(f32::NEG_INFINITY);
        data.appearance.sidebar_min = Some(400.0);
        data.appearance.sidebar_max = Some(200.0);
        data.sidebar_width = f32::NAN;
        let t = resolve(&data, sid);
        assert_eq!((t.rem_px, t.duration_scale), (24.0, 0.0));
        assert_eq!((t.sidebar_min, t.sidebar_max, t.sidebar_w), (400.0, 400.0, 400.0));
        data.appearance.font_family = Some("x".repeat(500));
        data.appearance.sanitize();
        assert_eq!(data.appearance.font_family.as_ref().map(String::len), Some(FONT_FAMILY_MAX_CHARS));
    }

    #[test]
    fn pinned_colours_reach_minimum_contrast_and_light_surfaces_flip_overlays() {
        let mut data = BrowserData::default_workspace();
        let sid = data.active_space_id;
        data.appearance.colors.surface = Some(0xFFFFFF);
        data.appearance.colors.text = Some(0xEEEEEE);
        let t = resolve(&data, sid);
        assert!(t.light && t.glass_hover.rgb == 0);
        assert!(contrast(t.text, t.surface) >= MIN_TEXT_CONTRAST);
        assert!(contrast(t.accent, t.surface) >= MIN_ACCENT_CONTRAST);
        assert!(contrast(t.success, t.surface) >= MIN_ACCENT_CONTRAST);
        // Only the base colours pinned: the rest follows them to the light side.
        for c in [t.frame, t.sidebar, t.border] {
            assert!(is_light(c), "{c:06x}");
        }
        assert!(contrast(t.text_muted, t.surface) >= MIN_ACCENT_CONTRAST);
        assert!(contrast(t.text, t.surface) > contrast(t.text_muted, t.surface));
        // The Space's own pin beats the global one.
        data.spaces[0].theme.overrides.surface = Some(0x000000);
        let t = resolve(&data, sid);
        assert!(!t.light && t.surface == 0);
        assert!(contrast(t.text, t.surface) >= MIN_TEXT_CONTRAST);
        let mut seed = 0x1234_5678_u32;
        for _ in 0..500 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let (fg, bg) = (seed & RGB, seed.rotate_left(11) & RGB);
            assert!(contrast(ensure_contrast(fg, bg, MIN_TEXT_CONTRAST), bg) >= MIN_TEXT_CONTRAST);
        }
    }

    #[test]
    fn untouched_workspace_resolves_to_todays_values() {
        let mut data = BrowserData::default_workspace();
        for preset in SpaceTheme::presets() {
            data.spaces[0].theme = preset.clone();
            let t = resolve(&data, data.spaces[0].id);
            let got = [t.frame, t.sidebar, t.surface, t.accent, t.text, t.text_muted, t.border];
            let want = [
                preset.frame_bg, preset.sidebar_bg, preset.surface_bg, preset.accent,
                preset.text_primary, preset.text_muted, preset.border,
            ];
            assert_eq!(got, want, "{}", preset.name);
            assert_eq!(t.light, preset.name == "Daylight", "{}", preset.name);
        }
        let t = resolve(&data, data.spaces[0].id);
        assert_eq!((t.sidebar_w, t.sidebar_min, t.sidebar_max, t.row_h), (256.0, 180.0, 380.0, 32.0));
        assert_eq!((t.top_bar_h, t.frame_pad, t.rem_px, t.duration_scale), (38.0, 6.0, 16.0, 1.0));
        assert_eq!((t.font_family, t.reduced_motion), (None, false));
        data.retard_mode = true;
        data.hide_frame = true;
        let t = resolve(&data, SpaceId::new());
        assert_eq!((t.font_family.as_deref(), t.frame_pad), (Some("Comic Sans MS"), 0.0));
        assert_eq!(active_theme(&data), data.spaces[0].theme);
    }

    #[test]
    fn ui_style_round_trips_falls_back_and_resolves_metrics() {
        let mut a = Appearance::default();
        assert_eq!(serde_json::to_string(&a).unwrap(), "{}");
        a.ui_style = UiStyle::Arc;
        let json = serde_json::to_string(&a).unwrap();
        assert_eq!(json, r#"{"ui_style":"arc"}"#);
        assert_eq!(serde_json::from_str::<Appearance>(&json).unwrap().ui_style, UiStyle::Arc);
        assert_eq!(serde_json::from_str::<Appearance>(r#"{"ui_style":"zen"}"#).unwrap().ui_style, UiStyle::Default);

        let mut data = BrowserData::default_workspace();
        let sid = data.active_space_id;
        // (frame_pad, content_radius, tab_radius, fav_radius, row_h)
        for (style, want) in [
            (UiStyle::Default, (6.0, 0.0, 8.0, 10.0, 32.0)),
            (UiStyle::Arc, (8.0, 10.0, 10.0, 12.0, 34.0)),
            (UiStyle::Zendia, (8.0, 8.0, 8.0, 14.0, 36.0)),
        ] {
            data.appearance.ui_style = style;
            let t = resolve(&data, sid);
            assert_eq!((t.ui_style, (t.frame_pad, t.content_radius, t.tab_radius, t.fav_radius, t.row_h)), (style, want));
        }
        data.appearance.row_h = Some(44.0);
        assert_eq!(resolve(&data, sid).row_h, 44.0);
    }

    #[test]
    fn pins_show_in_the_drawn_theme_and_survive_theme_replacement() {
        let mut data = BrowserData::default_workspace();
        data.spaces[0].theme.overrides.accent = Some(0x00ff00);
        data.appearance.colors.frame = Some(0x123456);
        let saved = data.spaces[0].theme.clone();
        let shown = active_theme(&data);
        assert_eq!((shown.accent, shown.frame_bg, shown.overrides), (0x00ff00, 0x123456, ColorOverrides::default()));
        assert_eq!(data.spaces[0].theme, saved, "drawing never writes back");

        let presets = SpaceTheme::presets();
        data.spaces[0].theme.replace_keeping_pins(presets[3].clone());
        assert_eq!(data.spaces[0].theme.overrides.accent, Some(0x00ff00));
        assert_eq!(data.spaces[0].theme.name, presets[3].name);
        // An old theme name is upgraded without losing the Space's pins.
        data.spaces[0].theme = SpaceTheme {
            name: "Midnight Indigo".into(),
            sidebar_bg: 0x151930,
            accent: 0x6c8cff,
            ..data.spaces[0].theme.clone()
        };
        data.upgrade_themes();
        assert_eq!(data.spaces[0].theme.name, presets[0].name);
        assert_eq!(data.spaces[0].theme.overrides.accent, Some(0x00ff00));
    }

    #[test]
    fn ntp_and_cmdbar_resolve_and_clamp() {
        let mut data = BrowserData::default_workspace();
        data.appearance.cmdbar.width = Some(9999.0);
        data.appearance.cmdbar.max_results = Some(99);
        data.appearance.cmdbar.placeholder = Some("  Search\x07 here  ".into());
        data.appearance.ntp.max_favorites = Some(0);
        data.appearance.ntp.max_history = Some(50);
        data.spaces[0].theme.ntp.show_hint = Some(false);
        let t = resolve(&data, data.spaces[0].id);
        assert_eq!(t.cmdbar_width, CMDBAR_WIDTH.2);
        assert_eq!(t.cmdbar_max_results, usize::from(CMDBAR_MAX_RESULTS.2));
        assert_eq!(t.cmdbar_placeholder.as_deref(), Some("Search here"));
        assert_eq!(t.ntp_max_favorites, usize::from(NTP_MAX_FAVORITES.0));
        assert_eq!(t.ntp_max_history, usize::from(NTP_MAX_HISTORY.2));
        assert!(!t.ntp_show_hint);
    }

    #[test]
    fn pack_import_export_and_validation() {
        let mut data = BrowserData::default_workspace();
        data.appearance.row_h = Some(36.0);
        data.appearance.font_family = Some("Inter".into());
        data.spaces[0].theme.overrides.accent = Some(0x5cc8ff);
        data.spaces[0].theme.ntp.show_clock = Some(false);
        let json = export_pack(&data, data.spaces[0].id, "My Pack").unwrap();
        let pack = import_pack(&json).unwrap();
        assert_eq!(pack.name, "My Pack");
        assert_eq!(pack.appearance.row_h, Some(36.0));

        let mut fresh = BrowserData::default_workspace();
        apply_pack(&mut fresh, &pack);
        assert_eq!(fresh.appearance.row_h, Some(36.0));
        assert_eq!(fresh.spaces[0].theme.overrides.accent, Some(0x5cc8ff));
        assert_eq!(fresh.spaces[0].theme.ntp.show_clock, Some(false));

        reset_all(&mut fresh);
        assert!(fresh.appearance.is_default());
        assert!(fresh.spaces[0].theme.overrides.is_empty());
        assert!(fresh.spaces[0].theme.ntp.is_empty());

        // Reject oversized, wrong format, wrong version, bad JSON
        assert!(import_pack(&" ".repeat(MAX_PACK_BYTES + 1)).is_err());
        assert!(import_pack(r#"{"format":"other","version":1,"name":"x"}"#).is_err());
        assert!(import_pack(r#"{"format":"arona-appearance","version":99,"name":"x"}"#).is_err());
        assert!(import_pack("not json").is_err());
    }

    #[test]
    fn reduced_motion_tri_state_respects_os_default_and_explicit_override() {
        let mut data = BrowserData::default_workspace();
        let sid = data.active_space_id;

        data.appearance.reduced_motion = None;
        assert!(!resolve_with_os_motion(&data, sid, false).reduced_motion);
        assert!(resolve_with_os_motion(&data, sid, true).reduced_motion);

        data.appearance.reduced_motion = Some(false);
        assert!(!resolve_with_os_motion(&data, sid, true).reduced_motion);

        data.appearance.reduced_motion = Some(true);
        assert!(resolve_with_os_motion(&data, sid, false).reduced_motion);
    }

    #[test]
    fn window_backdrop_defaults_to_opaque_and_clamps_opacity() {
        let mut data = BrowserData::default_workspace();
        let sid = data.active_space_id;
        let t = resolve(&data, sid);
        assert_eq!(t.window_backdrop, WindowBackdrop::Opaque);
        assert_eq!(t.frost_intensity, FrostIntensity::Medium);
        assert_eq!(t.chrome_alpha, 1.0);
        assert_eq!(t.surface_alpha, 1.0);
        // Default appearance stays empty JSON.
        assert_eq!(serde_json::to_string(&data.appearance).unwrap(), "{}");

        data.appearance.window_backdrop = WindowBackdrop::FrostedGlass;
        let t_frost = resolve(&data, sid);
        assert!((t_frost.chrome_alpha - BACKDROP_OPACITY.1).abs() < 1e-4);
        assert!((t_frost.surface_alpha - SURFACE_OPACITY.1).abs() < 1e-4);

        data.appearance.backdrop_opacity = Some(5.0);
        data.appearance.surface_opacity = Some(5.0);
        let t_hi = resolve(&data, sid);
        assert!((t_hi.chrome_alpha - BACKDROP_OPACITY.2).abs() < 1e-4);
        assert!((t_hi.surface_alpha - SURFACE_OPACITY.2).abs() < 1e-4);

        data.appearance.backdrop_opacity = Some(-1.0);
        data.appearance.surface_opacity = Some(-1.0);
        let t_lo = resolve(&data, sid);
        assert!((t_lo.chrome_alpha - BACKDROP_OPACITY.0).abs() < 1e-4);
        assert!((t_lo.surface_alpha - SURFACE_OPACITY.0).abs() < 1e-4);

        // Round-trip through JSON, and removed legacy values fall back leniently.
        data.appearance.window_backdrop = WindowBackdrop::FrostedGlass;
        data.appearance.frost_intensity = FrostIntensity::Heavy;
        data.appearance.backdrop_opacity = Some(0.38);
        data.appearance.surface_opacity = Some(0.45);
        let json = serde_json::to_string(&data.appearance).unwrap();
        let back: Appearance = serde_json::from_str(&json).unwrap();
        assert_eq!(back.window_backdrop, WindowBackdrop::FrostedGlass);
        assert_eq!(back.frost_intensity, FrostIntensity::Heavy);
        assert_eq!(back.backdrop_opacity, Some(0.38));
        assert_eq!(back.surface_opacity, Some(0.45));

        let legacy: Appearance = serde_json::from_str(r#"{"window_backdrop":"mica"}"#).unwrap();
        assert_eq!(legacy.window_backdrop, WindowBackdrop::Opaque);
    }
}
