//! JNI bridge to `dev.arona.browser.{MainActivity,PlatformBridge}`.
//!
//! Java -> Rust: natives are registered at runtime (`RegisterNatives`) by [`init`], the same way
//! `arona_engine::android_backend` does for `WebHost`. They only queue into [`INBOX`] / resolve
//! pending oneshots and wake the main loop, so they are safe on any thread.
//! Rust -> Java: the public functions below attach the calling thread and call static helpers.

use android_activity::{AndroidApp, AndroidAppWaker};
use futures::channel::oneshot;
use jni::{
    JNIEnv, JavaVM, NativeMethod,
    objects::{GlobalRef, JByteArray, JClass, JObject, JObjectArray, JString, JValue},
    sys::{jboolean, jint, jlong},
};
use parking_lot::Mutex;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::c_void,
    path::PathBuf,
    sync::{
        Arc, LazyLock, OnceLock,
        atomic::{AtomicI64, Ordering},
    },
};

pub struct AndroidHttpResponse {
    pub status_code: u32,
    pub body: Vec<u8>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub location: Option<String>,
}

struct Ctx {
    vm: JavaVM,
    activity: GlobalRef,
    bridge: GlobalRef,
    waker: AndroidAppWaker,
}

static CTX: Mutex<Option<Arc<Ctx>>> = Mutex::new(None);
static NATIVES_REGISTERED: OnceLock<()> = OnceLock::new();
static NEXT_ID: AtomicI64 = AtomicI64::new(1);

type PathResult = anyhow::Result<Option<Vec<PathBuf>>>;
static REAUTH: LazyLock<Mutex<HashMap<i64, oneshot::Sender<bool>>>> = LazyLock::new(Default::default);
static PATHS: LazyLock<Mutex<HashMap<i64, oneshot::Sender<PathResult>>>> = LazyLock::new(Default::default);

/// Events from Java that the platform loop must handle on its own thread.
struct Inbox {
    urls: Vec<String>,
    /// (top, left, bottom, right, ime_bottom) in physical px; sticky once reported.
    insets: Option<[i32; 5]>,
    insets_dirty: bool,
    appearance: bool,
    back: bool,
}

static INBOX: Mutex<Inbox> =
    Mutex::new(Inbox { urls: Vec::new(), insets: None, insets_dirty: false, appearance: false, back: false });

pub(crate) struct Drained {
    pub urls: Vec<String>,
    pub insets: bool,
    pub appearance: bool,
    pub back: bool,
}

/// Take pending events. URLs stay queued while `keep_urls` (no `on_open_urls` callback yet), so a
/// launch URL is delivered once GPUI registers its handler.
pub(crate) fn drain(keep_urls: bool) -> Drained {
    let mut i = INBOX.lock();
    Drained {
        urls: if keep_urls { Vec::new() } else { std::mem::take(&mut i.urls) },
        insets: std::mem::take(&mut i.insets_dirty),
        appearance: std::mem::take(&mut i.appearance),
        back: std::mem::take(&mut i.back),
    }
}

/// Latest insets reported by `MainActivity` (None until the first report).
pub(crate) fn insets_px() -> Option<[i32; 5]> {
    INBOX.lock().insets
}

fn wake() {
    if let Some(c) = CTX.lock().as_ref() {
        c.waker.wake();
    }
}

fn es(e: impl std::fmt::Display) -> String {
    e.to_string()
}

// ---- init ------------------------------------------------------------------------------------

pub(crate) fn init(app: &AndroidApp) {
    if let Err(e) = try_init(app) {
        log::error!("android bridge init failed: {e}");
    }
}

fn load_class<'l>(env: &mut JNIEnv<'l>, loader: &JObject, name: &str) -> Result<JClass<'l>, String> {
    let name = env.new_string(name).map_err(es)?;
    let class = env
        .call_method(loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&name)])
        .and_then(|v| v.l())
        .map_err(es)?;
    Ok(JClass::from(class))
}

fn native(name: &str, sig: &str, f: *mut c_void) -> NativeMethod {
    NativeMethod { name: name.into(), sig: sig.into(), fn_ptr: f }
}

