//! Thin JNI surface exposing `arc_core` to Arona Android (`dev.arona.browser.RustCore`).

use std::sync::Arc;

use arc_core::adblock::AdblockEngine;
use arc_core::boosts::{
    AutofillCandidate, compile_autofill_apply_script, compile_autofill_candidates_script,
    compile_init_script, compile_live_boost_update, compile_reader_mode_toggle_script,
};
use arc_core::commands::query_command_bar;
use arc_core::live_folders::parse_feed_payload;
use arc_core::model::{Boost, BrowserData, SearchEngine, Userscript};
use arc_core::sync::{
    EncryptedSyncBlob, HistorySyncPayload, SyncCollection, VaultSyncPayload, WorkspaceSyncPayload,
    decrypt_collection_bytes, derive_master_key, encrypt_collection_bytes, merge_history_payloads,
    merge_vault_payloads, merge_workspace_payloads, parse_sync_pairing_input,
};
use arc_core::url_util::{display_host, extract_host, resolve_input};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use jni::JNIEnv;
use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jint, jlong, jstring};
use parking_lot::Mutex;

static CACHED_ADBLOCK: Mutex<Option<(bool, Vec<String>, Vec<String>, Arc<AdblockEngine>)>> =
    Mutex::new(None);

fn get_str(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s)
        .map(|js| js.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn to_jstring(env: &mut JNIEnv, val: &str) -> jstring {
    env.new_string(val)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn adblock_engine_for(enabled: bool, rules_json: &str, allowlist_json: &str) -> Arc<AdblockEngine> {
    let rules: Vec<String> = serde_json::from_str(rules_json).unwrap_or_default();
    let allowlist: Vec<String> = serde_json::from_str(allowlist_json).unwrap_or_default();
    let mut guard = CACHED_ADBLOCK.lock();
    if let Some((e, r, a, eng)) = guard.as_ref()
        && *e == enabled
        && *r == rules
        && *a == allowlist
    {
        return Arc::clone(eng);
    }
    let eng = Arc::new(AdblockEngine::new(enabled, &rules, &allowlist));
    *guard = Some((enabled, rules, allowlist, Arc::clone(&eng)));
    eng
}

fn parse_collection(s: &str) -> Option<SyncCollection> {
    match s.trim().to_ascii_lowercase().as_str() {
        "workspace" => Some(SyncCollection::Workspace),
        "vault" => Some(SyncCollection::Vault),
        "history" => Some(SyncCollection::History),
        _ => None,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_defaultWorkspaceJson<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
) -> jstring {
    let json = serde_json::to_string(&BrowserData::default_workspace()).unwrap_or_default();
    to_jstring(&mut env, &json)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_resolveInput<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    input: JString<'local>,
    search_engine: JString<'local>,
) -> jstring {
    let raw = get_str(&mut env, &input);
    let eng_name = get_str(&mut env, &search_engine);
    let se = match eng_name.trim().to_ascii_lowercase().as_str() {
        "duckduckgo" | "ddg" => SearchEngine::DuckDuckGo,
        "brave" | "brave search" => SearchEngine::Brave,
        "startpage" => SearchEngine::Startpage,
        "kagi" => SearchEngine::Kagi,
        "google" => SearchEngine::Google,
        other if other.starts_with("http://") || other.starts_with("https://") => {
            SearchEngine::Custom(eng_name.trim().to_owned())
        }
        _ => SearchEngine::DuckDuckGo,
    };
    let out = resolve_input(&raw, &se);
    to_jstring(&mut env, &out)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_displayHost<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    url: JString<'local>,
) -> jstring {
    let raw = get_str(&mut env, &url);
    to_jstring(&mut env, &display_host(&raw))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_extractHost<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    url: JString<'local>,
) -> jstring {
    let raw = get_str(&mut env, &url);
    let out = extract_host(&raw).unwrap_or_default();
    to_jstring(&mut env, &out)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_compileInitScript<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    host: JString<'local>,
    boost_json: JString<'local>,
    cosmetic_css: JString<'local>,
    userscripts_json: JString<'local>,
) -> jstring {
    let host_s = get_str(&mut env, &host);
    let boost_s = get_str(&mut env, &boost_json);
    let cosmetic_s = get_str(&mut env, &cosmetic_css);
    let scripts_s = get_str(&mut env, &userscripts_json);
    let boost: Option<Boost> = serde_json::from_str(&boost_s).ok();
    let scripts: Vec<Userscript> = serde_json::from_str(&scripts_s).unwrap_or_default();
    let refs: Vec<&Userscript> = scripts.iter().collect();
    let js = compile_init_script(&host_s, boost.as_ref(), &cosmetic_s, &refs);
    to_jstring(&mut env, &js)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_compileLiveBoostUpdate<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    boost_json: JString<'local>,
    cosmetic_css: JString<'local>,
) -> jstring {
    let boost_s = get_str(&mut env, &boost_json);
    let cosmetic_s = get_str(&mut env, &cosmetic_css);
    let boost: Option<Boost> = serde_json::from_str(&boost_s).ok();
    let js = compile_live_boost_update(boost.as_ref(), &cosmetic_s);
    to_jstring(&mut env, &js)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_compileReaderModeToggleScript<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
) -> jstring {
    to_jstring(&mut env, &compile_reader_mode_toggle_script())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_compileAutofillCandidatesScript<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    candidates_json: JString<'local>,
) -> jstring {
    let raw = get_str(&mut env, &candidates_json);
    let candidates: Vec<AutofillCandidate> = serde_json::from_str(&raw).unwrap_or_default();
    to_jstring(&mut env, &compile_autofill_candidates_script(&candidates))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_compileAutofillApplyScript<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    username: JString<'local>,
    password: JString<'local>,
) -> jstring {
    let u = get_str(&mut env, &username);
    let p = get_str(&mut env, &password);
    to_jstring(&mut env, &compile_autofill_apply_script(&u, &p))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_shouldBlockUrl<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    enabled: jboolean,
    rules_json: JString<'local>,
    allowlist_json: JString<'local>,
    request_url: JString<'local>,
    page_url: JString<'local>,
) -> jboolean {
    let r = get_str(&mut env, &rules_json);
    let a = get_str(&mut env, &allowlist_json);
    let req = get_str(&mut env, &request_url);
    let page = get_str(&mut env, &page_url);
    let eng = adblock_engine_for(enabled != 0, &r, &a);
    let page_host = extract_host(&page).unwrap_or(page);
    u8::from(eng.should_block(&req, &page_host))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_shouldBlockPopup<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    enabled: jboolean,
    rules_json: JString<'local>,
    allowlist_json: JString<'local>,
    target_url: JString<'local>,
    source_url: JString<'local>,
    user_gesture: jboolean,
    is_popup_window: jboolean,
) -> jboolean {
    let r = get_str(&mut env, &rules_json);
    let a = get_str(&mut env, &allowlist_json);
    let target = get_str(&mut env, &target_url);
    let source = get_str(&mut env, &source_url);
    let eng = adblock_engine_for(enabled != 0, &r, &a);
    let page_host = extract_host(&source).unwrap_or(source);
    u8::from(eng.should_block_popup(&target, &page_host, user_gesture != 0, is_popup_window != 0))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_cosmeticCss<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    enabled: jboolean,
    rules_json: JString<'local>,
    allowlist_json: JString<'local>,
    host: JString<'local>,
) -> jstring {
    let r = get_str(&mut env, &rules_json);
    let a = get_str(&mut env, &allowlist_json);
    let h = get_str(&mut env, &host);
    let eng = adblock_engine_for(enabled != 0, &r, &a);
    to_jstring(&mut env, &eng.cosmetic_css(&h))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_queryCommandBarJson<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    data_json: JString<'local>,
    query: JString<'local>,
) -> jstring {
    let d = get_str(&mut env, &data_json);
    let q = get_str(&mut env, &query);
    let Ok(data) = serde_json::from_str::<BrowserData>(&d) else {
        return to_jstring(&mut env, "[]");
    };
    let items: Vec<serde_json::Value> = query_command_bar(&data, &q)
        .into_iter()
        .map(|it| {
            let (kind_tag, value) = match it.kind {
                arc_core::CommandKind::SwitchTab(id) => ("switch_tab", id.0.to_string()),
                arc_core::CommandKind::SwitchSpace(id) => ("switch_space", id.0.to_string()),
                arc_core::CommandKind::NavigateUrl(u) => ("navigate", u),
                arc_core::CommandKind::SearchWeb(u) => ("search", u),
                arc_core::CommandKind::OpenHistory(u) => ("history", u),
                arc_core::CommandKind::Action(act) => ("action", format!("{act:?}")),
            };
            serde_json::json!({
                "title": it.title,
                "subtitle": it.subtitle,
                "badge": it.badge,
                "shortcut": it.shortcut,
                "kind": kind_tag,
                "value": value,
            })
        })
        .collect();
    let out = serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_owned());
    to_jstring(&mut env, &out)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_parseFeedJson<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    body: JString<'local>,
    max_items: jint,
) -> jstring {
    let raw = get_str(&mut env, &body);
    let items: Vec<serde_json::Value> = parse_feed_payload(&raw, max_items.max(1) as usize)
        .into_iter()
        .map(|it| serde_json::json!({ "title": it.title, "url": it.url }))
        .collect();
    let out = serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_owned());
    to_jstring(&mut env, &out)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_deriveSyncKeyB64<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    passphrase: JString<'local>,
    salt_b64: JString<'local>,
) -> jstring {
    let p = get_str(&mut env, &passphrase);
    let s = get_str(&mut env, &salt_b64);
    let key = derive_master_key(&p, &s);
    to_jstring(&mut env, &BASE64_STANDARD.encode(key))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_encryptSyncBlob<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    key_b64: JString<'local>,
    collection: JString<'local>,
    base_rev: jlong,
    device_id: JString<'local>,
    plain_json: JString<'local>,
) -> jstring {
    let kb = get_str(&mut env, &key_b64);
    let col_s = get_str(&mut env, &collection);
    let dev = get_str(&mut env, &device_id);
    let plain = get_str(&mut env, &plain_json);
    let Ok(key_vec) = BASE64_STANDARD.decode(kb.trim()) else {
        return to_jstring(&mut env, "");
    };
    let Ok(key_arr): Result<[u8; 32], _> = key_vec.try_into() else {
        return to_jstring(&mut env, "");
    };
    let Some(col) = parse_collection(&col_s) else {
        return to_jstring(&mut env, "");
    };
    let out = encrypt_collection_bytes(&key_arr, col, base_rev.max(0) as u64, &dev, plain.as_bytes())
        .ok()
        .and_then(|blob| serde_json::to_string(&blob).ok())
        .unwrap_or_default();
    to_jstring(&mut env, &out)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_decryptSyncBlob<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    key_b64: JString<'local>,
    collection: JString<'local>,
    blob_json: JString<'local>,
) -> jstring {
    let kb = get_str(&mut env, &key_b64);
    let col_s = get_str(&mut env, &collection);
    let blob_s = get_str(&mut env, &blob_json);
    let Ok(key_vec) = BASE64_STANDARD.decode(kb.trim()) else {
        return to_jstring(&mut env, "");
    };
    let Ok(key_arr): Result<[u8; 32], _> = key_vec.try_into() else {
        return to_jstring(&mut env, "");
    };
    let Some(col) = parse_collection(&col_s) else {
        return to_jstring(&mut env, "");
    };
    let Ok(blob) = serde_json::from_str::<EncryptedSyncBlob>(&blob_s) else {
        return to_jstring(&mut env, "");
    };
    let out = decrypt_collection_bytes(&key_arr, col, &blob)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    to_jstring(&mut env, &out)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_mergeWorkspaceJson<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    local_json: JString<'local>,
    remote_json: JString<'local>,
) -> jstring {
    let l = get_str(&mut env, &local_json);
    let r = get_str(&mut env, &remote_json);
    let (Ok(lp), Ok(rp)) = (
        serde_json::from_str::<WorkspaceSyncPayload>(&l),
        serde_json::from_str::<WorkspaceSyncPayload>(&r),
    ) else {
        return to_jstring(&mut env, &r);
    };
    let merged = serde_json::to_string(&merge_workspace_payloads(&lp, &rp)).unwrap_or(r);
    to_jstring(&mut env, &merged)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_mergeVaultJson<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    local_json: JString<'local>,
    remote_json: JString<'local>,
) -> jstring {
    let l = get_str(&mut env, &local_json);
    let r = get_str(&mut env, &remote_json);
    let (Ok(lp), Ok(rp)) = (
        serde_json::from_str::<VaultSyncPayload>(&l),
        serde_json::from_str::<VaultSyncPayload>(&r),
    ) else {
        return to_jstring(&mut env, &r);
    };
    let merged = serde_json::to_string(&merge_vault_payloads(&lp, &rp)).unwrap_or(r);
    to_jstring(&mut env, &merged)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_mergeHistoryJson<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    local_json: JString<'local>,
    remote_json: JString<'local>,
) -> jstring {
    let l = get_str(&mut env, &local_json);
    let r = get_str(&mut env, &remote_json);
    let (Ok(lp), Ok(rp)) = (
        serde_json::from_str::<HistorySyncPayload>(&l),
        serde_json::from_str::<HistorySyncPayload>(&r),
    ) else {
        return to_jstring(&mut env, &r);
    };
    let merged = serde_json::to_string(&merge_history_payloads(&lp, &rp)).unwrap_or(r);
    to_jstring(&mut env, &merged)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_arona_browser_RustCore_parseSyncPairingJson<'local>(
    mut env: JNIEnv<'local>,
    _cls: JClass<'local>,
    raw: JString<'local>,
) -> jstring {
    let s = get_str(&mut env, &raw);
    let out = match parse_sync_pairing_input(&s) {
        Ok(p) => serde_json::to_string(&p).unwrap_or_default(),
        Err(e) => serde_json::json!({ "error": e }).to_string(),
    };
    to_jstring(&mut env, &out)
}
