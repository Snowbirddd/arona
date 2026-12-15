//! Self-hosted zero-knowledge end-to-end encrypted sync protocol, key derivation, and merge.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use chrono::{DateTime, Utc};
use pbkdf2::pbkdf2_hmac;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use uuid::Uuid;

use crate::appearance::Appearance;
use crate::extensions::InstalledExtension;
use crate::filter_lists::FilterSubscription;
use crate::model::{
    AirTrafficRule, ArchivedTab, Boost, BrowserData, EaselBoard, Favorite, HistoryEntry,
    LiveFolderFeed, Profile, SessionSnapshot, SidebarNode, Space, Tab, TabId, ToolbarLayout,
    TopBarItem, Userscript,
};
use crate::password_vault::{PasswordEntry, PasswordVault};
use crate::site_controls::{
    AdblockExtraSettings, RedditControlPanelSettings, XControlPanelSettings,
    YouTubeControlPanelSettings,
};

const PBKDF2_ROUNDS: u32 = 100_000;

/// Syncable collections corresponding to `/v1/sync/{collection}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncCollection {
    Workspace,
    Vault,
    History,
}

impl SyncCollection {
    pub const ALL: &'static [Self] = &[Self::Workspace, Self::Vault, Self::History];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::Vault => "vault",
            Self::History => "history",
        }
    }
}

/// Persistent client configuration for the self-hosted `arona-sync` server.
#[derive(Clone, Serialize, Deserialize)]
pub struct SyncConfig {
    pub enabled: bool,
    pub server_url: String,
    pub auth_token: String,
    pub passphrase: String,
    pub salt_b64: String,
    pub device_id: String,
    #[serde(default = "default_true")]
    pub sync_workspace: bool,
    #[serde(default = "default_true")]
    pub sync_vault: bool,
    #[serde(default = "default_true")]
    pub sync_history: bool,
    #[serde(default)]
    pub revisions: HashMap<String, u64>,
    #[serde(default)]
    pub last_synced_at: Option<DateTime<Utc>>,
}

impl std::fmt::Debug for SyncConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncConfig")
            .field("enabled", &self.enabled)
            .field("server_url", &self.server_url)
            .field("auth_token", &"[REDACTED]")
            .field("passphrase", &"[REDACTED]")
            .field("salt_b64", &self.salt_b64)
            .field("device_id", &self.device_id)
            .field("sync_workspace", &self.sync_workspace)
            .field("sync_vault", &self.sync_vault)
            .field("sync_history", &self.sync_history)
            .field("revisions", &self.revisions)
            .field("last_synced_at", &self.last_synced_at)
            .finish()
    }
}

const fn default_true() -> bool {
    true
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            server_url: String::new(),
            auth_token: String::new(),
            passphrase: String::new(),
            salt_b64: BASE64_STANDARD.encode(Uuid::new_v4().as_bytes()),
            device_id: Uuid::new_v4().to_string(),
            sync_workspace: true,
            sync_vault: true,
            sync_history: true,
            revisions: HashMap::new(),
            last_synced_at: None,
        }
    }
}

impl SyncConfig {
    pub fn vault_path_for_state(state_path: &Path) -> PathBuf {
        state_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("sync.vault.json")
    }

    pub fn is_configured(&self) -> bool {
        !self.server_url.trim().is_empty() && !self.passphrase.trim().is_empty()
    }

    pub fn normalized_server_url(&self) -> String {
        normalize_sync_server_url(&self.server_url)
    }

    /// Loads encrypted sync credentials (DPAPI on Windows).
    /// Returns `Ok(Self::default())` when `path` does not exist; returns `Err` (and backs up
    /// the corrupt file to `<path>.corrupt`) if an existing file cannot be parsed or decrypted.
    pub fn load_checked(path: &Path) -> Result<Self, String> {
        let mut cfg: Self = crate::store::load_dpapi_json(path, "sync config", true)?;
        if cfg.device_id.is_empty() {
            cfg.device_id = Uuid::new_v4().to_string();
        }
        if cfg.salt_b64.is_empty() {
            cfg.salt_b64 = BASE64_STANDARD.encode(Uuid::new_v4().as_bytes());
        }
        Ok(cfg)
    }

    /// Loads encrypted sync credentials (DPAPI on Windows), backing up corrupt files to
    /// `<path>.corrupt` before falling back to defaults.
    pub fn load_or_default(path: &Path) -> Self {
        match Self::load_checked(path) {
            Ok(cfg) => cfg,
            Err(err) => {
                eprintln!("[arona_core::sync] Failed to load {}: {err}", path.display());
                Self::default()
            }
        }
    }

    /// Persists sync credentials atomically via `.tmp` rename (DPAPI on Windows).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        crate::store::save_dpapi_json(path, self, "sync config", true, false)
    }

    pub fn generate_recovery_key(&mut self) -> String {
        let a = Uuid::new_v4().simple().to_string();
        let b = Uuid::new_v4().simple().to_string();
        let key = format!(
            "{}-{}-{}-{}",
            &a[0..6],
            &a[6..12],
            &b[0..6],
            &b[6..12]
        );
        self.passphrase = key.clone();
        key
    }
}

/// Pairing payload accepted by the Add Sync Server endpoint and `arona://sync?...` links.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncServerPairing {
    pub server_url: String,
    #[serde(default)]
    pub auth_token: String,
    #[serde(default)]
    pub passphrase: Option<String>,
    #[serde(default)]
    pub salt_b64: Option<String>,
}

