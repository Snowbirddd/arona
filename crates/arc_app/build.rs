use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const CEF_RUNTIME_FILES: &[&str] = &[
    "chrome_100_percent.pak",
    "chrome_200_percent.pak",
    "chrome_elf.dll",
    "d3dcompiler_47.dll",
    "dxcompiler.dll",
    "dxil.dll",
    "icudtl.dat",
    "libcef.dll",
    "libEGL.dll",
    "libGLESv2.dll",
    "resources.pak",
    "v8_context_snapshot.bin",
    "vk_swiftshader.dll",
    "vk_swiftshader_icd.json",
    "vulkan-1.dll",
];

fn main() {
    println!("cargo:rerun-if-changed=assets/arona.rc");
    println!("cargo:rerun-if-changed=assets/arona.ico");
    println!("cargo:rerun-if-env-changed=CEF_PATH");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    embed_windows_resources(&manifest_dir, &out_dir);
    sync_cef_runtime(&manifest_dir, &out_dir);
}

fn embed_windows_resources(manifest_dir: &Path, out_dir: &Path) {
    let assets_dir = manifest_dir.join("assets");
    let rc_file = assets_dir.join("arona.rc");
    let ico_file = assets_dir.join("arona.ico");
    if !rc_file.is_file() || !ico_file.is_file() {
        println!("cargo:warning=Missing assets/arona.rc or assets/arona.ico; skipping Windows icon embedding");
        return;
    }

    let Some(rc_exe) = find_rc_exe() else {
        println!("cargo:warning=Windows SDK rc.exe not found; skipping Windows icon embedding");
        return;
    };

    let res_path = out_dir.join("arona.res");

    let status = Command::new(&rc_exe)
        .current_dir(&assets_dir)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg("arona.rc")
        .status();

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

    for name in CEF_RUNTIME_FILES {
        let src = cef_dir.join(name);
        if src.is_file() {
            copy_if_changed(&src, &profile_dir.join(name));
        }
    }

    let locales_src = cef_dir.join("locales");
    let locales_dst = profile_dir.join("locales");
    if locales_src.is_dir() {
        let _ = fs::create_dir_all(&locales_dst);
        if let Ok(entries) = fs::read_dir(&locales_src) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    if let Some(fname) = p.file_name() {
                        copy_if_changed(&p, &locales_dst.join(fname));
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

fn find_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }

    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = fs::read_dir(kits_bin).ok()?;
    let mut candidates: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path().join("x64").join("rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    candidates.sort();
    candidates.pop()
}
