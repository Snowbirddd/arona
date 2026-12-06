//! Self-hosted zero-knowledge end-to-end encrypted sync protocol, key derivation, and merge.

use std::collections::{HashMap, HashSet};
use std::fs;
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

use crate::extensions::InstalledExtension;
use crate::model::{
    AirTrafficRule, ArchivedTab, Boost, BrowserData, EaselBoard, Favorite, HistoryEntry,
    LiveFolderFeed, Profile, SidebarNode, Space, Tab, TabId, TopBarItem, Userscript,
};
use crate::password_vault::{PasswordEntry, PasswordVault, dpapi_protect, dpapi_unprotect};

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

#[derive(Debug, Serialize, Deserialize)]
struct SyncVaultEnvelope {
    version: u32,
    encoding: String,
    ciphertext: String,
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
        let raw = match fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("read sync config failed: {e}")),
        };
        let env = match serde_json::from_str::<SyncVaultEnvelope>(&raw) {
            Ok(env) => env,
            Err(e) => {
                crate::store::backup_corrupt_file(path);
                return Err(format!("parse sync envelope failed: {e}"));
            }
        };
        let cipher = match BASE64_STANDARD.decode(env.ciphertext.trim()) {
            Ok(cipher) => cipher,
            Err(e) => {
                crate::store::backup_corrupt_file(path);
                return Err(format!("decode sync ciphertext failed: {e}"));
            }
        };
        let plain = if env.encoding == "dpapi-base64" {
            match dpapi_unprotect(&cipher) {
                Ok(p) => p,
                Err(e) => {
                    crate::store::backup_corrupt_file(path);
                    return Err(format!("decrypt sync config failed: {e}"));
                }
            }
        } else if env.encoding == "plain-json" {
            cipher
        } else {
            crate::store::backup_corrupt_file(path);
            return Err(format!("unsupported sync encoding: {}", env.encoding));
        };
        let mut cfg: Self = match serde_json::from_slice(&plain) {
            Ok(cfg) => cfg,
            Err(e) => {
                crate::store::backup_corrupt_file(path);
                return Err(format!("parse sync config payload failed: {e}"));
            }
        };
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
        let plain = serde_json::to_vec(self).map_err(|e| format!("serialize sync failed: {e}"))?;
        let (encoding, blob) = if cfg!(windows) {
            ("dpapi-base64", dpapi_protect(&plain)?)
        } else {
            ("plain-json", plain)
        };
        let env = SyncVaultEnvelope {
            version: 1,
            encoding: encoding.to_owned(),
            ciphertext: BASE64_STANDARD.encode(&blob),
        };
        let json = serde_json::to_string(&env).map_err(|e| format!("encode sync envelope: {e}"))?;
        crate::store::atomic_write_bytes(path, json.as_bytes())
            .map_err(|e| format!("save sync file failed: {e}"))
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
    pub hide_folder_counts: bool,
    #[serde(default)]
    pub favorites_per_row: Option<u8>,
    #[serde(default)]
    pub hidden_top_bar_items: Vec<TopBarItem>,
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
            hide_folder_counts: data.hide_folder_counts,
            favorites_per_row: data.favorites_per_row,
            hidden_top_bar_items: data.hidden_top_bar_items.clone(),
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
        data.hide_folder_counts = self.hide_folder_counts;
        data.favorites_per_row = self.favorites_per_row;
        data.hidden_top_bar_items = self.hidden_top_bar_items.clone();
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

#[cfg(windows)]
fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
struct WinHttpHandle(*mut core::ffi::c_void);

