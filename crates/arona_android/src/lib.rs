//! Android entry point: GameActivity loads `libarona.so` and calls `android_main`.

pub mod vault_crypto;

#[cfg(target_os = "android")]
mod android_entry {
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::{Arc, OnceLock};

    use arona_core::password_vault::PlatformVaultCrypto;
    use arona_core::{PlatformHttpResponse, store};
    use arona_engine::WebEngine;
    use arona_engine::android_backend::AndroidEngine;
    use arona_ui::{BrowserController, BrowserWindow, SharedBrowser};
    use gpui::{App, AppContext as _, AppLifecyclePhase, WindowOptions};
    use gpui_android::AndroidApp;
    use parking_lot::RwLock;

    use crate::vault_crypto::{load_or_create_data_key, open_with_key, seal_with_key};

    static VAULT_KEY_PATH: OnceLock<PathBuf> = OnceLock::new();

    fn android_http(
        method: &str,
        url: &str,
        agent: &str,
        headers: &str,
        body: &[u8],
        timeout_ms: i32,
        max_bytes: usize,
    ) -> Result<PlatformHttpResponse, String> {
        let resp =
            gpui_android::bridge::http_request(method, url, agent, headers, body, timeout_ms, max_bytes)?;
        Ok(PlatformHttpResponse {
            status_code: resp.status_code,
            body: resp.body,
            etag: resp.etag,
            last_modified: resp.last_modified,
            location: resp.location,
        })
    }

    fn vault_data_key() -> Result<[u8; 32], String> {
        let path = VAULT_KEY_PATH
            .get()
            .ok_or_else(|| "Android vault key path not initialized".to_owned())?;
        load_or_create_data_key(
            path,
            gpui_android::bridge::keystore_protect,
            gpui_android::bridge::keystore_unprotect,
        )
    }

    fn android_vault_protect(plain: &[u8]) -> Result<Vec<u8>, String> {
        let key = vault_data_key()?;
        seal_with_key(&key, plain)
    }

    fn android_vault_unprotect(blob: &[u8]) -> Result<Vec<u8>, String> {
        let key = vault_data_key()?;
        open_with_key(&key, blob)
    }

    fn android_reauth(title: &str, reason: &str, on_result: Box<dyn FnOnce(bool) + Send>) {
        let rx = gpui_android::bridge::prompt_reauth(title, reason);
        std::thread::spawn(move || {
            let ok = futures::executor::block_on(rx).unwrap_or(false);
            on_result(ok);
        });
    }

    fn handle_incoming_urls(urls: Vec<String>, ctrl: &gpui::Entity<BrowserController>, cx: &mut App) {
        for raw in urls {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            if lower.starts_with("arona://sync") {
                ctrl.update(cx, |c, cx| c.apply_sync_pairing(trimmed, cx));
            } else if lower.starts_with("http://") || lower.starts_with("https://") {
                let url = trimmed.to_owned();
                ctrl.update(cx, |c, cx| c.open_url_in_new_tab(url, true, cx));
            }
        }
    }

    #[unsafe(no_mangle)]
    fn android_main(app: AndroidApp) {
        unsafe { std::env::set_var("RUST_BACKTRACE", "1") };
        let data_dir = app.internal_data_path().expect("internal data path");
        // SAFETY: set once before any other thread reads it.
        unsafe { std::env::set_var("ARONA_DATA_DIR", &data_dir) };
        let _ = VAULT_KEY_PATH.set(data_dir.join("passwords.vault.key"));

        arona_core::register_platform_http(android_http);
        arona_core::password_vault::register_platform_vault_crypto(PlatformVaultCrypto {
            protect: android_vault_protect,
            unprotect: android_vault_unprotect,
        });
        arona_core::appearance::register_platform_dark_mode(gpui_android::bridge::is_night_mode);

        arona_state::register_platform_reauth(android_reauth);
        arona_state::register_platform_share(gpui_android::bridge::share_text);
        arona_state::register_platform_open_downloads(gpui_android::bridge::open_downloads);
        arona_state::register_platform_back_enabled(gpui_android::bridge::set_back_enabled);
        arona_state::register_platform_move_to_background(gpui_android::bridge::move_to_background);

        let store_path = store::default_state_path();
        let data = store::load_or_default(&store_path).without_unpinned_tabs();
        let adblock = Arc::new(RwLock::new(Arc::new(data.rebuild_adblock_engine())));
        let (vm, activity) = (app.vm_as_ptr(), app.activity_as_ptr());

        let platform = gpui_android::AndroidPlatform::new(app);
        let platform_for_urls = platform.clone();
        gpui::Application::with_platform(platform).run(move |cx: &mut App| {
            cx.set_app_identity("dev.arona.browser", "Arona");
            let engine: Rc<dyn WebEngine> = Rc::new(
                AndroidEngine::new(vm, activity, Arc::clone(&*adblock.read())).expect("web engine"),
            );
            if data.android_webview_debugging {
                engine.set_webview_debugging(true);
            }
            let controller = cx.new(|_| BrowserController::new(data, store_path, engine, adblock));
            cx.set_global(SharedBrowser(controller.clone()));

            let ctrl_urls = controller.clone();
            gpui::Platform::on_open_urls(
                &*platform_for_urls,
                Box::new({
                    let async_cx = cx.to_async();
                    move |urls| {
                        let ctrl = ctrl_urls.clone();
                        let _ = async_cx.update(|cx| handle_incoming_urls(urls, &ctrl, cx));
                    }
                }),
            );

            let ctrl_back = controller.clone();
            let async_back = cx.to_async();
            gpui_android::bridge::set_back_handler(move || {
                let _ = async_back.update(|cx| {
                    ctrl_back.update(cx, |c, cx| {
                        if !c.handle_android_back(cx) {
                            arona_state::platform_move_to_background();
                        }
                    });
                });
            });

            let ctrl_life = controller.clone();
            cx.on_app_lifecycle(move |phase, cx| {
                if matches!(phase, AppLifecyclePhase::Background) {
                    ctrl_life.update(cx, |c, _| c.save_now());
                }
            })
            .detach();

            let root = controller.clone();
            let opened = cx.open_window(WindowOptions::default(), move |window, cx| {
                cx.new(|cx| BrowserWindow::new(root, window, cx))
            });
            cx.spawn(async move |cx| {
                opened.await.expect("open window");
                cx.update(|cx| {
                    cx.activate(true);
                    controller.update(cx, |ctrl, cx| {
                        ctrl.start_first_run_setup(cx);
                        ctrl.sync_android_back_enabled();
                    });
                });
            })
            .detach();
        });
    }
}
