# Arona

Fully Vibecoded dont know coding for shit, beware. [Aronaring](https://youtu.be/i0MmYvlQfgE?si=BN0E8bTyovZY_ATm)

Audited with https://github.com/cloudflare/security-audit-skill

A fast, zero-AI, zero-telemetry, sidebar-first desktop browser for Windows. Written in Rust with
[GPUI](https://www.gpui.rs/) for the interface and spring-physics animation, and
[Chromium Embedded Framework (CEF)](https://bitbucket.org/chromiumembedded/cef) for web pages.

> Work in progress (v0.2). Windows only. The Android client is parked on the `android` branch.
>
> **Download:** grab `AronaSetup.exe` from the [latest release](https://github.com/Snowbirddd/arona/releases/latest). Installed copies update themselves.

## Features

- **Spaces and profiles**: separate colour themes, cookies and storage per profile; favorites, pinned tabs,
  nested folders, "Today" tabs with auto-archive, and Reopen Last Closed Tab.
- **Split view** (2-4 panes), command bar (`Ctrl+T` / `Ctrl+L`), Peek and Mini Window floating windows.
- **Built-in ad blocker**: network and cosmetic filtering, per-site pause, filter-list subscriptions,
  your own rules, and a request log. No extension needed.
- **Boosts**: per-site CSS, colour tints, Element Zapper and user JavaScript, plus userscripts.
- **Passwords**: encrypted local vault (Windows DPAPI) with autofill, password generator, and import from
  Chromium browsers, Firefox and Zen.
- **Media**: mini player in the sidebar for tabs playing in the background, picture-in-picture, auto-PiP.
- **Self-hosted sync**: end-to-end encrypted sync between your devices with your own server
  (`arona_sync_server`).
- **Extensions**: Chrome Web Store extensions through CEF.
- **Built-in site tweaks**: native control panels for X and YouTube (hide ads, Grok and other clutter), plus a
  download button for videos and GIFs on X posts.
- **Layout**: auto-hiding sidebar; when it is hidden the address bar moves up into the title bar. Custom themes,
  character theme presets and adjustable favorite sizes.
- **Performance**: game mode, efficiency mode, and an option to keep your open tabs across restarts.
- **Self-updating**: signed updates from GitHub Releases, installed and restarted from inside the browser.
- **First-run setup** and a reorganised Settings page.

No AI features, no telemetry, and Chromium's background services are switched off.

## Repository layout

| Path | What it is |
| --- | --- |
| `crates/arona_motion` | Spring physics and motion presets |
| `crates/arona_core` | Browser model, appearance tokens, ad blocking, boosts, vault, sync, import, persistence |
| `crates/arona_engine` | `WebEngine` trait and the CEF backend |
| `crates/arona_ui_kit` | Shared GPUI primitives, theme tokens, `TextField`, color picker, popup/Win32 helpers |
| `crates/arona_state` | `BrowserController`, tab/event/extension/sync/autofill state, floating popups |
| `crates/arona_pages` | Internal `arona://*` pages (`Settings`, `Downloads`, `History`, `Easels`, `NewTab`) |
| `crates/arona_ui` | Thin GPUI browser shell (`BrowserWindow`, `content_frame`, `sidebar`, `drawer`, inline Peek) |
| `crates/arona_app` | The `arona` executable and bundled assets (icon, first-run setup page) |
| `crates/arona_sync_server` | Self-hosted sync server |
| `installer/` | Self-extracting Windows installer scripts |
| `docs/`, `PLAN.md` | Design notes and the feature plan |

## Building (Windows)

You need the pinned Rust toolchain (`rust-toolchain.toml`, edition 2024), the MSVC build tools (Visual Studio 2022 C++ workload), and CMake plus Ninja on your `PATH` (the CEF wrapper `cef-dll-sys` is built with them; Visual Studio's C++ CMake tools include both).

1. **CEF runtime.** Put the CEF **150.0.14** Windows 64-bit *minimal* distribution
   (`cef_binary_150.0.14+gabc1ece+chromium-150.0.7871.287_windows64_minimal`) into a `.cef/` folder in the
   repository root. It is not committed because of its size (about 400 MB). `.cargo/config.toml` points
   `CEF_PATH` at it.
2. **Ensure Ninja is on `PATH`** (if you are not in a Visual Studio Developer shell):

```powershell
$env:PATH = "C:\Program Files\Microsoft Visual Studio\2022\Community\Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja;$env:PATH"
```

3. **Build:**

```powershell
# Fast incremental dev build (opt-level 1 for workspace, opt-level 3 for deps)
cargo build -p arona_app

# Release-speed local iteration (-O3 + incremental CGUs, no ThinLTO)
cargo build --profile fast -p arona_app

# Full release build (ThinLTO + stripped, required before building the installer)
cargo build --release -p arona_app
```

4. **Test:**

```powershell
# UI crates + hygiene checks (icon registry, motion tokens, scaled text/greys)
cargo test -p arona_ui_kit -p arona_state -p arona_pages -p arona_ui --lib

# Full workspace test suite
cargo test --workspace
```

Test the workspace as a whole when testing `arona_engine`. Running `cargo test -p arona_engine` on its own changes the feature set and makes the CEF build step fail.

5. **Run:** `target\release\arona.exe` (or `target\debug\arona.exe`). `arona_app/build.rs` syncs `libcef.dll` and the other CEF runtime files next to the executable automatically.

`arona.exe --data-dir <folder>` runs with a separate profile and skips the single-instance check, which is
handy for trying a build next to an installed one. `arona.exe --smoke-test` starts and exits with a
live check. Links and files are passed after `--`: `arona.exe -- "https://example.com"`.

## Installer & Releases

Build the release binary first (`cargo build --release -p arona_app`), then package the self-extracting installer:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\installer\build-installer.ps1
```

This produces `dist\AronaSetup.exe`, a self-extracting installer that bundles `target\release\arona.exe`, the CEF
runtime files, locales, the first-run setup page, and a SHA-256 (`ARONASF2`) check of its own payload.

```powershell
# Install silently to %LOCALAPPDATA%\Programs\Arona
.\dist\AronaSetup.exe --silent
```

| Flag | Effect |
| --- | --- |
| `--silent` | No dialogs |
| `--no-desktop` | No desktop shortcut |
| `--install-dir <path>` | Install somewhere else |
| `--test` | Side-by-side test install: own data folder, no shortcuts, no registry entries |

A normal install goes to `%LOCALAPPDATA%\Programs\Arona` and registers the `arona://` protocol and the
browser capabilities (it does not change your default browser by itself).

**Publishing a release** (installers are >100 MB and cannot be committed to git). Build from a clean checkout at a
short path (for example `git worktree add --detach C:\rb <sha>` with `.cef` linked in), because deep paths break the
CEF C++ build and the installer refuses an exe that contains your user folder:

```powershell
scripts\build-release.ps1                                    # release exe + installer
scripts\release-update.ps1 -Version 0.2.1 -Tag v0.2.1        # update payload and signed latest.json
gh release create v0.2.1 dist\update\arona.exe.gz dist\update\latest.json dist\AronaSetup.exe `
    --repo Snowbirddd/arona --target <full sha> --latest
```

Bump the version in `Cargo.toml` and in `$AppVersion` in `installer/install.ps1` first. Installed copies read
`releases/latest/download/latest.json` to find updates.

## Your data

Everything the browser stores about you lives outside the repository, in `%LOCALAPPDATA%\arc-gpui`
(state, password vault, sync settings, cache, CEF profile). Nothing there belongs in version control, and
`.gitignore` keeps `target/`, `dist/`, `.cef/` and any state/vault files out of git.

## Android

The Android app (`android/`), its JNI bridge crate (`arona_ffi`) and the design notes were moved out of
`main` for now. They are all still on the `android` branch.

## Notes

- The installer is not code-signed, so Windows SmartScreen will warn when it is run.
- The workspace crates declare the MIT license in `Cargo.toml`; there is no separate `LICENSE` file yet.
