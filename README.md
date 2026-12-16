# Arona

Fully Vibecoded dont know coding for shit, beware. [Aronaring](https://youtu.be/i0MmYvlQfgE?si=BN0E8bTyovZY_ATm)

Audited with https://github.com/cloudflare/security-audit-skill

A fast, zero-AI, zero-telemetry, sidebar-first desktop browser for Windows. Written in Rust with
[GPUI](https://www.gpui.rs/) for the interface and spring-physics animation, and
[Chromium Embedded Framework (CEF)](https://bitbucket.org/chromiumembedded/cef) for web pages.

> Active development (**v0.4.0**). Primary target is Windows; an experimental Android client lives in `android/`, `crates/gpui_android`, and `crates/arona_android`.
>
> **Download:** grab `AronaSetup.exe` from the [latest release](https://github.com/Snowbirddd/arona/releases/latest). Installed copies update themselves.

## Features

- **Spaces and profiles**: separate colour themes, cookies and storage per profile; favorites, pinned tabs,
  nested folders (keeping open tabs pinned cleanly when collapsed), inline tab renaming, "Today" tabs with
  auto-archive, session snapshots, and Reopen Last Closed Tab.
- **Split view, Peek & Command Bar**: 2–4 pane split view, scoped Command Bar (`Ctrl+T` / `Ctrl+L` with
  `@tabs`, `@pins`, `@history`, `@closed` filters and `Ctrl+Shift+V` Paste & Go), in-window Peek popview
  (`Ctrl+O` to expand to a full tab), and Mini Window (`Ctrl+Alt+N`).
- **Built-in ad blocker**: network, video-ad, and cosmetic filtering, per-site pause, preset/regional/custom
  filter-list subscriptions, a Live Rule Tester, Element Picker (persists picked rules to your list and displays
  them right inside the Shield popover), and a request log. No extension needed.
- **Built-in site tweaks**: native control panels for **X** (hide ads/Grok/clutter + video & GIF downloader),
  **YouTube**, **Reddit**, and **Pixiv** (original-image & ugoira downloader with Shift+Click single-page mode,
  grid quick-download, auto-expand "See all", hover preview lightbox, artwork hotkeys, bookmark count badges,
  AI-work filter, R-18 blur, `jump.php` unwrapping, and declutter).
- **Boosts**: per-site CSS, colour tints, Element Zapper and user JavaScript, plus userscripts.
- **Passwords**: encrypted local vault (Windows DPAPI) with Windows Hello re-auth, autofill, password
  generator, and import from Chromium browsers, Firefox and Zen.
- **Media**: mini player in the sidebar for tabs playing in the background, picture-in-picture, auto-PiP, and
  `Alt+A` to jump to the playing audio tab.
- **Layout, motion & System Usage**: 3 toolbar layouts (Single Toolbar, Multiple Toolbars, and 52 px Collapsed
  Sidebar rail with optional hover-expand), floating hover link pill, monitor-adaptive **Smooth animations**
  (high-Hz display cadence), OS reduced-motion support, custom themes & presets, and a live **System Usage**
  (RAM, CPU, GPU VRAM) sidebar flyout.
- **Performance & memory**: Slim CEF mode (on by default), dynamic RAM-aware live-tab budget, Sleep background
  tabs with scroll-position restore, periodic working-set trimming, CPU limits, Game Mode, and coalesced
  WebView resizing.
- **Self-hosted sync**: end-to-end encrypted sync between your devices with your own server
  (`arona_sync_server`).
- **Extensions**: Chrome Web Store extensions through CEF.
- **Self-updating**: ed25519-signed small updates (`arona.exe.gz` + `latest.json`) from GitHub Releases,
  installed and restarted from inside the browser.
- **First-run setup** and a responsive Settings page.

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
| `crates/gpui_android`, `crates/arona_android`, `android/` | Experimental Android GPUI platform & WebView client |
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
scripts\release-update.ps1 -Version 0.4.0 -Tag v0.4.0        # update payload and signed latest.json
gh release create v0.4.0 dist\update\arona.exe.gz dist\update\latest.json dist\AronaSetup.exe `
    --repo Snowbirddd/arona --target <full sha> --latest
```

Bump the version in `Cargo.toml`, `APP_VERSION` in `crates/arona_core/src/updater.rs`, and `$AppVersion` in
`installer/install.ps1` first. Installed copies read `releases/latest/download/latest.json` to find updates.

## Your data

Everything the browser stores about you lives outside the repository, in `%LOCALAPPDATA%\arc-gpui`
(state, password vault, sync settings, cache, CEF profile). Nothing there belongs in version control, and
`.gitignore` keeps `target/`, `dist/`, `.cef/` and any state/vault files out of git.

## Android

An experimental Android port lives in `android/`, `crates/gpui_android`, and `crates/arona_android` (using
Android System WebView + JNI bridge). Windows remains the primary supported platform.

## Notes

- The installer is not code-signed, so Windows SmartScreen will warn when it is run.
- The workspace crates declare the MIT license in `Cargo.toml`; there is no separate `LICENSE` file yet.
