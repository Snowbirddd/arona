//! System WebView backend: one `android.webkit.WebView` per tab, driven through `dev.arona.browser.WebHost`.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::{Arc, OnceLock};

use arona_core::{AdblockEngine, TabId};
use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JString, JValue};
use jni::sys::{jboolean, jint};
use jni::{JNIEnv, JavaVM};
use parking_lot::{Mutex, RwLock};

use crate::{ParentWindowHandle, WebEngine, WebEvent, WebRect, WebViewConfig};

struct Shared {
    tx: flume::Sender<WebEvent>,
    adblock: RwLock<Arc<AdblockEngine>>,
    live: Mutex<HashSet<TabId>>,
    history: Mutex<HashMap<TabId, (bool, bool)>>,
}

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

pub struct AndroidEngine {
    vm: JavaVM,
    host: GlobalRef,
    shared: Arc<Shared>,
    rx: flume::Receiver<WebEvent>,
}

impl AndroidEngine {
    /// `vm` / `activity` come from `AndroidApp::vm_as_ptr` / `activity_as_ptr`.
    pub fn new(vm: *mut c_void, activity: *mut c_void, adblock: Arc<AdblockEngine>) -> Result<Self, String> {
        let vm = unsafe { JavaVM::from_raw(vm.cast()) }.map_err(|e| e.to_string())?;
        let mut env = vm.attach_current_thread_permanently().map_err(|e| e.to_string())?;
        let activity = unsafe { JObject::from_raw(activity.cast()) };
        // Native threads only see the system class loader, so load app classes through the activity's.
        let loader = env.call_method(&activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[]).and_then(|v| v.l()).map_err(|e| e.to_string())?;
        let name = env.new_string("dev.arona.browser.WebHost").map_err(|e| e.to_string())?;
        let class = env
            .call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&name)])
            .and_then(|v| v.l())
            .map_err(|e| e.to_string())?;
        let class = JClass::from(class);
        env.register_native_methods(
            &class,
            &[
                jni::NativeMethod {
                    name: "nativeEvent".into(),
                    sig: "(ILjava/lang/String;Ljava/lang/String;Ljava/lang/String;II[B)V".into(),
                    fn_ptr: native_event as *mut c_void,
                },
                jni::NativeMethod {
                    name: "nativeShouldBlock".into(),
                    sig: "(Ljava/lang/String;Ljava/lang/String;)Z".into(),
                    fn_ptr: native_should_block as *mut c_void,
                },
            ],
        )
        .map_err(|e| e.to_string())?;
        let host = env
            .get_field(&activity, "webHost", "Ldev/arona/browser/WebHost;")
            .and_then(|v| v.l())
            .map_err(|e| e.to_string())?;
        if host.is_null() {
            return Err("WebHost not ready".into());
        }
        let host = env.new_global_ref(host).map_err(|e| e.to_string())?;
        let (tx, rx) = flume::unbounded();
        let shared = Arc::new(Shared {
            tx,
            adblock: RwLock::new(adblock),
            live: Mutex::default(),
            history: Mutex::default(),
        });
        let _ = SHARED.set(shared.clone());
        let _ = shared.tx.send(WebEvent::EnvironmentReady);
        Ok(Self { vm, host, shared, rx })
    }

    fn call(&self, method: &str, sig: &str, args: &[JValue]) {
        let Ok(mut env) = self.vm.attach_current_thread() else { return };
        if env.call_method(&self.host, method, sig, args).is_err() {
            let _ = env.exception_clear();
        }
    }

    fn tab_call(&self, method: &str, tab: TabId, extra_sig: &str, extra: &[JValue]) {
        let Ok(mut env) = self.vm.attach_current_thread() else { return };
        let Ok(t) = env.new_string(tab.to_string()) else { return };
        let mut args = vec![JValue::Object(&t)];
        args.extend_from_slice(extra);
        if env.call_method(&self.host, method, &format!("(Ljava/lang/String;{extra_sig})V"), &args).is_err() {
            let _ = env.exception_clear();
        }
    }

    fn tab_str(&self, method: &str, tab: TabId, s: &str) {
        let Ok(mut env) = self.vm.attach_current_thread() else { return };
        let Ok(js) = env.new_string(s) else { return };
        self.tab_call(method, tab, "Ljava/lang/String;", &[JValue::Object(&js)]);
    }
}

fn s(env: &mut JNIEnv, v: &JString) -> String {
    if v.is_null() { String::new() } else { env.get_string(v).map(Into::into).unwrap_or_default() }
}

extern "system" fn native_event<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    kind: jint,
    tab: JString<'l>,
    s1: JString<'l>,
    s2: JString<'l>,
    n1: jint,
    n2: jint,
    bytes: JByteArray<'l>,
) {
    let Some(sh) = SHARED.get() else { return };
    let Ok(tab_id) = s(&mut env, &tab).parse().map(TabId) else { return };
    let a = s(&mut env, &s1);
    let b = s(&mut env, &s2);
    let png = if bytes.is_null() { None } else { env.convert_byte_array(&bytes).ok() };
    let ev = match kind {
        0 => {
            sh.live.lock().insert(tab_id);
            WebEvent::ViewReady { tab_id }
        }
        1 => WebEvent::NavigationStarting { tab_id, url: a },
        2 => WebEvent::NavigationCompleted { tab_id, success: n1 != 0 },
        3 => WebEvent::UrlChanged { tab_id, url: a },
        4 => WebEvent::TitleChanged { tab_id, title: a },
        5 => WebEvent::FaviconChanged { tab_id, favicon_url: a, png_bytes: png },
        6 => {
            sh.history.lock().insert(tab_id, (n1 != 0, n2 != 0));
            WebEvent::HistoryChanged { tab_id, can_go_back: n1 != 0, can_go_forward: n2 != 0 }
        }
        7 => WebEvent::NewWindowRequested { tab_id, url: a, activate: n1 != 0 },
        8 => WebEvent::DownloadStarted { tab_id, cef_id: None, filename: b, url: a, save_path: String::new() },
        9 => WebEvent::ViewFocused { tab_id },
        10 => WebEvent::FullscreenModeChanged { tab_id, fullscreen: n1 != 0 },
        _ => return,
    };
    let _ = sh.tx.send(ev);
}