/// Normalizes a user-supplied sync server URL (defaults non-loopback schemeless URLs to `https://`,
/// keeping `http://` only for `localhost`, `127.0.0.1`, and `[::1]`; strips trailing slash).
pub fn normalize_sync_server_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return trimmed.to_owned();
    }
    let is_loopback = url::Url::parse(&format!("https://{trimmed}"))
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .is_some_and(|h| {
            h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1" || h == "[::1]" || h == "::1"
        });
    if is_loopback {
        format!("http://{trimmed}")
    } else {
        format!("https://{trimmed}")
    }
}

/// Builds an `arona://sync?...` deep link for adding a self-hosted sync server on Desktop or Android.
pub fn build_sync_pairing_uri(pairing: &SyncServerPairing) -> String {
    let mut url = url::Url::parse("arona://sync").expect("static scheme");
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("server", &normalize_sync_server_url(&pairing.server_url));
        if !pairing.auth_token.trim().is_empty() {
            q.append_pair("token", pairing.auth_token.trim());
        }
        if let Some(pass) = pairing.passphrase.as_deref().filter(|p| !p.trim().is_empty()) {
            q.append_pair("passphrase", pass.trim());
        }
        if let Some(salt) = pairing.salt_b64.as_deref().filter(|s| !s.trim().is_empty()) {
            q.append_pair("salt", salt.trim());
        }
    }
    url.into()
}

fn validate_auth_token(token: &str) -> Result<(), String> {
    if token.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("auth_token contains invalid control characters".to_owned());
    }
    Ok(())
}

/// Parses an `arona://sync?...` URI or JSON [`SyncServerPairing`] payload.
pub fn parse_sync_pairing_input(raw: &str) -> Result<SyncServerPairing, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        let mut parsed: SyncServerPairing =
            serde_json::from_str(trimmed).map_err(|e| format!("invalid pairing JSON: {e}"))?;
        parsed.server_url = normalize_sync_server_url(&parsed.server_url);
        if parsed.server_url.is_empty() {
            return Err("server_url is required".to_owned());
        }
        validate_auth_token(&parsed.auth_token)?;
        return Ok(parsed);
    }
    if let Ok(parsed_url) = url::Url::parse(trimmed)
        && parsed_url.scheme().eq_ignore_ascii_case("arona")
        && parsed_url.host_str() == Some("sync")
    {
        let mut server_url = String::new();
        let mut auth_token = String::new();
        let mut passphrase = None;
        let mut salt_b64 = None;
        for (k, v) in parsed_url.query_pairs() {
            match k.as_ref() {
                "server" | "server_url" | "url" => server_url = normalize_sync_server_url(&v),
                "token" | "auth_token" => auth_token = v.trim().to_owned(),
                "passphrase" | "key" if !v.trim().is_empty() => {
                    passphrase = Some(v.trim().to_owned());
                }
                "salt" | "salt_b64" if !v.trim().is_empty() => {
                    salt_b64 = Some(v.trim().to_owned());
                }
                _ => {}
            }
        }
        if server_url.is_empty() {
            return Err("missing server parameter in arona://sync link".to_owned());
        }
        validate_auth_token(&auth_token)?;
        return Ok(SyncServerPairing {
            server_url,
            auth_token,
            passphrase,
            salt_b64,
        });
    }
    let normalized = normalize_sync_server_url(trimmed);
    if normalized.is_empty() {
        return Err("server_url cannot be empty".to_owned());
    }
    Ok(SyncServerPairing {
        server_url: normalized,
        auth_token: String::new(),
        passphrase: None,
        salt_b64: None,
    })
}

/// Derives a 256-bit master sync key using PBKDF2-HMAC-SHA256.
pub fn derive_master_key(passphrase: &str, salt_b64: &str) -> [u8; 32] {
    let salt = BASE64_STANDARD
        .decode(salt_b64.trim())
        .unwrap_or_else(|_| salt_b64.as_bytes().to_vec());
    let mut key = [0u8; 32];
    pbkdf2_hmac::<Sha256>(passphrase.as_bytes(), &salt, PBKDF2_ROUNDS, &mut key);
    key
}

/// Encrypted envelope exchanged with `PUT /v1/sync/{collection}` and `GET /v1/sync/{collection}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedSyncBlob {
    pub collection: String,
    pub revision: u64,
    pub base_revision: u64,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
    pub device_id: String,
    #[serde(default)]
    pub updated_at: Option<DateTime<Utc>>,
}

/// Encrypts plaintext bytes using AES-256-GCM with AAD `{collection}:{base_revision + 1}`.
pub fn encrypt_collection_bytes(
    key: &[u8; 32],
    collection: SyncCollection,
    base_revision: u64,
    device_id: &str,
    plaintext: &[u8],
) -> Result<EncryptedSyncBlob, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| format!("cipher init: {e}"))?;
    let mut nonce_bytes = [0u8; 12];
    getrandom::fill(&mut nonce_bytes).map_err(|e| format!("OS RNG unavailable: {e}"))?;
    let target_rev = base_revision.saturating_add(1);
    let aad = format!("{}:{target_rev}", collection.as_str());
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|e| format!("encrypt failed: {e}"))?;
    Ok(EncryptedSyncBlob {
        collection: collection.as_str().to_owned(),
        revision: target_rev,
        base_revision,
        nonce_b64: BASE64_STANDARD.encode(nonce_bytes),
        ciphertext_b64: BASE64_STANDARD.encode(ciphertext),
        device_id: device_id.to_owned(),
        updated_at: Some(Utc::now()),
    })
}

