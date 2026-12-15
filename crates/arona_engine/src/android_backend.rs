//! System WebView backend: one `android.webkit.WebView` per tab, driven through `dev.arona.browser.WebHost`.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use arona_core::adblock::{NetworkDecision, RequestKind};
use arona_core::url_util::extract_host;
use arona_core::{AdblockEngine, PermissionDecision, SitePermissionKind, TabId};
use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JString, JValue};
use jni::sys::{jboolean, jint, jlong};
use jni::{JNIEnv, JavaVM};
use parking_lot::{Mutex, RwLock};

use crate::{PageContextMenuInfo, ParentWindowHandle, SetupChoices, WebEngine, WebEvent, WebRect, WebViewConfig};

/// Maps the desktop `window.chrome.webview.postMessage` onto the `__aronaBridge` object WebHost injects.
const BRIDGE_SHIM: &str = "(function(){var c=window.chrome=window.chrome||{};if(c.webview&&c.webview.postMessage)return;\
c.webview={postMessage:function(m){__aronaBridge.postMessage(typeof m==='string'?m:JSON.stringify(m));}};})();\n";

type SiteRules = HashMap<String, HashMap<SitePermissionKind, PermissionDecision>>;

struct Shared {
    tx: flume::Sender<WebEvent>,
    adblock: RwLock<Arc<AdblockEngine>>,
    live: Mutex<HashSet<TabId>>,
    history: Mutex<HashMap<TabId, (bool, bool)>>,
    perms: RwLock<SiteRules>,
    /// Open page context menus: request id -> tab (so a chosen command reaches the right WebView).
    menus: Mutex<HashMap<u64, TabId>>,
    next_menu: AtomicU64,
}

static SHARED: RwLock<Option<Arc<Shared>>> = RwLock::new(None);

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
                    name: "nativeBridgeMessage".into(),
                    sig: "(Ljava/lang/String;Ljava/lang/String;)V".into(),
                    fn_ptr: native_bridge_message as *mut c_void,
                },
                jni::NativeMethod {
                    name: "nativeShouldBlockWithDetails".into(),
                    sig: "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z".into(),
                    fn_ptr: native_should_block_with_details as *mut c_void,
                },
                jni::NativeMethod {
                    name: "nativeCheckSitePermission".into(),
                    sig: "(Ljava/lang/String;Ljava/lang/String;)I".into(),
                    fn_ptr: native_check_site_permission as *mut c_void,
                },
                jni::NativeMethod {
                    name: "nativeDownloadEvent".into(),
                    sig: "(Ljava/lang/String;IILjava/lang/String;Ljava/lang/String;Ljava/lang/String;JJJ)V".into(),
                    fn_ptr: native_download_event as *mut c_void,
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
            perms: RwLock::default(),
            menus: Mutex::default(),
            next_menu: AtomicU64::new(1),
        });
        *SHARED.write() = Some(shared.clone());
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
    _s2: JString<'l>,
    n1: jint,
    n2: jint,
    bytes: JByteArray<'l>,
) {
    let Some(sh) = SHARED.read().clone() else { return };
    let Ok(tab_id) = s(&mut env, &tab).parse().map(TabId) else { return };
    let a = s(&mut env, &s1);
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
        9 => WebEvent::ViewFocused { tab_id },
        10 => WebEvent::FullscreenModeChanged { tab_id, fullscreen: n1 != 0 },
        11 => match context_menu(&sh, tab_id, &a) {
            Some(info) => WebEvent::PageContextMenuRequested(info),
            None => return,
        },
        _ => return,
    };
    let _ = sh.tx.send(ev);
}

/// Builds the menu info from WebHost's long-press JSON `{cx,cy,bx,by,back,fwd,link,img,page,sel,edit}`.
fn context_menu(sh: &Shared, tab_id: TabId, json: &str) -> Option<PageContextMenuInfo> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let str_of = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let int_of = |k: &str| v[k].as_i64().unwrap_or(0) as i32;
    let flag = |k: &str| v[k].as_bool().unwrap_or(false);
    let selection_text = str_of("sel");
    let edit = flag("edit");
    let has_sel = !selection_text.is_empty();
    let request_id = sh.next_menu.fetch_add(1, Ordering::Relaxed);
    sh.menus.lock().insert(request_id, tab_id);
    Some(PageContextMenuInfo {
        request_id,
        tab_id,
        client_x_px: int_of("cx"),
        client_y_px: int_of("cy"),
        browser_x: int_of("bx"),
        browser_y: int_of("by"),
        can_go_back: flag("back"),
        can_go_forward: flag("fwd"),
        link_url: str_of("link"),
        image_url: str_of("img"),
        page_url: str_of("page"),
        selection_text,
        is_editable: edit,
        can_undo: edit,
        can_redo: edit,
        can_cut: edit && has_sel,
        can_copy: has_sel,
        can_paste: edit,
        can_delete: edit && has_sel,
        can_select_all: true,
        // ponytail: System WebView exposes no spellcheck suggestions.
        misspelled_word: String::new(),
        spelling_suggestions: Vec::new(),
    })
}