extern "system" fn native_should_block<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    url: JString<'l>,
    page: JString<'l>,
) -> jboolean {
    let Some(sh) = SHARED.get() else { return 0 };
    let url = s(&mut env, &url);
    let host = url::Url::parse(&s(&mut env, &page)).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default();
    sh.adblock.read().should_block(&url, &host).into()
}

impl WebEngine for AndroidEngine {
    fn backend_name(&self) -> &'static str {
        "android-webview"
    }
    fn event_receiver(&self) -> flume::Receiver<WebEvent> {
        self.rx.clone()
    }
    fn is_environment_ready(&self) -> bool {
        true
    }

    fn create_view(&self, _parent: ParentWindowHandle, c: WebViewConfig) -> Result<(), String> {
        if self.has_view(c.tab_id) {
            return Ok(());
        }
        self.shared.live.lock().insert(c.tab_id);
        let mut env = self.vm.attach_current_thread().map_err(|e| e.to_string())?;
        let tab = env.new_string(c.tab_id.to_string()).map_err(|e| e.to_string())?;
        let url = env.new_string(&c.initial_url).map_err(|e| e.to_string())?;
        let script = env.new_string(&c.init_script).map_err(|e| e.to_string())?;
        env.call_method(
            &self.host,
            "create",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;ZI)V",
            &[
                JValue::Object(&tab),
                JValue::Object(&url),
                JValue::Object(&script),
                JValue::Bool(c.incognito.into()),
                JValue::Int(c.bg_rgb as i32),
            ],
        )
        .map_err(|e| {
            let _ = env.exception_clear();
            e.to_string()
        })?;
        Ok(())
    }
    fn navigate(&self, tab: TabId, url: &str) {
        self.tab_str("navigate", tab, url);
    }
    fn go_back(&self, tab: TabId) {
        self.tab_call("back", tab, "", &[]);
    }
    fn go_forward(&self, tab: TabId) {
        self.tab_call("forward", tab, "", &[]);
    }
    fn can_go_back(&self, tab: TabId) -> bool {
        self.shared.history.lock().get(&tab).is_some_and(|h| h.0)
    }
    fn can_go_forward(&self, tab: TabId) -> bool {
        self.shared.history.lock().get(&tab).is_some_and(|h| h.1)
    }
    fn reload(&self, tab: TabId) {
        self.tab_call("reload", tab, "", &[]);
    }

    fn set_bounds(&self, tab: TabId, r: WebRect, visible: bool) {
        self.tab_call(
            "setBounds",
            tab,
            "IIIIZ",
            &[JValue::Int(r.x), JValue::Int(r.y), JValue::Int(r.width), JValue::Int(r.height), JValue::Bool(visible.into())],
        );
    }
    fn focus_view(&self, tab: TabId) {
        self.tab_call("focus", tab, "", &[]);
    }
    fn toggle_maximize(&self, _parent: ParentWindowHandle) {}

    fn clear_site_cookies(&self, host: &str) {
        let Ok(mut env) = self.vm.attach_current_thread() else { return };
        let Ok(h) = env.new_string(host) else { return };
        self.call("clearCookies", "(Ljava/lang/String;)V", &[JValue::Object(&h)]);
    }

    fn set_muted(&self, _tab: TabId, _muted: bool) {}
    fn set_zoom(&self, tab: TabId, factor: f64) {
        self.tab_call("setZoom", tab, "D", &[JValue::Double(factor)]);
    }
    fn execute_script(&self, tab: TabId, js: &str) {
        self.tab_str("exec", tab, js);
    }
    fn update_init_script(&self, tab: TabId, js: &str) {
        self.tab_str("setInitScript", tab, js);
    }
    fn open_devtools(&self, _tab: TabId) {}

    fn find_in_page(&self, tab: TabId, query: &str, forward: bool) {
        let Ok(mut env) = self.vm.attach_current_thread() else { return };
        let Ok(q) = env.new_string(query) else { return };
        self.tab_call("find", tab, "Ljava/lang/String;Z", &[JValue::Object(&q), JValue::Bool(forward.into())]);
    }
    fn clear_find(&self, tab: TabId) {
        self.tab_call("clearFind", tab, "", &[]);
    }

    fn close_view(&self, tab: TabId) {
        self.shared.live.lock().remove(&tab);
        self.shared.history.lock().remove(&tab);
        self.tab_call("close", tab, "", &[]);
    }
    fn update_adblock(&self, engine: Arc<AdblockEngine>) {
        *self.shared.adblock.write() = engine;
    }
    fn has_view(&self, tab: TabId) -> bool {
        self.shared.live.lock().contains(&tab)
    }
    fn is_view_live(&self, tab: TabId) -> bool {
        self.has_view(tab)
    }

    fn list_extensions(&self, _profile: &str) {}
    fn add_extension(&self, _profile: &str, _folder: &str) {}
    fn set_extension_enabled(&self, _profile: &str, _id: &str, _enabled: bool) {}
    fn remove_extension(&self, _profile: &str, _id: &str) {}
}
