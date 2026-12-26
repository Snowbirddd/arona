//! Small self-updater: fetch a signed `latest.json` from GitHub Releases, download a gzipped
//! `arona.exe` (about 30 MB instead of the 216 MB installer), verify it, and swap it in.
//!
//! The Chromium runtime (`libcef.dll` and friends) is not part of an update. The manifest carries
//! the SHA-256 of the `libcef.dll` the new exe was built against; if the installed one differs, the
//! update needs the full installer and `UpdateInfo::small` is false.
//!
//! Trust: the manifest is signed with an ed25519 key whose public half is `UPDATE_PUBLIC_KEY_B64`.
//! The signature covers the version and both hashes, so a tampered release is refused even though
//! GitHub serves the files. With no key compiled in, nothing is ever installed.

use base64::Engine as _;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Canonical application release version (supports 4-part strings like `0.3.2.1`
/// that Cargo's 3-part SemVer field in `Cargo.toml` cannot hold).
pub const APP_VERSION: &str = "0.4.8";

/// Where the signed manifest lives: an asset of the newest GitHub release. Public repos only;
/// a private repo answers 404 and the check reports "no update information".
pub const MANIFEST_URL: &str =
    "https://github.com/Snowbirddd/arona/releases/latest/download/latest.json";

/// Base64 ed25519 public key (32 bytes). Generate with the `update_tool` example (`keygen`).
pub const UPDATE_PUBLIC_KEY_B64: &str = "crSgFfhTyfrIPxmYL1FzQgs9ZFHjWVQ3iBT8xhKta5o=";

const MAX_MANIFEST_BYTES: usize = 64 * 1024;
const MAX_DOWNLOAD_BYTES: usize = 120 * 1024 * 1024;
const MAX_EXE_BYTES: u64 = 200 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub version: String,
    /// `arona.exe.gz` asset URL.
    pub url: String,
    /// SHA-256 (hex) of the decompressed `arona.exe`.
    pub sha256: String,
    /// SHA-256 (hex) of the `libcef.dll` this exe needs.
    pub runtime_sha256: String,
    /// Full installer page or asset, shown when the runtime changed.
    #[serde(default)]
    pub full_url: String,
    /// Optional release notes / changelog shown in the Settings sidebar updater.
    #[serde(default)]
    pub changelog: String,
    /// Base64 ed25519 signature over [`signed_message`].
    pub signature: String,
}

#[derive(Clone, Debug)]
pub struct UpdateInfo {
    pub manifest: Manifest,
    /// True when only `arona.exe` has to change.
    pub small: bool,
}

pub fn signed_message(version: &str, sha256: &str, runtime_sha256: &str) -> Vec<u8> {
    format!("arona-update-v1\n{version}\n{sha256}\n{runtime_sha256}").into_bytes()
}

pub fn sign_manifest(key: &SigningKey, version: &str, sha256: &str, runtime_sha256: &str) -> String {
    let sig = key.sign(&signed_message(version, sha256, runtime_sha256));
    base64::engine::general_purpose::STANDARD.encode(sig.to_bytes())
}

pub fn verify_manifest(public_key_b64: &str, m: &Manifest) -> Result<(), String> {
    let std_b64 = base64::engine::general_purpose::STANDARD;
    let key_bytes: [u8; 32] = std_b64
        .decode(public_key_b64.trim())
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or("No update signing key is built into this version of Arona")?;
    let key = VerifyingKey::from_bytes(&key_bytes).map_err(|e| format!("Bad update key: {e}"))?;
    let sig_bytes: [u8; 64] = std_b64
        .decode(m.signature.trim())
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or("Update signature is malformed")?;
    key.verify(
        &signed_message(&m.version, &m.sha256, &m.runtime_sha256),
        &Signature::from_bytes(&sig_bytes),
    )
    .map_err(|_| "Update signature does not match; refusing it".to_owned())?;
    let full = m.full_url.trim();
    if !full.is_empty() {
        let trusted_prefix = MANIFEST_URL
            .split_once("releases/")
            .map(|(prefix, _)| prefix)
            .unwrap_or("https://github.com/Snowbirddd/arona/");
        let parsed = url::Url::parse(full)
            .map_err(|_| "Update full_url is malformed".to_owned())?;
        if !parsed.as_str().starts_with(trusted_prefix) {
            return Err(format!(
                "Update full_url is outside the trusted release repository: {full}"
            ));
        }
    }
    Ok(())
}

