#![windows_subsystem = "windows"]

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Footer: `[payload.zip][sha256(payload) 32 bytes][payload len u64 LE]["ARONASF2"]`.
const SFX_MAGIC: &[u8; 8] = b"ARONASF2";
const HASH_LEN: u64 = 32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
}

/// Absolute path to Windows PowerShell. `Command::new("powershell.exe")` would search the
/// installer's own folder (usually Downloads) first, so a planted powershell.exe could run.
fn powershell_exe() -> PathBuf {
    let mut buf = [0u16; 260];
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    let system = if n > 0 && n < buf.len() {
        PathBuf::from(String::from_utf16_lossy(&buf[..n]))
    } else {
        PathBuf::from(r"C:\Windows\System32")
    };
    system.join(r"WindowsPowerShell\v1.0\powershell.exe")
}

/// Creates a fresh, unpredictable staging folder; fails rather than reuse an existing one.
fn create_stage_dir() -> Option<PathBuf> {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    for _ in 0..8 {
        let mut h = RandomState::new().build_hasher();
        h.write_u32(std::process::id());
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        let dir = env::temp_dir().join(format!("arona-setup-{:016x}", h.finish()));
        if fs::create_dir(&dir).is_ok() {
            return Some(dir);
        }
    }
    None
}

/// SHA-256 of `file` as uppercase hex, via PowerShell (path passed in the environment, never
/// spliced into the command text).
fn sha256_hex(ps: &Path, file: &Path) -> Option<String> {
    let out = Command::new(ps)
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "(Get-FileHash -Algorithm SHA256 -LiteralPath $env:ARONA_FILE).Hash",
        ])
        .env("ARONA_FILE", file)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_ascii_uppercase())
}

/// Writes the embedded payload to `zip_path` and returns its expected SHA-256.
fn extract_appended_zip(zip_path: &Path) -> io::Result<[u8; 32]> {
    let exe_path = env::current_exe()?;
    let mut exe_file = File::open(&exe_path)?;
    let total_len = exe_file.metadata()?.len();
    if total_len < 16 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "installer image too small",
        ));
    }

    exe_file.seek(SeekFrom::End(-16))?;
    let mut footer = [0_u8; 16];
    exe_file.read_exact(&mut footer)?;
    if &footer[8..16] != SFX_MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "missing ARONASF2 payload footer",
        ));
    }

    let payload_len = u64::from_le_bytes(footer[0..8].try_into().unwrap());
    let meta_len = 16 + HASH_LEN;
    if payload_len == 0 || payload_len.saturating_add(meta_len) > total_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid ARONASF2 payload length",
        ));
    }
    exe_file.seek(SeekFrom::End(-(meta_len as i64)))?;
    let mut expected = [0_u8; 32];
    exe_file.read_exact(&mut expected)?;

    let payload_offset = total_len - meta_len - payload_len;
    exe_file.seek(SeekFrom::Start(payload_offset))?;

    let mut out_file = OpenOptions::new().write(true).create_new(true).open(zip_path)?;
    let mut remaining = payload_len;
    let mut buf = [0_u8; 64 * 1024];
    while remaining > 0 {
        let to_read = (remaining as usize).min(buf.len());
        let n = exe_file.read(&mut buf[..to_read])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated ARONASFX payload",
            ));
        }
        out_file.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    out_file.flush()?;
    Ok(expected)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let silent = args.iter().any(|a| {
        matches!(
            a.to_ascii_lowercase().as_str(),
            "/s" | "/q" | "/silent" | "/verysilent" | "-s" | "-q" | "--silent" | "-silent"
        )
    });
    let no_desktop = args.iter().any(|a| {
        matches!(
            a.to_ascii_lowercase().as_str(),
            "--no-desktop" | "-nodesktopshortcut" | "/nodesktop"
        )
    });

    // `--install-dir <path>`: install elsewhere; `--test`: side-by-side test install.
    let install_dir = args
        .iter()
        .position(|a| a.eq_ignore_ascii_case("--install-dir"))
        .and_then(|i| args.get(i + 1))
        .cloned();
    let test_install = args.iter().any(|a| a.eq_ignore_ascii_case("--test"));

    let ps = powershell_exe();
    let Some(stage_dir) = create_stage_dir() else {
        return ExitCode::from(2);
    };

    let zip_path = stage_dir.join("payload.zip");
    let Ok(expected) = extract_appended_zip(&zip_path) else {
        let _ = fs::remove_dir_all(&stage_dir);
        return ExitCode::from(3);
    };
    let expected_hex: String = expected.iter().map(|b| format!("{b:02X}")).collect();
    if sha256_hex(&ps, &zip_path).as_deref() != Some(expected_hex.as_str()) {
        let _ = fs::remove_dir_all(&stage_dir);
        return ExitCode::from(7);
    }

    let extract_dir = stage_dir.join("files");
    let extract_status = Command::new(&ps)
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "Add-Type -AssemblyName System.IO.Compression.FileSystem; [System.IO.Compression.ZipFile]::ExtractToDirectory($env:ARONA_ZIP, $env:ARONA_DEST)",
        ])
        .env("ARONA_ZIP", &zip_path)
        .env("ARONA_DEST", &extract_dir)
        .creation_flags(CREATE_NO_WINDOW)
        .status();

    let Ok(st) = extract_status else {
        let _ = fs::remove_dir_all(&stage_dir);
        return ExitCode::from(4);
    };
    if !st.success() {
        let _ = fs::remove_dir_all(&stage_dir);
        return ExitCode::from(5);
    }

    let install_ps1 = extract_dir.join("install.ps1");
    let mut cmd = Command::new(&ps);
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
    ]);
    cmd.arg(&install_ps1);
    if silent {
        cmd.arg("-Silent");
    }
    if no_desktop {
        cmd.arg("-NoDesktopShortcut");
    }
    if let Some(dir) = &install_dir {
        cmd.arg("-InstallDir").arg(dir);
    }
    if test_install {
        cmd.arg("-TestInstall");
    }
    cmd.creation_flags(CREATE_NO_WINDOW);

    let code = match cmd.status() {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
        Err(_) => ExitCode::from(6),
    };

    let _ = fs::remove_dir_all(&stage_dir);
    code
}
