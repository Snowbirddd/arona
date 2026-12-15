//! GPUI platform backend for Android: `android-activity` (GameActivity) + `gpui_wgpu`.
#![cfg(target_os = "android")]

pub mod bridge;
mod dispatcher;
mod display;
mod input;
mod jni_util;
mod platform;
mod slot;
mod text;
mod window;

pub use android_activity::AndroidApp;
pub use platform::AndroidPlatform;

/// Run a GPUI app inside `android_main`. Returns when the activity is destroyed.
pub fn run(app: AndroidApp, on_launch: impl FnOnce(&mut gpui::App) + 'static) {
    gpui::Application::with_platform(AndroidPlatform::new(app)).run(on_launch);
}
