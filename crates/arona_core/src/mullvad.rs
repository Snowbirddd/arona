//! Mullvad account API: relay list, device registration, and the persisted VPN login
//! (account number + WireGuard private key, DPAPI-protected on Windows).

use std::net::Ipv4Addr;
use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};

use crate::winhttp::{HttpRequest, request};

const API: &str = "https://api.mullvad.net";

#[derive(Clone, Debug)]
pub struct Relay {
    pub hostname: String,
    pub country: String,
    pub city: String,
    pub ip: Ipv4Addr,
    pub public_key: [u8; 32],
}

fn call(method: &str, path: &str, headers: &str, body: &str) -> Result<serde_json::Value, String> {
    let url = format!("{API}{path}");
    let spec = HttpRequest {
        agent: "Arona-Browser/1.0",
        method,
        url: &url,
        headers,
        body: body.as_bytes(),
        timeouts: [10_000, 10_000, 20_000, 30_000],
        max_redirects: 0,
        max_bytes: 8 << 20,
        limit_label: "Mullvad response too large",
    };
    let (status, out) = request(&spec, |_, _| Ok(()))?;
    let json: serde_json::Value = serde_json::from_slice(&out).unwrap_or(serde_json::Value::Null);
    if !(200..300).contains(&status) {
        let code = json["code"].as_str().unwrap_or("");
        return Err(match code {
            "INVALID_ACCOUNT" => "Invalid Mullvad account number".to_owned(),
            "KEY_LIMIT_REACHED" => {
                "Mullvad device limit reached (5). Remove a device at mullvad.net/account".to_owned()
            }
            _ => format!("Mullvad API error (HTTP {status}) {code}"),
        });
    }
    Ok(json)
}

/// Public relay list (active WireGuard relays only), sorted by country, city, hostname.
pub fn fetch_relays() -> Result<Vec<Relay>, String> {
    let json = call("GET", "/app/v1/relays", "", "")?;
    let mut relays: Vec<Relay> = json["wireguard"]["relays"]
        .as_array()
        .ok_or("Unexpected relay list")?
        .iter()
        .filter(|r| r["active"].as_bool().unwrap_or(false))
        .filter_map(|r| {
            let loc = &json["locations"][r["location"].as_str()?];
            let key = B64.decode(r["public_key"].as_str()?).ok()?;
            Some(Relay {
                hostname: r["hostname"].as_str()?.to_owned(),
                country: loc["country"].as_str()?.to_owned(),
                city: loc["city"].as_str()?.to_owned(),
                ip: r["ipv4_addr_in"].as_str()?.parse().ok()?,
                public_key: key.try_into().ok()?,
            })
        })
        .collect();
    relays.sort_by(|a, b| {
        (&a.country, &a.city, &a.hostname).cmp(&(&b.country, &b.city, &b.hostname))
    });
    Ok(relays)
}

/// Exchanges the account number for an access token and registers `pubkey` as a device.
/// Returns the tunnel IPv4 address assigned to this device.
pub fn register_device(account: &str, pubkey: &[u8; 32]) -> Result<Ipv4Addr, String> {
    let hdr = "Content-Type: application/json\r\n";
    let tok = call(
        "POST",
        "/auth/v1/token",
        hdr,
        &serde_json::json!({ "account_number": account }).to_string(),
    )?;
    let token = tok["access_token"].as_str().ok_or("No access token")?;
    let auth = format!("{hdr}Authorization: Bearer {token}\r\n");
    let dev = call(
        "POST",
        "/accounts/v1/devices",
        &auth,
        &serde_json::json!({ "pubkey": B64.encode(pubkey), "hijack_dns": false }).to_string(),
    )?;
    let addr = dev["ipv4_address"].as_str().ok_or("No tunnel address")?;
    addr.split('/')
        .next()
        .and_then(|a| a.parse().ok())
        .ok_or_else(|| "Bad tunnel address".to_owned())
}

#[derive(Serialize, Deserialize, Default)]
struct StoredLogin {
    /// DPAPI-protected, base64.
    account: String,
    private_key: String,
    address: String,
}

/// A registered Mullvad device.
#[derive(Clone)]
pub struct Login {
    pub account: String,
    pub private_key: [u8; 32],
    pub address: Ipv4Addr,
}

fn login_path() -> PathBuf {
    crate::store::default_data_dir().join("vpn.json")
}

fn seal(b: &[u8]) -> Result<String, String> {
    crate::password_vault::dpapi_protect(b).map(|c| B64.encode(c))
}

fn unseal(s: &str) -> Option<Vec<u8>> {
    crate::password_vault::dpapi_unprotect(&B64.decode(s).ok()?).ok()
}

pub fn save_login(l: &Login) -> Result<(), String> {
    let s = StoredLogin {
        account: seal(l.account.as_bytes())?,
        private_key: seal(&l.private_key)?,
        address: l.address.to_string(),
    };
    let path = login_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(path, serde_json::to_vec(&s).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

pub fn load_login() -> Option<Login> {
    let s: StoredLogin = serde_json::from_slice(&std::fs::read(login_path()).ok()?).ok()?;
    Some(Login {
        account: String::from_utf8(unseal(&s.account)?).ok()?,
        private_key: unseal(&s.private_key)?.try_into().ok()?,
        address: s.address.parse().ok()?,
    })
}

pub fn clear_login() {
    let _ = std::fs::remove_file(login_path());
}

/// Random WireGuard private key (clamped by the x25519 implementation on use).
pub fn new_private_key() -> [u8; 32] {
    let mut k = [0u8; 32];
    let _ = getrandom::fill(&mut k);
    k
}