/// Decrypts an [`EncryptedSyncBlob`] verifying AES-GCM authentication tag against AAD `{collection}:{revision}`.
pub fn decrypt_collection_bytes(
    key: &[u8; 32],
    collection: SyncCollection,
    blob: &EncryptedSyncBlob,
) -> Result<Vec<u8>, String> {
    let nonce_raw = BASE64_STANDARD
        .decode(blob.nonce_b64.trim())
        .map_err(|e| format!("invalid nonce base64: {e}"))?;
    if nonce_raw.len() != 12 {
        return Err("invalid nonce length".to_owned());
    }
    let ciphertext = BASE64_STANDARD
        .decode(blob.ciphertext_b64.trim())
        .map_err(|e| format!("invalid ciphertext base64: {e}"))?;
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| format!("cipher init: {e}"))?;
    let aad = format!("{}:{}", collection.as_str(), blob.revision);
    cipher
        .decrypt(
            Nonce::from_slice(&nonce_raw),
            Payload {
                msg: &ciphertext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| "decryption failed (wrong passphrase or tampered blob)".to_owned())
}

/// Cross-device workspace collection (excludes ephemeral device-local UI caches).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceSyncPayload {
    pub updated_at: DateTime<Utc>,
    pub profiles: Vec<Profile>,
    pub spaces: Vec<Space>,
    pub favorites: Vec<Favorite>,
    pub tabs: HashMap<TabId, Tab>,
    #[serde(default)]
    pub boosts: Vec<Boost>,
    #[serde(default)]
    pub userscripts: Vec<Userscript>,
    #[serde(default)]
    pub adblock_rules: Vec<String>,
    #[serde(default)]
    pub adblock_allowlist: Vec<String>,
    #[serde(default)]
    pub easels: Vec<EaselBoard>,
    #[serde(default)]
    pub air_traffic_rules: Vec<AirTrafficRule>,
    #[serde(default)]
    pub live_folders: Vec<LiveFolderFeed>,
    #[serde(default)]
    pub extensions: Vec<InstalledExtension>,
    #[serde(default)]
    pub hide_top_bar: bool,
    #[serde(default)]
    pub toolbar_layout: Option<ToolbarLayout>,
    #[serde(default)]
    pub collapsed_sidebar_hover_expand: Option<bool>,
    #[serde(default)]
    pub hide_frame: bool,
    #[serde(default)]
    pub hide_folder_counts: bool,
    #[serde(default)]
    pub favorites_per_row: Option<u8>,
    #[serde(default)]
    pub favorite_icon_size: Option<u8>,
    #[serde(default)]
    pub hidden_top_bar_items: Vec<TopBarItem>,
    #[serde(default)]
    pub shortcut_overrides: HashMap<String, String>,
    #[serde(default)]
    pub filter_subscriptions: Vec<FilterSubscription>,
    #[serde(default)]
    pub hibernation_excluded_hosts: Vec<String>,
    #[serde(default)]
    pub media_controls_excluded_hosts: Vec<String>,
    #[serde(default)]
    pub site_zoom: HashMap<String, f64>,
    #[serde(default)]
    pub tab_sleep_timeout_mins: Option<u32>,
    #[serde(default)]
    pub cpu_core_limit: Option<u32>,
    #[serde(default)]
    pub cpu_usage_cap_pct: Option<u8>,
    #[serde(default)]
    pub game_mode: Option<bool>,
    #[serde(default)]
    pub slim_cef_mode: Option<bool>,
    #[serde(default)]
    pub auto_peek_enabled: Option<bool>,
    #[serde(default)]
    pub appearance: Option<Appearance>,
    #[serde(default)]
    pub adblock_extra: Option<AdblockExtraSettings>,
    #[serde(default)]
    pub x_control_panel: Option<XControlPanelSettings>,
    #[serde(default)]
    pub youtube_control_panel: Option<YouTubeControlPanelSettings>,
    #[serde(default)]
    pub reddit_control_panel: Option<RedditControlPanelSettings>,
    #[serde(default)]
    pub session_snapshots: Vec<SessionSnapshot>,
}

impl WorkspaceSyncPayload {
    pub fn from_browser_data(data: &BrowserData) -> Self {
        Self {
            updated_at: Utc::now(),
            profiles: data.profiles.clone(),
            spaces: data.spaces.clone(),
            favorites: data.favorites.clone(),
            tabs: data.tabs.clone(),
            boosts: data.boosts.clone(),
            userscripts: data.userscripts.clone(),
            adblock_rules: data.adblock_rules.clone(),
            adblock_allowlist: data.adblock_allowlist.clone(),
            easels: data.easels.clone(),
            air_traffic_rules: data.air_traffic_rules.clone(),
            live_folders: data.live_folders.clone(),
            extensions: data.extensions.clone(),
            hide_top_bar: data.hide_top_bar,
            toolbar_layout: Some(data.effective_toolbar_layout()),
            collapsed_sidebar_hover_expand: Some(data.collapsed_sidebar_hover_expand),
            hide_frame: data.hide_frame,
            hide_folder_counts: data.hide_folder_counts,
            favorites_per_row: data.favorites_per_row,
            favorite_icon_size: data.favorite_icon_size,
            hidden_top_bar_items: data.hidden_top_bar_items.clone(),
            shortcut_overrides: data.shortcut_overrides.clone(),
            filter_subscriptions: data.filter_subscriptions.clone(),
            hibernation_excluded_hosts: data.hibernation_excluded_hosts.clone(),
            media_controls_excluded_hosts: data.media_controls_excluded_hosts.clone(),
            site_zoom: data.site_zoom.clone(),
            tab_sleep_timeout_mins: Some(data.tab_sleep_timeout_mins),
            cpu_core_limit: Some(data.cpu_core_limit),
            cpu_usage_cap_pct: Some(data.cpu_usage_cap_pct),
            game_mode: Some(data.game_mode),
            slim_cef_mode: Some(data.slim_cef_mode),
            auto_peek_enabled: Some(data.auto_peek_enabled),
            appearance: Some(data.appearance.clone()),
            adblock_extra: Some(data.adblock_extra.clone()),
            x_control_panel: Some(data.x_control_panel.clone()),
            youtube_control_panel: Some(data.youtube_control_panel.clone()),
            reddit_control_panel: Some(data.reddit_control_panel.clone()),
            session_snapshots: data.session_snapshots.clone(),
        }
    }

