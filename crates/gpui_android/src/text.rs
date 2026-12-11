//! Cosmic-text over Android's system fonts. fontdb doesn't scan /system/fonts, so the few
//! families the UI needs are loaded by hand (the full directory is >100 MB).

use gpui::PlatformTextSystem;
use gpui_wgpu::CosmicTextSystem;
use std::borrow::Cow;

const PREFIXES: &[&str] = &[
    "Roboto", "NotoColorEmoji", "NotoSansCJK", "NotoSansSymbols", "DroidSansMono", "NotoSerif-",
];

pub(crate) fn system() -> CosmicTextSystem {
    let sys = CosmicTextSystem::new_without_system_fonts("Roboto");
    let mut fonts: Vec<Cow<'static, [u8]>> = Vec::new();
    if let Ok(dir) = std::fs::read_dir("/system/fonts") {
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let is_font = name.ends_with(".ttf") || name.ends_with(".otf") || name.ends_with(".ttc");
            if is_font && PREFIXES.iter().any(|p| name.starts_with(p)) {
                if let Ok(bytes) = std::fs::read(e.path()) {
                    fonts.push(Cow::Owned(bytes));
                }
            }
        }
    }
    if let Err(e) = sys.add_fonts(fonts) {
        log::error!("loading system fonts: {e:#}");
    }
    sys
}
