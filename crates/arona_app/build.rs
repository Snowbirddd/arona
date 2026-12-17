use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../../installer/cef-runtime-files.txt");
    println!("cargo:rerun-if-changed=../../installer/cef-webgpu-files.txt");
    println!("cargo:rerun-if-changed=../../installer/cef-locales.txt");
    println!("cargo:rerun-if-changed=assets/arona.ico");
    println!("cargo:rerun-if-env-changed=CEF_PATH");
    println!("cargo:rerun-if-env-changed=CEF_INCLUDE_WEBGPU");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    embed_windows_resources(&manifest_dir, &out_dir);
    sync_cef_runtime(&manifest_dir, &out_dir);
}

fn parse_version_quad(version: &str) -> (u16, u16, u16, u16) {
    let core = version.split(&['-', '+'][..]).next().unwrap_or(version);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
    let build = parts.next().and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
    (major, minor, patch, build)
}

/// Read `arona_core::updater::APP_VERSION` so Windows PE `VERSIONINFO` matches
/// 4-part release versions (e.g., `0.3.2.1`) without duplicating version constants.
fn read_app_version(manifest_dir: &Path) -> Option<String> {
    let updater_path = manifest_dir.join("../arona_core/src/updater.rs");
    println!("cargo:rerun-if-changed={}", updater_path.display());
    let contents = fs::read_to_string(updater_path).ok()?;
    for line in contents.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("pub const APP_VERSION: &str = \"")
            && let Some(ver) = rest.strip_suffix("\";")
        {
            return Some(ver.to_string());
        }
    }
    None
}

