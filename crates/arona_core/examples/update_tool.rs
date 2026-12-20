//! Release helper for the small updater (see `arona_core::updater`).
//!
//!   cargo run --release -p arona_core --example update_tool -- keygen <keyfile>
//!   cargo run --release -p arona_core --example update_tool -- build --exe <arona.exe> \
//!       --libcef <libcef.dll> --version 0.1.1 --key <keyfile> --asset-url <https://.../arona.exe.gz> \
//!       [--full-url <https://.../AronaSetup.exe>] --out <dir>
//!
//! `keygen` writes the private seed (base64) to the file and prints the public key to paste into
//! `UPDATE_PUBLIC_KEY_B64`. `build` writes `arona.exe.gz` and a signed `latest.json` into `--out`.

use arona_core::updater::{Manifest, sha256_file_hex, sign_manifest};
use base64::Engine as _;
use ed25519_dalek::SigningKey;
use std::io::Write;

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn need(args: &[String], name: &str) -> String {
    arg(args, name).unwrap_or_else(|| panic!("missing {name}"))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let b64 = base64::engine::general_purpose::STANDARD;
    match args.first().map(String::as_str) {
        Some("keygen") => {
            let path = args.get(1).expect("usage: keygen <keyfile>");
            assert!(!std::path::Path::new(path).exists(), "{path} already exists; not overwriting");
            let mut seed = [0u8; 32];
            getrandom::fill(&mut seed).expect("random");
            std::fs::write(path, b64.encode(seed)).expect("write key");
            println!("private key written to {path} (keep it out of the repo)");
            println!("UPDATE_PUBLIC_KEY_B64 = \"{}\"", b64.encode(SigningKey::from_bytes(&seed).verifying_key().to_bytes()));
        }
        Some("build") => {
            let exe = std::fs::read(need(&args, "--exe")).expect("read exe");
            let seed: [u8; 32] = b64
                .decode(std::fs::read_to_string(need(&args, "--key")).expect("read key").trim())
                .ok()
                .and_then(|v| v.try_into().ok())
                .expect("key file must hold a base64 32-byte seed");
            let version = need(&args, "--version");
            let sha256 = arona_core::updater::sha256_hex(&exe);
            let runtime_sha256 = sha256_file_hex(std::path::Path::new(&need(&args, "--libcef"))).expect("hash libcef");
            let out = std::path::PathBuf::from(need(&args, "--out"));
            std::fs::create_dir_all(&out).expect("create out dir");

            let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
            gz.write_all(&exe).expect("gzip");
            let gz = gz.finish().expect("gzip finish");
            std::fs::write(out.join("arona.exe.gz"), &gz).expect("write gz");

            let manifest = Manifest {
                signature: sign_manifest(&SigningKey::from_bytes(&seed), &version, &sha256, &runtime_sha256),
                version,
                url: need(&args, "--asset-url"),
                sha256,
                runtime_sha256,
                full_url: arg(&args, "--full-url").unwrap_or_default(),
                changelog: arg(&args, "--changelog").unwrap_or_default(),
            };
            std::fs::write(out.join("latest.json"), serde_json::to_string_pretty(&manifest).unwrap()).expect("write manifest");
            println!("exe {:.1} MB -> arona.exe.gz {:.1} MB", exe.len() as f64 / 1e6, gz.len() as f64 / 1e6);
        }
        _ => eprintln!("usage: update_tool keygen <keyfile> | build --exe ... (see file header)"),
    }
}