    pub fn apply_into(&self, data: &mut BrowserData) {
        data.profiles = self.profiles.clone();
        data.spaces = self.spaces.clone();
        if !data.spaces.iter().any(|s| s.id == data.active_space_id)
            && let Some(first) = data.spaces.first()
        {
            data.active_space_id = first.id;
        }
        data.favorites = self.favorites.clone();
        data.tabs = self.tabs.clone();
        for tab in data.tabs.values_mut() {
            tab.sync_nav_flags();
        }
        data.boosts = self.boosts.clone();
        data.userscripts = self.userscripts.clone();
        data.adblock_rules = self.adblock_rules.clone();
        data.adblock_allowlist = self.adblock_allowlist.clone();
        data.easels = self.easels.clone();
        data.air_traffic_rules = self.air_traffic_rules.clone();
        data.live_folders = self.live_folders.clone();
        data.hide_top_bar = self.hide_top_bar;
        if let Some(layout) = self.toolbar_layout {
            data.toolbar_layout = Some(layout);
            data.hide_top_bar = matches!(layout, ToolbarLayout::SingleToolbar);
        }
        if let Some(expand) = self.collapsed_sidebar_hover_expand {
            data.collapsed_sidebar_hover_expand = expand;
        }
        data.hide_frame = self.hide_frame;
        data.hide_folder_counts = self.hide_folder_counts;
        data.favorites_per_row = self.favorites_per_row;
        data.favorite_icon_size = self.favorite_icon_size;
        data.hidden_top_bar_items = self.hidden_top_bar_items.clone();
        if !self.shortcut_overrides.is_empty() {
            data.shortcut_overrides = self.shortcut_overrides.clone();
        }
        if !self.filter_subscriptions.is_empty() {
            data.filter_subscriptions = self.filter_subscriptions.clone();
        }
        if !self.hibernation_excluded_hosts.is_empty() {
            data.hibernation_excluded_hosts = self.hibernation_excluded_hosts.clone();
        }
        if !self.media_controls_excluded_hosts.is_empty() {
            data.media_controls_excluded_hosts = self.media_controls_excluded_hosts.clone();
        }
        if !self.site_zoom.is_empty() {
            data.site_zoom = self.site_zoom.clone();
        }
        if let Some(mins) = self.tab_sleep_timeout_mins {
            data.tab_sleep_timeout_mins = mins;
        }
        if let Some(cores) = self.cpu_core_limit {
            data.cpu_core_limit = cores;
        }
        if let Some(cap) = self.cpu_usage_cap_pct {
            data.cpu_usage_cap_pct = cap;
        }
        if let Some(gm) = self.game_mode {
            data.game_mode = gm;
        }
        if let Some(v) = self.slim_cef_mode {
            data.slim_cef_mode = v;
        }
        if let Some(v) = self.auto_peek_enabled {
            data.auto_peek_enabled = v;
        }
        if let Some(app) = &self.appearance {
            data.appearance = app.clone();
            data.appearance.sanitize();
        }
        if let Some(extra) = &self.adblock_extra {
            data.adblock_extra = extra.clone();
        }
        if let Some(x) = &self.x_control_panel {
            data.x_control_panel = x.clone();
        }
        if let Some(yt) = &self.youtube_control_panel {
            data.youtube_control_panel = yt.clone();
        }
        if let Some(r) = &self.reddit_control_panel {
            data.reddit_control_panel = r.clone();
        }
        if !self.session_snapshots.is_empty() {
            data.session_snapshots = self.session_snapshots.clone();
        }
    }
}