fn try_init(app: &AndroidApp) -> Result<(), String> {
    // SAFETY: pointers come from android-activity and stay valid for the app's lifetime.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(es)?;
    let (activity_ref, bridge_ref) = {
        let mut env = vm.attach_current_thread_permanently().map_err(es)?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
        // Native threads only see the system class loader, so go through the activity's.
        let loader = env
            .call_method(&activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
            .and_then(|v| v.l())
            .map_err(es)?;
        let main = load_class(&mut env, &loader, "dev.arona.browser.MainActivity")?;
        let bridge = load_class(&mut env, &loader, "dev.arona.browser.PlatformBridge")?;
        if NATIVES_REGISTERED.get().is_none() {
            env.register_native_methods(
                &main,
                &[
                    native("nativeInsetsChanged", "(IIIII)V", native_insets as *mut c_void),
                    native("nativeOpenUrl", "(Ljava/lang/String;)V", native_open_url as *mut c_void),
                    native("nativePathResult", "(J[Ljava/lang/String;)V", native_path_result as *mut c_void),
                    native("nativeAppearanceChanged", "()V", native_appearance as *mut c_void),
                    native("nativeBackPressed", "()V", native_back as *mut c_void),
                ],
            )
            .map_err(es)?;
            env.register_native_methods(&bridge, &[native("nativeReauthResult", "(JZ)V", native_reauth as *mut c_void)])
                .map_err(es)?;
            let _ = NATIVES_REGISTERED.set(());
        }
        (env.new_global_ref(&activity).map_err(es)?, env.new_global_ref(&bridge).map_err(es)?)
    };
    *CTX.lock() = Some(Arc::new(Ctx { vm, activity: activity_ref, bridge: bridge_ref, waker: app.create_waker() }));
    // Flushes the launch URL / first insets that Java buffered before the natives existed.
    with_env(|env, act, _| env.call_method(act, "onNativeReady", "()V", &[]).map(|_| ()))
}

// ---- natives (Java -> Rust) ------------------------------------------------------------------

extern "system" fn native_insets<'l>(_: JNIEnv<'l>, _: JClass<'l>, top: jint, left: jint, bottom: jint, right: jint, ime: jint) {
    let mut i = INBOX.lock();
    i.insets = Some([top, left, bottom, right, ime]);
    i.insets_dirty = true;
    drop(i);
    wake();
}

extern "system" fn native_open_url<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, url: JString<'l>) {
    if let Ok(s) = env.get_string(&url) {
        INBOX.lock().urls.push(s.into());
        wake();
    }
}

extern "system" fn native_appearance<'l>(_: JNIEnv<'l>, _: JClass<'l>) {
    INBOX.lock().appearance = true;
    wake();
}

extern "system" fn native_back<'l>(_: JNIEnv<'l>, _: JClass<'l>) {
    INBOX.lock().back = true;
    wake();
}

extern "system" fn native_reauth<'l>(_: JNIEnv<'l>, _: JClass<'l>, req: jlong, ok: jboolean) {
    if let Some(tx) = REAUTH.lock().remove(&req) {
        tx.send(ok != 0).ok();
    }
}

extern "system" fn native_path_result<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, req: jlong, paths: JObjectArray<'l>) {
    let mut out = None;
    if !paths.is_null() {
        let n = env.get_array_length(&paths).unwrap_or(0);
        let list: Vec<PathBuf> = (0..n)
            .filter_map(|i| {
                let o = env.get_object_array_element(&paths, i).ok()?;
                env.get_string(&JString::from(o)).ok().map(|s| PathBuf::from(String::from(s)))
            })
            .collect();
        if !list.is_empty() {
            out = Some(list);
        }
    }
    if let Some(tx) = PATHS.lock().remove(&req) {
        tx.send(Ok(out)).ok();
    }
}

// ---- Rust -> Java ----------------------------------------------------------------------------

fn take_exception(env: &mut JNIEnv) -> Option<String> {
    if !env.exception_check().unwrap_or(false) {
        return None;
    }
    let ex = env.exception_occurred().ok()?;
    env.exception_clear().ok()?;
    let s = env.call_method(&ex, "toString", "()Ljava/lang/String;", &[]).ok()?.l().ok()?;
    env.get_string(&JString::from(s)).ok().map(Into::into)
}