/// Numeric `a.b.c` comparison with optional `-prerelease` suffix; a release is newer than a
/// prerelease of the same numeric version.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    fn parse(s: &str) -> (Vec<u64>, Option<&str>) {
        let trimmed = s.trim().trim_start_matches('v');
        let (nums, pre) = match trimmed.split_once('-') {
            Some((n, p)) if !p.is_empty() => (n, Some(p)),
            Some((n, _)) => (n, None),
            None => (trimmed, None),
        };
        let parts = nums.split('.').map(|p| p.parse().unwrap_or(0)).collect();
        (parts, pre)
    }
    let ((a, a_pre), (b, b_pre)) = (parse(candidate), parse(current));
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    match (a_pre, b_pre) {
        (None, Some(_)) => true,
        (Some(_), None) | (None, None) => false,
        (Some(x), Some(y)) => {
            let (mut xi, mut yi) = (x.split('.'), y.split('.'));
            loop {
                match (xi.next(), yi.next()) {
                    (Some(xp), Some(yp)) if xp == yp => continue,
                    (Some(xp), Some(yp)) => {
                        return match (xp.parse::<u64>(), yp.parse::<u64>()) {
                            (Ok(xn), Ok(yn)) => xn > yn,
                            _ => xp > yp,
                        };
                    }
                    (Some(_), None) => return true,
                    _ => return false,
                }
            }
        }
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

pub fn sha256_file_hex(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(windows)]
fn get(url: &str, max_bytes: usize, timeout_ms: i32) -> Result<Vec<u8>, String> {
    let spec = crate::winhttp::HttpRequest {
        agent: "Arona-Updater/1.0",
        method: "GET",
        url,
        headers: "",
        body: &[],
        timeouts: [timeout_ms, timeout_ms, timeout_ms, timeout_ms],
        max_redirects: 6,
        max_bytes,
        limit_label: "Update download is larger than expected",
    };
    let (status, body) = crate::winhttp::request(&spec, |_, next| {
        if next.scheme() == "https" { Ok(()) } else { Err(format!("Refusing non-HTTPS update URL {next}")) }
    })?;
    if !(200..300).contains(&status) {
        return Err(format!("Update server answered HTTP {status}"));
    }
    Ok(body)
}

#[cfg(not(windows))]
fn get(_: &str, _: usize, _: i32) -> Result<Vec<u8>, String> {
    Err("Updates are only supported on Windows".to_owned())
}

fn install_dir() -> Result<PathBuf, String> {
    std::env::current_exe()
        .map_err(|e| e.to_string())?
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "Cannot find the install folder".to_owned())
}

/// Fetch and verify the manifest. `Ok(None)` means this build is already current.
pub fn check(current_version: &str) -> Result<Option<UpdateInfo>, String> {
    let raw = get(MANIFEST_URL, MAX_MANIFEST_BYTES, 15_000)
        .map_err(|e| format!("No update information available ({e})"))?;
    let manifest: Manifest =
        serde_json::from_slice(&raw).map_err(|e| format!("Update manifest is invalid: {e}"))?;
    verify_manifest(UPDATE_PUBLIC_KEY_B64, &manifest)?;
    if !is_newer(&manifest.version, current_version) {
        return Ok(None);
    }
    // Hashing libcef.dll takes about a second, so it only happens once an update exists.
    let installed_runtime = sha256_file_hex(&install_dir()?.join("libcef.dll")).ok();
    let small = installed_runtime
        .as_deref()
        .is_some_and(|h| h.eq_ignore_ascii_case(manifest.runtime_sha256.trim()));
    Ok(Some(UpdateInfo { manifest, small }))
}

/// Download the gzipped exe, check its hash against the signed manifest, and write it next to the
/// installed exe as `arona.update.exe`.
pub fn download(info: &UpdateInfo) -> Result<PathBuf, String> {
    use std::io::Read;
    if !info.small {
        return Err("This update changes the browser engine; install the full installer".to_owned());
    }
    let gz = get(&info.manifest.url, MAX_DOWNLOAD_BYTES, 60_000)?;
    let mut exe = Vec::new();
    flate2::read::GzDecoder::new(&gz[..])
        .take(MAX_EXE_BYTES)
        .read_to_end(&mut exe)
        .map_err(|e| format!("Update is not a valid gzip file: {e}"))?;
    if sha256_hex(&exe) != info.manifest.sha256.to_ascii_lowercase() {
        return Err("Downloaded update does not match its signed hash; discarded".to_owned());
    }
    if exe.len() < 1024 || &exe[..2] != b"MZ" {
        return Err("Downloaded update is not a Windows executable".to_owned());
    }
    let staged = install_dir()?.join("arona.update.exe");
    std::fs::write(&staged, &exe).map_err(|e| format!("Cannot stage update: {e}"))?;
    Ok(staged)
}

