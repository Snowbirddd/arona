//! Android entry point: GameActivity loads `libarona.so` and calls `android_main`.
#![cfg(target_os = "android")]

use std::rc::Rc;
use std::sync::Arc;

use arona_core::store;
use arona_engine::WebEngine;
use arona_engine::android_backend::AndroidEngine;
use arona_ui::{BrowserController, BrowserWindow, SharedBrowser};
use gpui::{App, AppContext as _, WindowOptions};
use gpui_android::AndroidApp;
use parking_lot::RwLock;

#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    unsafe { std::env::set_var("RUST_BACKTRACE", "1") };
    let data_dir = app.internal_data_path().expect("internal data path");
    // SAFETY: set once before any other thread reads it.
    unsafe { std::env::set_var("ARONA_DATA_DIR", &data_dir) };
    let store_path = store::default_state_path();
    let data = store::load_or_default(&store_path).without_unpinned_tabs();
    let adblock = Arc::new(RwLock::new(Arc::new(data.rebuild_adblock_engine())));
    let (vm, activity) = (app.vm_as_ptr(), app.activity_as_ptr());

    gpui_android::run(app, move |cx: &mut App| {
        cx.set_app_identity("dev.arona.browser", "Arona");
        let engine: Rc<dyn WebEngine> = Rc::new(
            AndroidEngine::new(vm, activity, Arc::clone(&*adblock.read())).expect("web engine"),
        );
        let controller = cx.new(|_| BrowserController::new(data, store_path, engine, adblock));
        cx.set_global(SharedBrowser(controller.clone()));
        let root = controller.clone();
        let opened = cx.open_window(WindowOptions::default(), move |window, cx| {
            cx.new(|cx| BrowserWindow::new(root, window, cx))
        });
        cx.spawn(async move |cx| {
            opened.await.expect("open window");
            cx.update(|cx| {
                cx.activate(true);
                controller.update(cx, |ctrl, cx| ctrl.start_first_run_setup(cx));
            });
        })
        .detach();
    });
}