/// Runs `f` on the attached current thread with (env, activity, PlatformBridge class).
/// A pending Java exception becomes the `Err` text.
fn with_env<R>(f: impl FnOnce(&mut JNIEnv, &JObject, &JClass) -> jni::errors::Result<R>) -> Result<R, String> {
    let c = CTX.lock().clone().ok_or("android bridge not initialised")?;
    let mut env = c.vm.attach_current_thread().map_err(es)?;
    // SAFETY: the GlobalRef keeps the class alive; JClass has no Drop.
    let cls = unsafe { JClass::from_raw(c.bridge.as_obj().as_raw()) };
    let r = f(&mut env, c.activity.as_obj(), &cls);
    match take_exception(&mut env) {
        Some(msg) => Err(msg),
        None => r.map_err(es),
    }
}

fn opt_str(env: &mut JNIEnv, o: &JObject, field: &str) -> jni::errors::Result<Option<String>> {
    let v = env.get_field(o, field, "Ljava/lang/String;")?.l()?;
    if v.is_null() { Ok(None) } else { Ok(Some(env.get_string(&JString::from(v))?.into())) }
}

fn bytes(env: &mut JNIEnv, o: JObject) -> jni::errors::Result<Vec<u8>> {
    if o.is_null() { Ok(Vec::new()) } else { env.convert_byte_array(JByteArray::from(o)) }
}

/// One HTTP exchange via `HttpURLConnection`. Redirects are NOT followed (caller re-validates each hop).
/// `headers` is `"Name: value"` lines separated by `\n`.
pub fn http_request(
    method: &str,
    url: &str,
    agent: &str,
    headers: &str,
    body: &[u8],
    timeout_ms: i32,
    max_bytes: usize,
) -> Result<AndroidHttpResponse, String> {
    let (resp, error) = with_env(|env, _, cls| {
        let (m, u, a, h) = (env.new_string(method)?, env.new_string(url)?, env.new_string(agent)?, env.new_string(headers)?);
        let b = env.byte_array_from_slice(body)?;
        let r = env
            .call_static_method(
                cls,
                "httpRequest",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[BII)Ldev/arona/browser/PlatformBridge$HttpResult;",
                &[
                    JValue::Object(&m),
                    JValue::Object(&u),
                    JValue::Object(&a),
                    JValue::Object(&h),
                    JValue::Object(&b),
                    JValue::Int(timeout_ms),
                    JValue::Int(max_bytes.min(i32::MAX as usize) as i32),
                ],
            )?
            .l()?;
        let status = env.get_field(&r, "status", "I")?.i()?;
        let body = env.get_field(&r, "body", "[B")?.l()?;
        let body = bytes(env, body)?;
        let resp = AndroidHttpResponse {
            status_code: status.max(0) as u32,
            body,
            etag: opt_str(env, &r, "etag")?,
            last_modified: opt_str(env, &r, "lastModified")?,
            location: opt_str(env, &r, "location")?,
        };
        Ok((resp, opt_str(env, &r, "error")?))
    })?;
    match error {
        Some(e) => Err(e),
        None => Ok(resp),
    }
}

fn keystore_call(method: &str, input: &[u8]) -> Result<Vec<u8>, String> {
    with_env(|env, _, cls| {
        let i = env.byte_array_from_slice(input)?;
        let o = env.call_static_method(cls, method, "([B)[B", &[JValue::Object(&i)])?.l()?;
        bytes(env, o)
    })
}

/// AES-256-GCM under a hardware-backed Keystore key; output is `iv(12) || ciphertext+tag`.
pub fn keystore_protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    keystore_call("keystoreProtect", plain)
}

pub fn keystore_unprotect(blob: &[u8]) -> Result<Vec<u8>, String> {
    keystore_call("keystoreUnprotect", blob)
}

/// Biometric / device-credential prompt. Resolves `false` on cancel or error.
pub fn prompt_reauth(title: &str, subtitle: &str) -> oneshot::Receiver<bool> {
    let (tx, rx) = oneshot::channel();
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    REAUTH.lock().insert(id, tx);
    let r = with_env(|env, act, cls| {
        let (t, s) = (env.new_string(title)?, env.new_string(subtitle)?);
        env.call_static_method(
            cls,
            "promptReauth",
            "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;J)V",
            &[JValue::Object(act), JValue::Object(&t), JValue::Object(&s), JValue::Long(id)],
        )
        .map(|_| ())
    });
    if let Err(e) = r {
        log::error!("promptReauth: {e}");
        if let Some(tx) = REAUTH.lock().remove(&id) {
            tx.send(false).ok();
        }
    }
    rx
}

