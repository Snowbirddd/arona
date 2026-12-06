# Arona

Fully Vibecoded dont know coding for shit, beware. [Aronaring](https://youtu.be/i0MmYvlQfgE?si=BN0E8bTyovZY_ATm)

A fast, zero-AI, zero-telemetry, sidebar-first desktop browser for Windows. Written in Rust with
[GPUI](https://www.gpui.rs/) for the interface and spring-physics animation, and
[Chromium Embedded Framework (CEF)](https://bitbucket.org/chromiumembedded/cef) for web pages.

> Work in progress (v0.1). Windows only. The Android client is parked on the `android` branch.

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
- **First-run setup** and a reorganised Settings page.

No AI features, no telemetry, and Chromium's background services are switched off.

## Repository layout

| Path | What it is |
| --- | --- |
| `crates/arona_motion` | Spring physics and motion presets |
| `crates/arona_core` | Browser model, ad blocking, boosts, vault, sync, import, persistence |
| `crates/arona_engine` | `WebEngine` trait and the CEF backend |
| `crates/arona_ui` | GPUI window, sidebar, settings, popups |
| `crates/arona_app` | The `arona` executable and bundled assets (icon, first-run setup page) |
| `crates/arona_sync_server` | Self-hosted sync server |
| `installer/` | Self-extracting Windows installer scripts |
| `docs/`, `PLAN.md` | Design notes and the feature plan |

## Building (Windows)

You need a recent stable Rust toolchain (edition 2024), the MSVC build tools, and CMake plus Ninja on your `PATH` (the CEF wrapper is built with them; Visual
Studio's C++ CMake tools include both).

1. **CEF runtime.** Put the CEF **150.0.14** Windows 64-bit *minimal* distribution
   (`cef_binary_150.0.14+gabc1ece+chromium-150.0.7871.287_windows64_minimal`) into a `.cef/` folder in the
   repository root. It is not committed because of its size (about 400 MB). `.cargo/config.toml` points
   `CEF_PATH` at it.
2. Build and test:

```powershell
cargo build --release -p arona_app
```

```powershell
cargo test --workspace
```

Test the workspace as a whole. Running `cargo test -p arona_engine` on its own changes the feature set and
makes the CEF build step fail.

3. Run `target\release\arona.exe`. `libcef.dll` and the other CEF files need to be next to the executable.

`arona.exe --data-dir <folder>` runs with a separate profile and skips the single-instance check, which is
handy for trying a build next to an installed one. `arona.exe --smoke-test` starts and exits with a
live check. Links and files are passed after `--`: `arona.exe -- "https://example.com"`.

## Installer

```powershell
.\installer\build-installer.ps1
```

This produces `dist\AronaSetup.exe`, a self-extracting installer that bundles the executable, the CEF
files, the first-run setup page and a SHA-256 check of its own payload.

| Flag | Effect |
| --- | --- |
| `--silent` | No dialogs |
| `--no-desktop` | No desktop shortcut |
| `--install-dir <path>` | Install somewhere else |
| `--test` | Side-by-side test install: own data folder, no shortcuts, no registry entries |

A normal install goes to `%LOCALAPPDATA%\Programs\Arona` and registers the `arona://` protocol and the
browser capabilities (it does not change your default browser by itself).

## Your data

Everything the browser stores about you lives outside the repository, in `%LOCALAPPDATA%\arona`
(state, password vault, sync settings, cache, CEF profile). Nothing there belongs in version control, and
`.gitignore` keeps `target/`, `dist/`, `.cef/` and any state/vault files out of git.

## Android

The Android app (`android/`), its JNI bridge crate (`arona_ffi`) and the design notes were moved out of
`main` for now. They are all still on the `android` branch.

## Notes

- `crates/arona_app/assets/setup/setup-bg.webm` is the background clip for the first-run setup. It is a
  placeholder: replace it with a video you have the rights to before distributing builds.
- The installer is not code-signed, so Windows SmartScreen will warn when it is run.
- The workspace crates declare the MIT license in `Cargo.toml`; there is no separate `LICENSE` file yet.