/// Desktop `BridgeMessage` (cef_backend/handlers/ui_handlers.rs) subset; same JSON shapes.
#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Bridge {
    Peek {
        url: String,
        #[serde(default)]
        auto: bool,
    },
    Zapped {
        selector: String,
        #[serde(default)]
        nonce: String,
    },
    ZapExit,
    AdblockFilterPicked {
        rule: String,
        #[serde(default)]
        nonce: String,
    },
    Media {
        playing: bool,
        title: String,
    },
    AutofillProbe,
    AutofillRequest {
        entry_id: String,
    },
    AutofillResult {
        filled_username: bool,
        filled_password: bool,
    },
    LoginSubmitted {
        username: String,
        password: String,
    },
    InstallStoreExtension {
        url: String,
    },
    PipNoVideo,
    PipVideoSize {
        width: u32,
        height: u32,
    },
    SetupDone(SetupChoices),
    // ponytail: `cosmetic_query` and unknown types are ignored; Android has no document-start cosmetic bundle yet.
    #[serde(other)]
    Ignored,
}

extern "system" fn native_bridge_message<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>, tab: JString<'l>, json: JString<'l>) {
    let Some(sh) = SHARED.read().clone() else { return };
    let Ok(tab_id) = s(&mut env, &tab).parse().map(TabId) else { return };
    let Ok(msg) = serde_json::from_str::<Bridge>(&s(&mut env, &json)) else { return };
    let ev = match msg {
        Bridge::Peek { url, auto } => WebEvent::PeekRequested { tab_id, url, auto },
        Bridge::Zapped { selector, nonce } => WebEvent::ElementZapped { tab_id, selector, nonce },
        Bridge::ZapExit => WebEvent::ZapModeExited { tab_id },
        Bridge::AdblockFilterPicked { rule, nonce } => WebEvent::AdblockFilterPicked { tab_id, rule, nonce },
        Bridge::Media { playing, title } => WebEvent::MediaState { tab_id, title, playing },
        Bridge::AutofillProbe => WebEvent::AutofillProbe { tab_id },
        Bridge::AutofillRequest { entry_id } => WebEvent::AutofillRequested { tab_id, entry_id },
        Bridge::AutofillResult { filled_username, filled_password } => {
            WebEvent::AutofillResult { tab_id, filled_username, filled_password }
        }
        Bridge::LoginSubmitted { username, password } => WebEvent::LoginSubmitted { tab_id, username, password },
        Bridge::InstallStoreExtension { url } => WebEvent::InstallStoreExtensionRequested { tab_id, url },
        Bridge::PipNoVideo => WebEvent::PipNoVideo { tab_id },
        Bridge::PipVideoSize { width, height } => WebEvent::PipVideoSize { tab_id, width, height },
        Bridge::SetupDone(choices) => WebEvent::SetupFinished { tab_id, choices },
        Bridge::Ignored => return,
    };
    let _ = sh.tx.send(ev);
}

extern "system" fn native_should_block_with_details<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    tab: JString<'l>,
    url: JString<'l>,
    page: JString<'l>,
    kind: JString<'l>,
) -> jboolean {
    let Some(sh) = SHARED.read().clone() else { return 0 };
    let url = s(&mut env, &url);
    if ["data:", "blob:", "chrome-extension:", "extension:", "arona-ext:"].iter().any(|p| url.starts_with(p)) {
        return 0;
    }
    let host = extract_host(&s(&mut env, &page)).unwrap_or_default();
    let kind = match s(&mut env, &kind).as_str() {
        "script" => RequestKind::Script,
        "image" => RequestKind::Image,
        "stylesheet" => RequestKind::Stylesheet,
        "subdocument" => RequestKind::Subdocument,
        "xmlhttprequest" => RequestKind::Xhr,
        "media" => RequestKind::Media,
        _ => RequestKind::Other,
    };
    // ponytail: Redirect (neutered-resource) decisions are blocked outright; WebResourceResponse could serve the stub later.
    // RewriteUrl is ignored: shouldInterceptRequest cannot rewrite a request.
    let blocked = matches!(sh.adblock.read().check_network_decision(&url, &host, kind), NetworkDecision::Block | NetworkDecision::Redirect(_));
    if blocked {
        if let Ok(tab_id) = s(&mut env, &tab).parse().map(TabId) {
            let _ = sh.tx.send(WebEvent::AdBlocked { tab_id, url, host });
        }
    }
    blocked.into()
}

/// Same host/www fallbacks as the desktop `lookup_site_permission`.
fn site_decision(rules: &SiteRules, host: &str, kind: SitePermissionKind) -> PermissionDecision {
    let host = host.to_ascii_lowercase();
    let bare = host.strip_prefix("www.").unwrap_or(&host).to_owned();
    [host.clone(), bare.clone(), format!("www.{bare}")]
        .iter()
        .find_map(|h| rules.get(h).and_then(|m| m.get(&kind)).copied())
        .unwrap_or_default()
}