/// Deterministic merge for `workspace` collection (merges tabs by `last_active_at`, unions Spaces/Favorites/Boosts/Rules/Easels).
pub fn merge_workspace_payloads(
    local: &WorkspaceSyncPayload,
    remote: &WorkspaceSyncPayload,
) -> WorkspaceSyncPayload {
    let mut base = if remote.updated_at >= local.updated_at {
        remote.clone()
    } else {
        local.clone()
    };
    let other = if remote.updated_at >= local.updated_at {
        local
    } else {
        remote
    };

    let mut profile_ids: HashSet<_> = base.profiles.iter().map(|p| p.id).collect();
    for p in &other.profiles {
        if profile_ids.insert(p.id) {
            base.profiles.push(p.clone());
        }
    }

    let mut space_idx: HashMap<_, usize> = base
        .spaces
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id, i))
        .collect();
    for s in &other.spaces {
        if let Some(&idx) = space_idx.get(&s.id) {
            merge_pinned_nodes(&mut base.spaces[idx].pinned, &s.pinned);
            for tid in &s.today {
                if !base.spaces[idx].today.contains(tid) {
                    base.spaces[idx].today.push(*tid);
                }
            }
        } else {
            space_idx.insert(s.id, base.spaces.len());
            base.spaces.push(s.clone());
        }
    }

    for (tid, ot) in &other.tabs {
        match base.tabs.get_mut(tid) {
            Some(lt) if ot.last_active_at > lt.last_active_at => {
                *lt = ot.clone();
            }
            None => {
                base.tabs.insert(*tid, ot.clone());
            }
            _ => {}
        }
    }

    let mut fav_keys: HashSet<_> = base
        .favorites
        .iter()
        .map(|f| (f.profile_id, f.tab_id))
        .collect();
    for f in &other.favorites {
        if fav_keys.insert((f.profile_id, f.tab_id)) {
            base.favorites.push(f.clone());
        }
    }

    let mut boost_ids: HashSet<_> = base.boosts.iter().map(|b| b.id).collect();
    for b in &other.boosts {
        if boost_ids.insert(b.id) {
            base.boosts.push(b.clone());
        }
    }

    let mut script_ids: HashSet<_> = base.userscripts.iter().map(|u| u.id).collect();
    for u in &other.userscripts {
        if script_ids.insert(u.id) {
            base.userscripts.push(u.clone());
        }
    }

    let mut rule_set: HashSet<String> = base.adblock_rules.iter().cloned().collect();
    for r in &other.adblock_rules {
        if rule_set.insert(r.clone()) {
            base.adblock_rules.push(r.clone());
        }
    }
    let mut allow_set: HashSet<String> = base.adblock_allowlist.iter().cloned().collect();
    for a in &other.adblock_allowlist {
        if allow_set.insert(a.clone()) {
            base.adblock_allowlist.push(a.clone());
        }
    }

    let mut easel_ids: HashSet<_> = base.easels.iter().map(|e| e.id).collect();
    for e in &other.easels {
        if easel_ids.insert(e.id) {
            base.easels.push(e.clone());
        }
    }

    for (k, v) in &other.shortcut_overrides {
        base.shortcut_overrides.entry(k.clone()).or_insert_with(|| v.clone());
    }
    for (host, zoom) in &other.site_zoom {
        base.site_zoom.entry(host.clone()).or_insert(*zoom);
    }
    let mut hib_set: HashSet<String> = base.hibernation_excluded_hosts.iter().cloned().collect();
    for h in &other.hibernation_excluded_hosts {
        if hib_set.insert(h.clone()) {
            base.hibernation_excluded_hosts.push(h.clone());
        }
    }
    let mut med_set: HashSet<String> = base.media_controls_excluded_hosts.iter().cloned().collect();
    for h in &other.media_controls_excluded_hosts {
        if med_set.insert(h.clone()) {
            base.media_controls_excluded_hosts.push(h.clone());
        }
    }
    let mut sub_urls: HashSet<String> = base.filter_subscriptions.iter().map(|s| s.url.clone()).collect();
    for sub in &other.filter_subscriptions {
        if sub_urls.insert(sub.url.clone()) {
            base.filter_subscriptions.push(sub.clone());
        }
    }
    base.toolbar_layout = base.toolbar_layout.or(other.toolbar_layout);
    base.favorite_icon_size = base.favorite_icon_size.or(other.favorite_icon_size);
    base.tab_sleep_timeout_mins = base.tab_sleep_timeout_mins.or(other.tab_sleep_timeout_mins);
    base.cpu_core_limit = base.cpu_core_limit.or(other.cpu_core_limit);
    base.cpu_usage_cap_pct = base.cpu_usage_cap_pct.or(other.cpu_usage_cap_pct);
    base.game_mode = base.game_mode.or(other.game_mode);
    base.slim_cef_mode = base.slim_cef_mode.or(other.slim_cef_mode);
    base.auto_peek_enabled = base.auto_peek_enabled.or(other.auto_peek_enabled);
    base.appearance = base.appearance.or_else(|| other.appearance.clone());
    base.adblock_extra = base.adblock_extra.or_else(|| other.adblock_extra.clone());
    base.x_control_panel = base.x_control_panel.or_else(|| other.x_control_panel.clone());
    base.youtube_control_panel = base
        .youtube_control_panel
        .or_else(|| other.youtube_control_panel.clone());
    base.reddit_control_panel = base
        .reddit_control_panel
        .or_else(|| other.reddit_control_panel.clone());

    base.updated_at = Utc::now();
    base
}

fn merge_pinned_nodes(base: &mut Vec<SidebarNode>, other: &[SidebarNode]) {
    for node in other {
        match node {
            SidebarNode::Tab { tab_id } => {
                let exists = base
                    .iter()
                    .any(|n| matches!(n, SidebarNode::Tab { tab_id: id } if id == tab_id));
                if !exists {
                    base.push(SidebarNode::Tab { tab_id: *tab_id });
                }
            }
            SidebarNode::Folder {
                id,
                name,
                icon,
                collapsed,
                children,
            } => {
                if let Some(SidebarNode::Folder {
                    children: base_children,
                    ..
                }) = base
                    .iter_mut()
                    .find(|n| matches!(n, SidebarNode::Folder { id: bid, .. } if bid == id))
                {
                    merge_pinned_nodes(base_children, children);
                } else {
                    base.push(SidebarNode::Folder {
                        id: *id,
                        name: name.clone(),
                        icon: icon.clone(),
                        collapsed: *collapsed,
                        children: children.clone(),
                    });
                }
            }
        }
    }
}

/// Synced vault payload (`entries` merged per-UUID by `updated_at`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VaultSyncPayload {
    pub entries: Vec<PasswordEntry>,
}

pub fn merge_vault_payloads(
    local: &VaultSyncPayload,
    remote: &VaultSyncPayload,
) -> VaultSyncPayload {
    let mut by_id: HashMap<Uuid, PasswordEntry> = HashMap::new();
    for e in local.entries.iter().chain(remote.entries.iter()) {
        by_id
            .entry(e.id)
            .and_modify(|cur| {
                if e.updated_at > cur.updated_at {
                    *cur = e.clone();
                }
            })
            .or_insert_with(|| e.clone());
    }
    let mut entries: Vec<PasswordEntry> = by_id.into_values().collect();
    entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    VaultSyncPayload { entries }
}

