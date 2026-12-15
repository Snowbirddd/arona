//! Local AES-256-GCM password vault envelope wrapped by a hardware-backed Keystore key.

use std::fs;
use std::path::Path;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use parking_lot::Mutex;

const VAULT_MAGIC: &[u8; 4] = b"ARV2";
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;

static CACHED_KEY: Mutex<Option<[u8; KEY_LEN]>> = Mutex::new(None);

/// Loads the 256-bit vault data key from `key_path` (unwrapping via `unwrap`), or generates
/// and persists a fresh wrapped key via `wrap`.
pub fn load_or_create_data_key(
    key_path: &Path,
    wrap: impl FnOnce(&[u8]) -> Result<Vec<u8>, String>,
    unwrap: impl FnOnce(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<[u8; KEY_LEN], String> {
    let mut guard = CACHED_KEY.lock();
    if let Some(key) = *guard {
        return Ok(key);
    }

    let key = if key_path.is_file() {
        let wrapped = fs::read(key_path).map_err(|e| format!("read vault key failed: {e}"))?;
        let raw = unwrap(&wrapped)?;
        let arr: [u8; KEY_LEN] = raw
            .try_into()
            .map_err(|_| "unwrapped vault key has invalid length".to_owned())?;
        arr
    } else {
        let mut arr = [0u8; KEY_LEN];
        getrandom::fill(&mut arr).map_err(|e| format!("OS RNG unavailable: {e}"))?;
        let wrapped = wrap(&arr)?;
        if let Some(parent) = key_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create vault key dir failed: {e}"))?;
        }
        let tmp = key_path.with_extension("key.tmp");
        fs::write(&tmp, &wrapped).map_err(|e| format!("write vault key failed: {e}"))?;
        if let Err(e) = fs::rename(&tmp, key_path) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("persist vault key failed: {e}"));
        }
        arr
    };

    *guard = Some(key);
    Ok(key)
}

/// Seals `plain` into `ARV2 || nonce(12) || aes_256_gcm(key, plain, aad="ARV2")`.
pub fn seal_with_key(key: &[u8; KEY_LEN], plain: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| format!("cipher init: {e}"))?;
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|e| format!("OS RNG unavailable: {e}"))?;
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plain,
                aad: VAULT_MAGIC,
            },
        )
        .map_err(|e| format!("vault encrypt failed: {e}"))?;
    let mut out = Vec::with_capacity(VAULT_MAGIC.len() + NONCE_LEN + ct.len());
    out.extend_from_slice(VAULT_MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Opens an `ARV2` blob produced by [`seal_with_key`].
pub fn open_with_key(key: &[u8; KEY_LEN], blob: &[u8]) -> Result<Vec<u8>, String> {
    let min_len = VAULT_MAGIC.len() + NONCE_LEN + 16;
    if blob.len() < min_len || !blob.starts_with(VAULT_MAGIC) {
        return Err("invalid Android vault blob header".to_owned());
    }
    let nonce = &blob[VAULT_MAGIC.len()..VAULT_MAGIC.len() + NONCE_LEN];
    let ct = &blob[VAULT_MAGIC.len() + NONCE_LEN..];
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| format!("cipher init: {e}"))?;
    cipher
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: ct,
                aad: VAULT_MAGIC,
            },
        )
        .map_err(|_| "vault decrypt failed (key mismatch or tampered data)".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn arv2_envelope_and_wrapped_key_roundtrip() {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("arona_android_vault_test_{uniq}"));
        let key_path = dir.join("passwords.vault.key");

        let wrap = |b: &[u8]| Ok(b.iter().map(|x| x ^ 0xA5).collect());
        let unwrap = |b: &[u8]| Ok(b.iter().map(|x| x ^ 0xA5).collect());

        let key1 = load_or_create_data_key(&key_path, wrap, unwrap).unwrap();
        let sealed = seal_with_key(&key1, br#"{"entries":[]}"#).unwrap();
        assert!(sealed.starts_with(b"ARV2"));
        assert_eq!(open_with_key(&key1, &sealed).unwrap(), br#"{"entries":[]}"#);

        // Tampering fails authentication.
        let mut tampered = sealed.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        assert!(open_with_key(&key1, &tampered).is_err());

        // Reloading from disk recovers the identical key.
        *CACHED_KEY.lock() = None;
        let key2 = load_or_create_data_key(&key_path, wrap, unwrap).unwrap();
        assert_eq!(key1, key2);
        assert_eq!(open_with_key(&key2, &sealed).unwrap(), br#"{"entries":[]}"#);

        let _ = fs::remove_dir_all(&dir);
    }
}