extern "system" fn native_check_site_permission<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>, origin: JString<'l>, kind: JString<'l>) -> jint {
    let Some(sh) = SHARED.read().clone() else { return 0 };
    let kind = match s(&mut env, &kind).as_str() {
        "camera" => SitePermissionKind::Camera,
        "microphone" => SitePermissionKind::Microphone,
        "geolocation" => SitePermissionKind::Geolocation,
        _ => return 2,
    };
    let Some(host) = extract_host(&s(&mut env, &origin)) else { return 0 };
    match site_decision(&sh.perms.read(), &host, kind) {
        PermissionDecision::Ask => 0,
        PermissionDecision::Allow => 1,
        PermissionDecision::Block => 2,
    }
}

/// `state`: 0 started, 1 progress, 2 done, 3 canceled, 4 failed, 5 paused (see WebHost.DL_*).
extern "system" fn native_download_event<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    tab: JString<'l>,
    id: jint,
    state: jint,
    filename: JString<'l>,
    url: JString<'l>,
    path: JString<'l>,
    received: jlong,
    total: jlong,
    speed: jlong,
) {
    let Some(sh) = SHARED.read().clone() else { return };
    let Ok(tab_id) = s(&mut env, &tab).parse().map(TabId) else { return };
    let (filename, url, save_path) = (s(&mut env, &filename), s(&mut env, &url), s(&mut env, &path));
    let cef_id = id as u32;
    let ev = if state == 0 {
        WebEvent::DownloadStarted { tab_id, cef_id: Some(cef_id), filename, url, save_path }
    } else {
        WebEvent::DownloadUpdated {
            cef_id,
            filename,
            url,
            save_path,
            received_bytes: received.max(0) as u64,
            total_bytes: total.max(0) as u64,
            speed_bps: speed.max(0) as u64,
            is_in_progress: matches!(state, 1 | 5),
            is_complete: state == 2,
            is_canceled: state == 3,
            is_interrupted: state == 4,
            is_paused: state == 5,
        }
    };
    let _ = sh.tx.send(ev);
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
        let script = env.new_string(format!("{BRIDGE_SHIM}{}", c.init_script)).map_err(|e| e.to_string())?;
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

    fn set_muted(&self, tab: TabId, muted: bool) {
        self.tab_call("setMuted", tab, "Z", &[JValue::Bool(muted.into())]);
    }
    fn set_desktop_mode(&self, tab: TabId, enabled: bool) {
        self.tab_call("setDesktopMode", tab, "Z", &[JValue::Bool(enabled.into())]);
    }
    fn set_webview_debugging(&self, enabled: bool) {
        self.call("setWebviewDebugging", "(Z)V", &[JValue::Bool(enabled.into())]);
    }
    fn update_site_permissions(&self, rules: SiteRules) {
        let rules = rules.into_iter().map(|(h, m)| (h.trim().to_ascii_lowercase(), m)).collect();
        *self.shared.perms.write() = rules;
    }
    fn start_download_url(&self, tab: TabId, url: &str) {
        self.tab_str("startDownloadUrl", tab, url);
    }
    fn cancel_download(&self, cef_id: u32) {
        self.call("cancelDownload", "(I)V", &[JValue::Int(cef_id as i32)]);
    }
    fn exit_fullscreen(&self, tab: TabId) {
        self.tab_call("exitFullscreen", tab, "", &[]);
    }
    fn run_page_context_menu_command(&self, request_id: u64, command_id: i32) {
        if let Some(tab) = self.shared.menus.lock().remove(&request_id) {
            self.tab_call("menuCommand", tab, "I", &[JValue::Int(command_id)]);
        }
    }
    fn dismiss_page_context_menu(&self, request_id: u64) {
        self.shared.menus.lock().remove(&request_id);
    }
    // ponytail: the System WebView has no spellcheck API; the setting is accepted and ignored.
    fn set_spellcheck(&self, _enabled: bool, _languages: Vec<String>) {}
    fn capture_view_png_bytes(&self, tab: TabId) -> Option<Vec<u8>> {
        let mut env = self.vm.attach_current_thread().ok()?;
        let t = env.new_string(tab.to_string()).ok()?;
        let r = env.call_method(&self.host, "capturePng", "(Ljava/lang/String;)[B", &[JValue::Object(&t)]);
        let Ok(obj) = r.and_then(|v| v.l()) else {
            let _ = env.exception_clear();
            return None;
        };
        if obj.is_null() {
            return None;
        }
        env.convert_byte_array(JByteArray::from(obj)).ok()
    }
    fn capture_view_png(&self, tab: TabId, dest: &Path) -> Result<PathBuf, String> {
        let png = self.capture_view_png_bytes(tab).ok_or("capture unavailable")?;
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(dest, png).map_err(|e| e.to_string())?;
        Ok(dest.to_path_buf())
    }
    fn set_zoom(&self, tab: TabId, factor: f64) {
        self.tab_call("setZoom", tab, "D", &[JValue::Double(factor)]);
    }
    fn execute_script(&self, tab: TabId, js: &str) {
        self.tab_str("exec", tab, js);
    }
    fn update_init_script(&self, tab: TabId, js: &str) {
        self.tab_str("setInitScript", tab, &format!("{BRIDGE_SHIM}{js}"));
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
