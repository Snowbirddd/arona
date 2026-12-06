# `arc-gpui` — Arc Browser Replacement in Rust + GPUI

A fast, zero-AI, zero-telemetry desktop browser built with **Rust** and **GPUI** (`gpui = "0.2.2"`) for spring-physics-driven motion, backed by an engine-agnostic `WebEngine` trait with a CEF (Chromium Embedded Framework) backend.

## Architecture

| Crate | Purpose |
| :--- | :--- |
| `crates/arc_motion` | Sub-stepped semi-implicit Euler spring physics (`Spring`, `ColorSpring`, `MotionClock`) and Arc-tuned motion presets. |
| `crates/arc_core` | Pure-Rust browser domain model: Spaces, Profiles, Favorites, Pinned Tabs & recursive Folders, Today + Auto-Archive, Split View layouts, Search Engines, Adblock & Cosmetic rules, Boosts & Element Zapper compiler, Userscripts, Command Bar fuzzy search, atomic JSON persistence. |
| `crates/arc_engine` | Engine-agnostic `WebEngine` trait + `WebEvent` bus and the CEF backend (`cef_backend.rs`, Alloy mode). |
| `crates/arc_ui` | Frameless GPUI window chrome, spring-animated Sidebar, Split View content frame, Find-in-Page bar, Boost/Shield/Theme/Library Drawer, Command Bar popup, Peek & Little Arc floating windows. |
| `crates/arc_app` | Windows binary entrypoint (`arc-gpui`) with `--smoke-test` live verification mode. |

## Arc Feature Parity Matrix (Zero AI)

| Feature | v0.1 MVP | v0.2+ Roadmap |
| :--- | :---: | :---: |
| Frameless Arc tinted bezel & dynamic Space themes (`ColorSpring`) | ✅ | — |
| Spring-animated collapsible Sidebar (`Ctrl+S`) + drag resize + left-edge reveal | ✅ | — |
| Spaces & Isolated Profiles (cookies/storage/search/archive policy per profile) | ✅ | — |
| Favorites grid (profile-scoped quick icons) | ✅ | — |
| Pinned Tabs (origin URL tracking + one-click reset, custom titles) & nested Folders (create, rename, drag-and-drop) | ✅ | — |
| Today Tabs + manual Clear sweep + configurable Auto-Archive (`12h`/`24h`/`7d`/`30d`/Never) | ✅ | — |
| Reopen Last Archived Tab (`Ctrl+Shift+T`) & Library Archive/History/Downloads | ✅ | — |
| Split View (2–4 panes, draggable ratio divider, swap panes, per-pane controls) | ✅ | — |
| Command Bar (`Ctrl+T` / `Ctrl+L` / `>` actions / `Shift+Enter` split / `Alt+Enter` peek) | ✅ | — |
| Arc Peek (`Shift+Click` links) & Little Arc (`Ctrl+Alt+N`) floating windows | ✅ | — |
| Boosts (live CSS, tints, font/scale/colour controls, Element Zapper, custom JS) + Userscripts | ✅ | — |
| Built-in Rust Adblocker (network filter + cosmetic CSS + per-site allowlist + EasyList-style subscriptions & file import) | ✅ | — |
| Mini Media Player (background audio indicator, mute, jump-to-tab) + detached PiP window & auto-PiP | ✅ | — |
| Zero AI / Zero Telemetry (sidebar/copilot/autofill server flags disabled) | ✅ | — |
| CEF backend (only engine) with Chrome Web Store extensions | ✅ | — |
| Self-hosted end-to-end encrypted sync (`arona_sync_server`) | ✅ | — |
| Tab menu: Duplicate, Close Others, Close Below; Print (`Ctrl+P`), Fullscreen (`F11`), Save Page As (HTML only) | ✅ | Full "web page, complete" save |
| History page (`Ctrl+H`, search, per-entry delete, clear all) & download pause/resume | ✅ | — |
| Import history, passwords & bookmarks (Chromium family, Firefox, Zen) | ✅ | — |
| Address & card autofill (encrypted vault, no CVV) + password generator | ✅ | — |
| Opt-in Command Bar search suggestions (off by default) | ✅ | — |
| Rebindable keyboard shortcuts, spell check with languages, "Make default browser" | ✅ | — |

## Milestone Checklist

- [x] Scaffold multi-crate workspace (`Cargo.toml`, `PLAN.md`, `.gitignore`) — tier: L2 — owner: antigravity — files: `Cargo.toml`, `PLAN.md`, `.gitignore` — done when: workspace manifests exist
- [x] Implement `arc_motion` spring physics engine — tier: L2 — owner: antigravity — files: `crates/arc_motion/Cargo.toml`, `crates/arc_motion/src/lib.rs` — done when: `cargo test -p arc_motion` passes
- [x] Implement `arc_core` data model, persistence, adblocker, boosts, and command bar — tier: L2 — owner: antigravity — files: `crates/arc_core/src/*.rs` — done when: `cargo test -p arc_core` passes
- [x] Implement `arc_engine` `WebEngine` trait and async `WebView2Engine` — tier: L3 — owner: antigravity — files: `crates/arc_engine/src/*.rs` — done when: `cargo check -p arc_engine` passes
- [x] Implement `arc_ui` GPUI chrome, spring motion loop, drawer, command bar, and peek windows — tier: L3 — owner: antigravity — files: `crates/arc_ui/src/*.rs` — done when: `cargo check -p arc_ui` passes
- [x] Implement `arc_app` binary and `--smoke-test` verification mode — tier: L2 — owner: antigravity — files: `crates/arc_app/src/main.rs` — done when: `cargo build --workspace` and `arc-gpui.exe --smoke-test` succeed