fn activity_str_call(method: &str, strings: &[&str]) {
    let r = with_env(|env, act, cls| {
        let js = strings.iter().map(|s| env.new_string(s)).collect::<Result<Vec<_>, _>>()?;
        let mut args = vec![JValue::Object(act)];
        args.extend(js.iter().map(|s| JValue::Object(s)));
        let sig = format!("(Landroid/app/Activity;{})V", "Ljava/lang/String;".repeat(strings.len()));
        env.call_static_method(cls, method, &sig, &args).map(|_| ())
    });
    if let Err(e) = r {
        log::error!("{method}: {e}");
    }
}

pub fn share_text(title: &str, text: &str) {
    activity_str_call("shareText", &[title, text]);
}

pub fn open_downloads() {
    activity_str_call("openAndroidDownloads", &[]);
}

/// Falls back to dark (the pre-bridge behaviour) if the call fails.
pub fn is_night_mode() -> bool {
    with_env(|env, act, cls| {
        env.call_static_method(cls, "isNightMode", "(Landroid/app/Activity;)Z", &[JValue::Object(act)])?.z()
    })
    .unwrap_or(true)
}

/// Soft-keyboard height in physical px (0 when hidden or not yet reported).
pub fn ime_bottom_px() -> i32 {
    insets_px().map_or(0, |i| i[4])
}

fn activity_call(method: &str, sig: &str, args: &[JValue]) {
    if let Err(e) = with_env(|env, act, _| env.call_method(act, method, sig, args).map(|_| ())) {
        log::error!("{method}: {e}");
    }
}

pub fn move_to_background() {
    activity_call("moveAppToBackground", "()V", &[]);
}

thread_local! {
    static BACK_HANDLER: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    static BACK_ENABLED: Cell<bool> = const { Cell::new(false) };
}

/// Registers the app-level Android back handler invoked when [`set_back_enabled(true)`] is active.
pub fn set_back_handler(cb: impl FnMut() + 'static) {
    BACK_HANDLER.with(|slot| *slot.borrow_mut() = Some(Box::new(cb)));
}

pub(crate) fn invoke_back_handler() -> bool {
    if !BACK_ENABLED.with(|b| b.get()) {
        return false;
    }
    BACK_HANDLER.with(|slot| {
        if let Some(cb) = slot.borrow_mut().as_mut() {
            cb();
            true
        } else {
            false
        }
    })
}

pub(crate) fn is_back_enabled() -> bool {
    BACK_ENABLED.with(|b| b.get())
}

/// While enabled, Android back is routed to GPUI's back handler instead of the system default.
pub fn set_back_enabled(enabled: bool) {
    BACK_ENABLED.with(|b| b.set(enabled));
    activity_call("setBackEnabled", "(Z)V", &[JValue::Bool(enabled as jboolean)]);
}

// ---- SAF pickers (used by platform.rs) -------------------------------------------------------

fn path_request(call: impl FnOnce(&mut JNIEnv, &JObject, i64) -> jni::errors::Result<()>) -> oneshot::Receiver<PathResult> {
    let (tx, rx) = oneshot::channel();
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    PATHS.lock().insert(id, tx);
    if let Err(e) = with_env(|env, act, _| call(env, act, id)) {
        if let Some(tx) = PATHS.lock().remove(&id) {
            tx.send(Err(anyhow::anyhow!(e))).ok();
        }
    }
    rx
}

pub(crate) fn open_paths(multiple: bool, directories: bool) -> oneshot::Receiver<PathResult> {
    path_request(|env, act, id| {
        env.call_method(
            act,
            "openSafPaths",
            "(ZZJ)V",
            &[JValue::Bool(multiple as jboolean), JValue::Bool(directories as jboolean), JValue::Long(id)],
        )
        .map(|_| ())
    })
}

pub(crate) fn create_path(suggested: &str) -> oneshot::Receiver<PathResult> {
    path_request(|env, act, id| {
        let n = env.new_string(suggested)?;
        env.call_method(act, "createSafDocument", "(Ljava/lang/String;J)V", &[JValue::Object(&n), JValue::Long(id)])
            .map(|_| ())
    })
}