fn generate_rc_contents(version: &str) -> String {
    let (major, minor, patch, build) = parse_version_quad(version);
    format!(
        r#"1 ICON "arona.ico"

1 VERSIONINFO
FILEVERSION     {major},{minor},{patch},{build}
PRODUCTVERSION  {major},{minor},{patch},{build}
FILEOS          0x40004
FILETYPE        0x1
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName",      "Arona\0"
            VALUE "FileDescription",  "Arona\0"
            VALUE "FileVersion",      "{major}.{minor}.{patch}.{build}\0"
            VALUE "InternalName",     "arona\0"
            VALUE "OriginalFilename", "arona.exe\0"
            VALUE "ProductName",      "Arona\0"
            VALUE "ProductVersion",   "{major}.{minor}.{patch}.{build}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    )
}

fn embed_windows_resources(manifest_dir: &Path, out_dir: &Path) {
    let assets_dir = manifest_dir.join("assets");
    let ico_file = assets_dir.join("arona.ico");
    if !ico_file.is_file() {
        println!("cargo:warning=Missing assets/arona.ico; skipping Windows icon embedding");
        return;
    }

    let Some((rc_exe, is_llvm_rc)) = find_rc_exe() else {
        println!("cargo:warning=Windows SDK rc.exe / llvm-rc not found; skipping Windows icon embedding");
        return;
    };

    let app_version = read_app_version(manifest_dir)
        .or_else(|| env::var("CARGO_PKG_VERSION").ok())
        .unwrap_or_else(|| "0.1.0".to_string());
    let generated_rc_path = out_dir.join("arona_generated.rc");
    if let Err(err) = fs::write(&generated_rc_path, generate_rc_contents(&app_version)) {
        println!(
            "cargo:warning=Failed to write {} ({err}); skipping Windows icon embedding",
            generated_rc_path.display()
        );
        return;
    }

    let res_path = out_dir.join("arona.res");

    let mut cmd = Command::new(&rc_exe);
    cmd.current_dir(&assets_dir);
    if is_llvm_rc {
        // `llvm-rc` has no `/nologo` flag and needs `/no-preprocess` when no external `clang` preprocessor
        // is guaranteed; `arona_generated.rc` contains no `#include` or macro directives.
        cmd.arg("/no-preprocess")
            .arg("/I")
            .arg(&assets_dir)
            .arg("/FO")
            .arg(&res_path)
            .arg(&generated_rc_path);
    } else {
        cmd.arg("/nologo")
            .arg("/i")
            .arg(&assets_dir)
            .arg("/fo")
            .arg(&res_path)
            .arg(&generated_rc_path);
    }
    let status = cmd.status();

    match status {
        Ok(s) if s.success() && res_path.is_file() => {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
        }
        Ok(s) => {
            println!("cargo:warning=rc.exe failed with status {s}; skipping Windows icon embedding");
        }
        Err(err) => {
            println!("cargo:warning=Failed to run rc.exe ({err}); skipping Windows icon embedding");
        }
    }
}

fn load_manifest_list(manifest_dir: &Path, filename: &str) -> Option<Vec<String>> {
    let list_path = manifest_dir.join("..").join("..").join("installer").join(filename);
    let contents = match fs::read_to_string(&list_path) {
        Ok(c) => c,
        Err(err) => {
            println!(
                "cargo:warning=Failed to read CEF manifest at {} ({err})",
                list_path.display()
            );
            return None;
        }
    };

    Some(
        contents
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(ToOwned::to_owned)
            .collect(),
    )
}

fn sync_cef_runtime(manifest_dir: &Path, out_dir: &Path) {
    let cef_dir = env::var("CEF_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| manifest_dir.join("..").join("..").join(".cef"));
    if !cef_dir.join("libcef.dll").is_file() {
        println!(
            "cargo:warning=CEF runtime not found at {}; skipping runtime copy",
            cef_dir.display()
        );
        return;
    }

    // OUT_DIR is typically `target/<profile>/build/<pkg>-<hash>/out`.
    // Walk up 3 ancestors to reach `target/<profile>`.
    let Some(profile_dir) = out_dir.ancestors().nth(3) else {
        return;
    };

    // Remove obsolete CEF runtime DLLs from older Chromium versions (e.g. CEF 150 separate ANGLE
    // DLLs that conflict with CEF 158's statically linked ANGLE).
    for obsolete in ["libEGL.dll", "libGLESv2.dll", "dxil.dll"] {
        let stale = profile_dir.join(obsolete);
        if stale.is_file() {
            let _ = fs::remove_file(&stale);
        }
    }

    for name in load_manifest_list(manifest_dir, "cef-runtime-files.txt").unwrap_or_default() {
        let src = cef_dir.join(&name);
        if src.is_file() {
            copy_if_changed(&src, &profile_dir.join(&name));
        }
    }

    let include_webgpu = env::var("CEF_INCLUDE_WEBGPU").as_deref() == Ok("1");
    if let Some(webgpu_files) = load_manifest_list(manifest_dir, "cef-webgpu-files.txt") {
        for name in webgpu_files {
            let dst = profile_dir.join(&name);
            if include_webgpu {
                let src = cef_dir.join(&name);
                if src.is_file() {
                    copy_if_changed(&src, &dst);
                }
            } else if dst.is_file() {
                let _ = fs::remove_file(&dst);
            }
        }
    }

    let locales_src = cef_dir.join("locales");
    let locales_dst = profile_dir.join("locales");
    if let Some(allowed_locales) = load_manifest_list(manifest_dir, "cef-locales.txt") {
        if locales_src.is_dir() {
            let _ = fs::create_dir_all(&locales_dst);
            for name in &allowed_locales {
                let src = locales_src.join(name);
                if src.is_file() && fs::metadata(&src).map(|m| m.len() > 0).unwrap_or(false) {
                    copy_if_changed(&src, &locales_dst.join(name));
                }
            }
        }

        if locales_dst.is_dir() {
            if let Ok(entries) = fs::read_dir(&locales_dst) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if !p.is_file() {
                        continue;
                    }
                    let is_allowed = p
                        .file_name()
                        .and_then(|f| f.to_str())
                        .is_some_and(|fname| {
                            allowed_locales
                                .iter()
                                .any(|allowed| allowed.eq_ignore_ascii_case(fname))
                        });
                    let is_empty = fs::metadata(&p).map(|m| m.len() == 0).unwrap_or(true);
                    if !is_allowed || is_empty {
                        let _ = fs::remove_file(&p);
                    }
                }
            }
        }
    }
}

fn copy_if_changed(src: &Path, dst: &Path) {
    if let (Ok(sm), Ok(dm)) = (fs::metadata(src), fs::metadata(dst)) {
        if sm.len() == dm.len() {
            return;
        }
    }
    let _ = fs::copy(src, dst);
}

fn find_rc_exe() -> Option<(PathBuf, bool)> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some((PathBuf::from("rc.exe"), false));
    }

    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = fs::read_dir(kits_bin) {
        let mut candidates: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("x64").join("rc.exe"))
            .filter(|p| p.is_file())
            .collect();
        candidates.sort();
        if let Some(rc) = candidates.pop() {
            return Some((rc, false));
        }
    }

    for candidate in ["llvm-rc", "llvm-rc.exe", "/usr/local/bin/llvm-rc", "/usr/bin/llvm-rc"] {
        if Command::new(candidate).arg("/?").output().is_ok() {
            return Some((PathBuf::from(candidate), true));
        }
    }
    None
}