impl From<&PasswordVault> for VaultSyncPayload {
    fn from(v: &PasswordVault) -> Self {
        Self {
            entries: v.entries.clone(),
        }
    }
}

impl VaultSyncPayload {
    pub fn apply_into(&self, vault: &mut PasswordVault) {
        vault.entries = self.entries.clone();
    }
}

/// Synced history & archive payload.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HistorySyncPayload {
    pub history: Vec<HistoryEntry>,
    #[serde(default)]
    pub archived: Vec<ArchivedTab>,
}

pub fn merge_history_payloads(
    local: &HistorySyncPayload,
    remote: &HistorySyncPayload,
) -> HistorySyncPayload {
    let mut seen_hist: HashSet<(String, i64)> = HashSet::new();
    let mut history = Vec::new();
    for h in local.history.iter().chain(remote.history.iter()) {
        if seen_hist.insert((h.url.clone(), h.visited_at.timestamp())) {
            history.push(h.clone());
        }
    }
    history.sort_by(|a, b| a.visited_at.cmp(&b.visited_at));
    if history.len() > 5000 {
        history.drain(..history.len() - 5000);
    }

    let mut seen_arch: HashSet<(Uuid, i64)> = HashSet::new();
    let mut archived = Vec::new();
    for a in local.archived.iter().chain(remote.archived.iter()) {
        if seen_arch.insert((a.id, a.archived_at.timestamp())) {
            archived.push(a.clone());
        }
    }
    archived.sort_by(|a, b| a.archived_at.cmp(&b.archived_at));
    if archived.len() > 250 {
        archived.drain(..archived.len() - 250);
    }

    HistorySyncPayload { history, archived }
}

impl HistorySyncPayload {
    pub fn from_browser_data(data: &BrowserData) -> Self {
        Self {
            history: data.history.clone(),
            archived: data.archived.clone(),
        }
    }

    pub fn apply_into(&self, data: &mut BrowserData) {
        data.history = self.history.clone();
        data.archived = self.archived.clone();
    }
}

/// HTTP response from the self-hosted sync server.
#[derive(Debug, Clone)]
pub struct SyncHttpResponse {
    pub status: u32,
    pub body: String,
}

/// Performs an HTTP/HTTPS JSON request against the self-hosted sync server (WinHttp on Windows,
/// the registered platform transport elsewhere).
pub fn sync_http_request(
    method: &str,
    raw_url: &str,
    auth_token: &str,
    body_json: Option<&str>,
) -> Result<SyncHttpResponse, String> {
    const MAX_SYNC_BYTES: usize = 32 * 1024 * 1024;
    let trimmed_token = auth_token.trim();
    validate_auth_token(trimmed_token)?;
    let mut hdr_str = String::new();
    if body_json.is_some() {
        hdr_str.push_str("Content-Type: application/json\r\n");
    }
    if !trimmed_token.is_empty() {
        hdr_str.push_str(&format!("Authorization: Bearer {trimmed_token}\r\n"));
    }
    let spec = crate::winhttp::HttpRequest {
        agent: "Arona-Sync/1.0",
        method,
        url: raw_url,
        headers: &hdr_str,
        body: body_json.map(str::as_bytes).unwrap_or(&[]),
        timeouts: [5_000, 5_000, 10_000, 15_000],
        max_redirects: 0,
        max_bytes: MAX_SYNC_BYTES,
        limit_label: "Sync response exceeds 32 MiB limit",
    };
    let (status, out) = crate::winhttp::request(&spec, |_, _| Ok(()))?;
    Ok(SyncHttpResponse {
        status,
        body: String::from_utf8_lossy(&out).into_owned(),
    })
}

/// Checks `GET /healthz` on the configured sync server.
pub fn sync_test_server(server_url: &str, auth_token: &str) -> Result<String, String> {
    let base = normalize_sync_server_url(server_url);
    if base.is_empty() {
        return Err("Enter a sync server URL first".to_owned());
    }
    let resp = sync_http_request("GET", &format!("{base}/healthz"), auth_token, None)?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("Server returned HTTP {}: {}", resp.status, resp.body));
    }
    Ok(format!("Connected (HTTP {})", resp.status))
}

/// Registers this server endpoint via `POST /v1/sync/server` on the sync server.
/// Never transmits the E2EE `passphrase` or `salt_b64` to the server.
pub fn sync_register_server(
    pairing: &SyncServerPairing,
    salt_b64: &str,
) -> Result<SyncServerPairing, String> {
    let base = normalize_sync_server_url(&pairing.server_url);
    if base.is_empty() {
        return Err("Server URL cannot be empty".to_owned());
    }
    let body = serde_json::json!({
        "server_url": base,
        "auth_token": pairing.auth_token,
    })
    .to_string();
    let resp = sync_http_request(
        "POST",
        &format!("{base}/v1/sync/server"),
        &pairing.auth_token,
        Some(&body),
    )?;
    if !(200..300).contains(&resp.status) {
        return Err(format!(
            "Endpoint POST /v1/sync/server failed (HTTP {}): {}",
            resp.status, resp.body
        ));
    }
    let mut confirmed: SyncServerPairing =
        serde_json::from_str(&resp.body).unwrap_or_else(|_| SyncServerPairing {
            server_url: base.clone(),
            auth_token: pairing.auth_token.clone(),
            passphrase: None,
            salt_b64: None,
        });
    // Never let an untrusted server response redirect or downgrade the persisted server URL.
    confirmed.server_url = base;
    if confirmed.auth_token.trim().is_empty() || validate_auth_token(confirmed.auth_token.trim()).is_err() {
        confirmed.auth_token = pairing.auth_token.clone();
    }
    confirmed.passphrase = pairing.passphrase.clone();
    confirmed.salt_b64 = pairing
        .salt_b64
        .clone()
        .or_else(|| (!salt_b64.trim().is_empty()).then(|| salt_b64.trim().to_owned()));
    Ok(confirmed)
}