#[cfg(windows)]
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = windows::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// Performs an HTTP/HTTPS JSON request against the self-hosted sync server via Windows WinHttp.
#[cfg(windows)]
pub fn sync_http_request(
    method: &str,
    raw_url: &str,
    auth_token: &str,
    body_json: Option<&str>,
) -> Result<SyncHttpResponse, String> {
    use url::Url;
    use windows::Win32::Networking::WinHttp::{
        INTERNET_DEFAULT_HTTP_PORT, INTERNET_DEFAULT_HTTPS_PORT,
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
        WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetTimeouts,
    };
    use windows_core::PCWSTR;

    const MAX_SYNC_BYTES: usize = 32 * 1024 * 1024;

    let parsed = Url::parse(raw_url).map_err(|e| format!("Invalid sync URL: {e}"))?;
    let is_https = match parsed.scheme() {
        "https" => true,
        "http" => false,
        other => return Err(format!("Unsupported URL scheme: {other}")),
    };
    let host = parsed
        .host_str()
        .ok_or_else(|| "Sync URL missing host".to_owned())?;
    let port = parsed.port().unwrap_or(if is_https {
        INTERNET_DEFAULT_HTTPS_PORT
    } else {
        INTERNET_DEFAULT_HTTP_PORT
    });
    let path_and_query = match parsed.query() {
        Some(q) => format!("{}?{q}", parsed.path()),
        None => parsed.path().to_owned(),
    };

    let agent_w = wide_null("Arona-Sync/1.0");
    let mut raw_session = unsafe {
        WinHttpOpen(
            PCWSTR(agent_w.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if raw_session.is_null() {
        raw_session = unsafe {
            WinHttpOpen(
                PCWSTR(agent_w.as_ptr()),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        };
    }
    if raw_session.is_null() {
        return Err("WinHttpOpen failed".to_owned());
    }
    let session = WinHttpHandle(raw_session);
    unsafe {
        let _ = WinHttpSetTimeouts(session.0, 5_000, 5_000, 10_000, 15_000);
    }

    let host_w = wide_null(host);
    let raw_connect = unsafe { WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), port, 0) };
    if raw_connect.is_null() {
        return Err(format!("Failed to connect to {host}:{port}"));
    }
    let connect = WinHttpHandle(raw_connect);

    let verb_w = wide_null(method);
    let path_w = wide_null(&path_and_query);
    let flags = if is_https {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };
    let raw_req = unsafe {
        WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        )
    };
    if raw_req.is_null() {
        return Err("WinHttpOpenRequest failed".to_owned());
    }
    let req = WinHttpHandle(raw_req);

    let mut hdr_str = String::new();
    if body_json.is_some() {
        hdr_str.push_str("Content-Type: application/json\r\n");
    }
    if !auth_token.trim().is_empty() {
        hdr_str.push_str(&format!("Authorization: Bearer {}\r\n", auth_token.trim()));
    }
    let hdr_u16: Vec<u16> = if hdr_str.is_empty() {
        Vec::new()
    } else {
        hdr_str.encode_utf16().collect()
    };
    let body_bytes = body_json.map(str::as_bytes).unwrap_or(&[]);
    let body_len = u32::try_from(body_bytes.len()).map_err(|_| "Payload too large".to_owned())?;
    let body_ptr = (!body_bytes.is_empty()).then_some(body_bytes.as_ptr().cast());

    unsafe {
        WinHttpSendRequest(
            req.0,
            (!hdr_u16.is_empty()).then_some(hdr_u16.as_slice()),
            body_ptr,
            body_len,
            body_len,
            0,
        )
    }
    .map_err(|e| format!("Sync request failed: {e}"))?;

    unsafe { WinHttpReceiveResponse(req.0, std::ptr::null_mut()) }
        .map_err(|e| format!("Sync response failed: {e}"))?;

    let mut status = 0_u32;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    let mut hdr_index = 0_u32;
    unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut status_len,
            &mut hdr_index,
        )
    }
    .map_err(|e| format!("Read status code failed: {e}"))?;

    let mut out = Vec::new();
    loop {
        let mut avail = 0_u32;
        unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) }
            .map_err(|e| format!("WinHttpQueryDataAvailable failed: {e}"))?;
        if avail == 0 {
            break;
        }
        let remaining = MAX_SYNC_BYTES.saturating_sub(out.len());
        if remaining == 0 {
            return Err("Sync response exceeds 32 MiB limit".to_owned());
        }
        let chunk_len = (avail as usize).min(64 * 1024).min(remaining + 1);
        let mut buf = vec![0_u8; chunk_len];
        let mut read = 0_u32;
        unsafe { WinHttpReadData(req.0, buf.as_mut_ptr().cast(), chunk_len as u32, &mut read) }
            .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
        if read == 0 {
            break;
        }
        out.extend_from_slice(&buf[..read as usize]);
    }

    Ok(SyncHttpResponse {
        status,
        body: String::from_utf8_lossy(&out).into_owned(),
    })
}

#[cfg(not(windows))]
pub fn sync_http_request(
    _method: &str,
    _raw_url: &str,
    _auth_token: &str,
    _body_json: Option<&str>,
) -> Result<SyncHttpResponse, String> {
    Err("Desktop HTTP sync client uses platform networking (WinHttp on Windows, HttpURLConnection on Android)".to_owned())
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
    if confirmed.server_url.trim().is_empty() {
        confirmed.server_url = base;
    }
    if confirmed.auth_token.trim().is_empty() {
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
    let mut base_rev = revisions.get(col_name).copied().unwrap_or(0);

    let get_resp = sync_http_request("GET", &endpoint, auth_token, None)?;
    if (200..300).contains(&get_resp.status) {
        let blob: EncryptedSyncBlob = serde_json::from_str(&get_resp.body)
            .map_err(|e| format!("Invalid remote {col_name} blob: {e}"))?;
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
                .unwrap_or(base_rev + 1);
            revisions.insert(col_name.to_owned(), new_rev);
            return Ok(merged);
        }
        if put_resp.status == 409 && attempt == 0 {
            let v: serde_json::Value = serde_json::from_str(&put_resp.body).unwrap_or_default();
            if let Some(latest_val) = v.get("latest")
                && let Ok(latest_blob) =
                    serde_json::from_value::<EncryptedSyncBlob>(latest_val.clone())
            {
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
}