/// Flag the restarted exe gets: `--wait-pid=<old pid>` makes it wait for that process to exit.
pub const WAIT_PID_FLAG: &str = "--wait-pid=";

/// Swap the staged exe in and start it again once this process is gone. The caller must quit
/// right after. Windows lets a running exe be renamed but not overwritten, hence the rename.
#[cfg(windows)]
pub fn install_and_restart(staged: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let old = exe.with_file_name("arona.old.exe");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| format!("Cannot move the running exe aside: {e}"))?;
    if let Err(e) = std::fs::rename(staged, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("Cannot put the new exe in place: {e}"));
    }
    // Start the new exe now but have it wait for this process to end (`--wait-pid`, handled at the
    // top of main): while this one lives its single-instance mutex would swallow the new launch.
    // No PowerShell helper: hidden PowerShell is blocked or killed by some security setups, which
    // left the app closed with nothing reopened.
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    std::process::Command::new(&exe)
        .arg(format!("{WAIT_PID_FLAG}{}", std::process::id()))
        .current_dir(exe.parent().unwrap_or(Path::new(".")))
        .creation_flags(DETACHED_PROCESS)
        .spawn()
        .map_err(|e| format!("Updated, but could not restart: {e}"))?;
    Ok(())
}

#[cfg(not(windows))]
pub fn install_and_restart(_: &Path) -> Result<(), String> {
    Err("Updates are only supported on Windows".to_owned())
}

/// Remove the previous exe left by the last update. Call once at startup; failure is fine.
pub fn cleanup_after_update() {
    if let Ok(dir) = install_dir() {
        let _ = std::fs::remove_file(dir.join("arona.old.exe"));
        let _ = std::fs::remove_file(dir.join("arona.update.exe"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    fn manifest(version: &str) -> Manifest {
        Manifest {
            version: version.into(),
            url: "https://example.invalid/arona.exe.gz".into(),
            sha256: "aa".into(),
            runtime_sha256: "bb".into(),
            full_url: String::new(),
            changelog: String::new(),
            signature: sign_manifest(&key(), version, "aa", "bb"),
        }
    }

    #[test]
    fn version_order() {
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(is_newer("v0.2", "0.1.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.1"));
        assert!(is_newer("1.0.0.1", "1.0.0"));
        assert!(is_newer("0.3.2.1", "0.3.2"));
        assert!(!is_newer("0.3.2.1", APP_VERSION));
        assert!(is_newer("0.4.7-beta", "0.4.6"));
        assert!(is_newer("0.4.7", "0.4.7-beta"));
        assert!(!is_newer("0.4.7-beta", "0.4.7"));
        assert!(!is_newer("0.4.7-beta", "0.4.7-beta"));
        assert!(is_newer("0.4.7-beta.2", "0.4.7-beta.1"));
    }

    #[test]
    fn signature_round_trip_and_tamper() {
        let pk = base64::engine::general_purpose::STANDARD.encode(key().verifying_key().to_bytes());
        let m = manifest("0.2.0");
        assert!(verify_manifest(&pk, &m).is_ok());
        let mut bad = m.clone();
        bad.sha256 = "cc".into();
        assert!(verify_manifest(&pk, &bad).is_err());
        let mut bad = m;
        bad.version = "9.9.9".into();
        assert!(verify_manifest(&pk, &bad).is_err());
        assert!(verify_manifest("", &manifest("0.2.0")).is_err());
    }

    #[test]
    fn rejects_untrusted_full_url() {
        let pk = base64::engine::general_purpose::STANDARD.encode(key().verifying_key().to_bytes());
        let mut trusted = manifest("0.4.7");
        trusted.full_url =
            "https://github.com/Snowbirddd/arona/releases/download/v0.4.7/AronaSetup.exe".into();
        assert!(verify_manifest(&pk, &trusted).is_ok());

        for bad_url in [
            "https://evil.example/AronaSetup.exe",
            "http://github.com/Snowbirddd/arona/releases/download/v0.4.7/AronaSetup.exe",
            "https://github.com/Snowbirddd/arona-evil/releases/download/v0.4.7/AronaSetup.exe",
            "https://github.com/Snowbirddd/arona/../evil/repo/releases/download/v0.4.7/AronaSetup.exe",
        ] {
            let mut bad = manifest("0.4.7");
            bad.full_url = bad_url.into();
            assert!(verify_manifest(&pk, &bad).is_err(), "should reject {bad_url}");
        }
    }
}