/// Merged decrypted payloads returned by [`run_sync_cycle`].
#[derive(Debug, Default)]
pub struct SyncCycleOutcome {
    pub synced: Vec<String>,
    pub workspace: Option<WorkspaceSyncPayload>,
    pub vault: Option<VaultSyncPayload>,
    pub history: Option<HistorySyncPayload>,
}

fn sync_one_collection<T, M>(
    base: &str,
    auth_token: &str,
    key: &[u8; 32],
    device_id: &str,
    col: SyncCollection,
    local: &T,
    revisions: &mut HashMap<String, u64>,
    merge: M,
) -> Result<T, String>
where
    T: Clone + Serialize + for<'de> Deserialize<'de>,
    M: Fn(&T, &T) -> T,
{
    let col_name = col.as_str();
    let endpoint = format!("{base}/v1/sync/{col_name}");
    let mut merged = local.clone();
    let local_rev = revisions.get(col_name).copied().unwrap_or(0);
    let mut base_rev = local_rev;

    let get_resp = sync_http_request("GET", &endpoint, auth_token, None)?;
    if (200..300).contains(&get_resp.status) {
        let blob: EncryptedSyncBlob = serde_json::from_str(&get_resp.body)
            .map_err(|e| format!("Invalid remote {col_name} blob: {e}"))?;
        if blob.revision < local_rev {
            return Err(format!(
                "Refusing {col_name} rollback: remote revision {} < local revision {local_rev}",
                blob.revision
            ));
        }
        let plain = decrypt_collection_bytes(key, col, &blob)?;
        let remote: T = serde_json::from_slice(&plain)
            .map_err(|e| format!("Invalid remote {col_name} payload: {e}"))?;
        merged = merge(&merged, &remote);
        base_rev = blob.revision;
    } else if get_resp.status != 404 {
        return Err(format!(
            "GET {col_name} failed (HTTP {}): {}",
            get_resp.status, get_resp.body
        ));
    }

    for attempt in 0..2 {
        let plain =
            serde_json::to_vec(&merged).map_err(|e| format!("Serialize {col_name}: {e}"))?;
        let blob = encrypt_collection_bytes(key, col, base_rev, device_id, &plain)?;
        let blob_json = serde_json::to_string(&blob).map_err(|e| format!("Encode blob: {e}"))?;
        let put_resp = sync_http_request("PUT", &endpoint, auth_token, Some(&blob_json))?;
        if (200..300).contains(&put_resp.status) {
            let v: serde_json::Value = serde_json::from_str(&put_resp.body).unwrap_or_default();
            let new_rev = v
                .get("revision")
                .and_then(|r| r.as_u64())
                .unwrap_or_else(|| base_rev.saturating_add(1));
            revisions.insert(col_name.to_owned(), new_rev.max(base_rev));
            return Ok(merged);
        }
        if put_resp.status == 409 && attempt == 0 {
            let v: serde_json::Value = serde_json::from_str(&put_resp.body).unwrap_or_default();
            if let Some(latest_val) = v.get("latest")
                && let Ok(latest_blob) =
                    serde_json::from_value::<EncryptedSyncBlob>(latest_val.clone())
            {
                if latest_blob.revision < base_rev {
                    return Err(format!(
                        "Refusing 409 {col_name} rollback: remote revision {} < base revision {base_rev}",
                        latest_blob.revision
                    ));
                }
                let latest_plain = decrypt_collection_bytes(key, col, &latest_blob)?;
                let latest_t: T = serde_json::from_slice(&latest_plain)
                    .map_err(|e| format!("Invalid 409 {col_name} payload: {e}"))?;
                merged = merge(&merged, &latest_t);
                base_rev = latest_blob.revision;
                continue;
            }
        }
        return Err(format!(
            "PUT {col_name} failed (HTTP {}): {}",
            put_resp.status, put_resp.body
        ));
    }
    Err(format!("{col_name} sync conflict retry exhausted"))
}

/// Executes a full zero-knowledge pull/merge/push sync cycle across all enabled collections.
pub fn run_sync_cycle(
    cfg: &mut SyncConfig,
    data: &BrowserData,
    vault: &PasswordVault,
) -> Result<SyncCycleOutcome, String> {
    let base = cfg.normalized_server_url();
    if base.is_empty() || cfg.passphrase.trim().is_empty() {
        return Err("Configure sync server URL and E2EE passphrase first".to_owned());
    }
    let key = derive_master_key(&cfg.passphrase, &cfg.salt_b64);
    let mut outcome = SyncCycleOutcome::default();

    if cfg.sync_workspace {
        let local = WorkspaceSyncPayload::from_browser_data(data);
        let merged = sync_one_collection(
            &base,
            &cfg.auth_token,
            &key,
            &cfg.device_id,
            SyncCollection::Workspace,
            &local,
            &mut cfg.revisions,
            merge_workspace_payloads,
        )?;
        outcome.workspace = Some(merged);
        outcome.synced.push("workspace".to_owned());
    }

    if cfg.sync_vault {
        let local = VaultSyncPayload::from(vault);
        let merged = sync_one_collection(
            &base,
            &cfg.auth_token,
            &key,
            &cfg.device_id,
            SyncCollection::Vault,
            &local,
            &mut cfg.revisions,
            merge_vault_payloads,
        )?;
        outcome.vault = Some(merged);
        outcome.synced.push("vault".to_owned());
    }

    if cfg.sync_history {
        let local = HistorySyncPayload::from_browser_data(data);
        let merged = sync_one_collection(
            &base,
            &cfg.auth_token,
            &key,
            &cfg.device_id,
            SyncCollection::History,
            &local,
            &mut cfg.revisions,
            merge_history_payloads,
        )?;
        outcome.history = Some(merged);
        outcome.synced.push("history".to_owned());
    }

    cfg.enabled = true;
    cfg.last_synced_at = Some(Utc::now());
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn e2ee_sync_roundtrip_and_aad_rejection() {
        let key = derive_master_key("correct-horse-battery-staple", "dGVzdC1zYWx0");
        let payload = br#"{"hello":"world"}"#;
        let blob = encrypt_collection_bytes(&key, SyncCollection::Workspace, 4, "dev-1", payload)
            .expect("encrypt");
        assert_eq!(blob.revision, 5);
        let plain = decrypt_collection_bytes(&key, SyncCollection::Workspace, &blob).expect("decrypt");
        assert_eq!(plain, payload);

        let wrong_key = derive_master_key("wrong-passphrase", "dGVzdC1zYWx0");
        assert!(decrypt_collection_bytes(&wrong_key, SyncCollection::Workspace, &blob).is_err());
        assert!(decrypt_collection_bytes(&key, SyncCollection::Vault, &blob).is_err());
    }

    #[test]
    fn sync_pairing_uri_and_json_roundtrip() {
        let p = SyncServerPairing {
            server_url: "192.168.1.50:8484/".to_owned(),
            auth_token: "sec-tok-123".to_owned(),
            passphrase: Some("my-secret".to_owned()),
            salt_b64: None,
        };
        let uri = build_sync_pairing_uri(&p);
        assert!(uri.starts_with("arona://sync?"));
        let parsed = parse_sync_pairing_input(&uri).expect("parse uri");
        assert_eq!(parsed.server_url, "https://192.168.1.50:8484");
        assert_eq!(parsed.auth_token, "sec-tok-123");
        assert_eq!(parsed.passphrase.as_deref(), Some("my-secret"));

        assert_eq!(
            normalize_sync_server_url("localhost:8484/"),
            "http://localhost:8484"
        );
        assert_eq!(
            normalize_sync_server_url("127.0.0.1:8484"),
            "http://127.0.0.1:8484"
        );
        assert_eq!(
            normalize_sync_server_url("[::1]:8484"),
            "http://[::1]:8484"
        );
        assert_eq!(
            normalize_sync_server_url("sync.example.com"),
            "https://sync.example.com"
        );
    }

    #[test]
    fn sync_config_debug_redacts_secrets() {
        let cfg = SyncConfig {
            auth_token: "bearer-super-secret".to_owned(),
            passphrase: "correct-horse-battery-staple".to_owned(),
            ..SyncConfig::default()
        };
        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("bearer-super-secret"));
        assert!(!dbg.contains("correct-horse-battery-staple"));
        assert!(dbg.contains("[REDACTED]"));
    }

    #[test]
    fn merge_workspace_vault_and_history_preserve_latest() {
        let data = BrowserData::default_workspace();
        let w1 = WorkspaceSyncPayload::from_browser_data(&data);
        let mut w2 = w1.clone();
        w2.hide_folder_counts = true;
        w2.updated_at = w1.updated_at + chrono::Duration::seconds(5);
        let merged = merge_workspace_payloads(&w1, &w2);
        assert!(merged.hide_folder_counts);

        let e1 = PasswordEntry::new("https://example.com", "alice", "old", "test");
        let mut e2 = e1.clone();
        e2.password = "new".to_owned();
        e2.updated_at = e1.updated_at + chrono::Duration::seconds(10);
        let v = merge_vault_payloads(
            &VaultSyncPayload { entries: vec![e1] },
            &VaultSyncPayload { entries: vec![e2] },
        );
        assert_eq!(v.entries.len(), 1);
        assert_eq!(v.entries[0].password, "new");

        // Verify pinned folders & nested tabs merge cleanly within matching Spaces
        let mut w_a = WorkspaceSyncPayload::from_browser_data(&data);
        let mut w_b = w_a.clone();
        let f_id = crate::model::FolderId::new();
        let extra_tab = Tab::new(
            data.profiles[0].id,
            "https://example.org".to_owned(),
            "Example".to_owned(),
        );
        let extra_tid = extra_tab.id;
        w_a.tabs.insert(extra_tid, extra_tab);
        w_a.spaces[0].pinned.push(SidebarNode::Folder {
            id: f_id,
            name: "Synced Folder".to_owned(),
            icon: "📁".to_owned(),
            collapsed: false,
            children: vec![SidebarNode::Tab { tab_id: extra_tid }],
        });
        w_b.updated_at = w_a.updated_at + chrono::Duration::seconds(5);
        let merged_f = merge_workspace_payloads(&w_a, &w_b);
        assert!(merged_f.spaces[0].pinned.iter().any(|n| matches!(
            n,
            SidebarNode::Folder { id, children, .. } if *id == f_id && children.len() == 1
        )));
    }

    #[test]
    fn pairing_rejects_crlf_in_auth_token() {
        let link = "arona://sync?server=https://sync.example&token=abc%0d%0aX-Injected:%201";
        assert!(parse_sync_pairing_input(link).is_err());
        let json = r#"{"server_url":"https://sync.example","auth_token":"abc\r\nX-Evil: 1"}"#;
        assert!(parse_sync_pairing_input(json).is_err());
    }
}
