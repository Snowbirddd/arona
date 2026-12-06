# Arona — plan

A fast, zero-AI, zero-telemetry, sidebar-first desktop browser for Windows, built with **Rust** and **GPUI** (`gpui = "0.2.2"`) for spring-physics-driven motion, backed by an engine-agnostic `WebEngine` trait with a CEF (Chromium Embedded Framework) backend. (The local project folder is still called `arc-gpui`.)

## Architecture

| Crate | Purpose |
| :--- | :--- |
| `crates/arc_motion` | Sub-stepped semi-implicit Euler spring physics (`Spring`, `ColorSpring`, `MotionClock`) and tuned motion presets. |
| `crates/arc_core` | Pure-Rust browser domain model: Spaces, Profiles, Favorites, Pinned Tabs & recursive Folders, Today + Auto-Archive, Split View layouts, Search Engines, Adblock & Cosmetic rules, Boosts & Element Zapper compiler, Userscripts, Command Bar fuzzy search, password vault, sync client, importers, atomic JSON persistence. |
| `crates/arc_engine` | Engine-agnostic `WebEngine` trait + `WebEvent` bus and the CEF backend (`cef_backend/`, Alloy mode). |
| `crates/arc_ui` | Frameless GPUI window chrome, spring-animated Sidebar, Split View content frame, Find-in-Page bar, Boost/Shield/Theme/Library Drawer, Command Bar popup, Peek & Mini Window floating windows, PiP window, Settings pages. |
| `crates/arc_app` | Windows binary entrypoint (`arona.exe`) with `--smoke-test` live verification mode, plus the first-run setup page. |
| `crates/arona_sync_server` | Self-hosted zero-knowledge end-to-end encrypted sync server. |

The `arc_*` crate names are a leftover from the project's first name; renaming them is on the v0.2 list.

## Feature Matrix (Zero AI)

| Feature | Status |
| :--- | :---: |
| Frameless tinted bezel & dynamic Space themes (`ColorSpring`) | ✅ |
| Spring-animated collapsible Sidebar (`Ctrl+S`) + drag resize + left-edge reveal | ✅ |
| Spaces & Isolated Profiles (cookies/storage/search/archive policy per profile) | ✅ |
| Favorites grid (profile-scoped quick icons) | ✅ |
| Pinned Tabs (origin URL tracking + one-click reset, custom titles) & nested Folders (create, rename, drag-and-drop) | ✅ |
| Today Tabs + manual Clear sweep + configurable Auto-Archive (`12h`/`24h`/`7d`/`30d`/Never) | ✅ |
| Reopen Last Archived Tab (`Ctrl+Shift+T`) & Library Archive/History/Downloads | ✅ |
| Split View (2–4 panes, draggable ratio divider, swap panes, per-pane controls) | ✅ |
| Command Bar (`Ctrl+T` / `Ctrl+L` / `>` actions / `Shift+Enter` split / `Alt+Enter` peek) | ✅ |
| Peek (`Shift+Click` links) & Mini Window (`Ctrl+Alt+N`) floating windows | ✅ |
| Boosts (live CSS, tints, font/scale/colour controls, Element Zapper, custom JS) + Userscripts | ✅ |
| Built-in Rust Adblocker (network filter + cosmetic CSS + per-site allowlist + filter-list subscriptions & file import + request log) | ✅ |
| Mini Media Player in the sidebar (shows only for a tab playing in the background) + detached PiP window & auto-PiP (aspect-locked resize, remembers position) | ✅ |
| Zero AI / Zero Telemetry (sidebar/copilot/autofill server flags disabled) | ✅ |
| CEF backend (only engine) with Chrome Web Store extensions | ✅ |
| Self-hosted end-to-end encrypted sync (`arona_sync_server`), pairing needs a confirmation in Settings | ✅ |
| Tab menu: Duplicate, Close Others, Close Below; Print (`Ctrl+P`), Fullscreen (`F11`), Save Page As (HTML only) | ✅ (full "web page, complete" save is open) |
| History page (`Ctrl+H`, search, per-entry delete, clear all) & download pause/resume | ✅ |
| Import history, passwords & bookmarks (Chromium family, Firefox, Zen) | ✅ |
| Address & card autofill (encrypted vault, no CVV) + password generator | ✅ |
| Opt-in Command Bar search suggestions (off by default) | ✅ |
| Rebindable keyboard shortcuts, spell check with languages, "Make default browser" | ✅ |
| First-run setup (search, theme, ad blocker, browsing options, import) | ✅ |
| Settings page rework: every page (navigation, General, Appearance, Passwords, Profiles, Shortcuts, Extensions, YouTube/X tweaks, History & Privacy, Ad Blocker, Sync, Import) | ✅ |

## v0.2 — plan

**Goal:** finish the Settings rework so every page reads and looks the same, and clean up the project's naming and docs. No new browser features are planned.

**Decisions so far (owner, 2026-12-06):**
- Hand-testing of the recent changes (security fixes, Settings, tooltips, PiP, first-run setup) was reported as working.
- Android is on ice. It stays available on the `android` branch until the owner wants to continue.
- The deferred security items below are acceptable for now.
- Release work (updater, signing, CI) comes later.
- 2026-12-06: the Passwords, Profiles, Shortcuts, Extensions, YouTube/X, Sync-label and History/Downloads scroll items are built and tested. The owner still has to look at them in the app (the "done when" for each). The crate rename is waiting for a clean working tree.

### In scope

- [x] Rework the Passwords page: plain wording, grouped cards, same layout as the finished pages, no behaviour change — tier: L2 — owner: unassigned — files: `crates/arc_ui/src/settings_page/passwords.rs` — done when: it builds, tests pass, and the owner has looked at it
- [x] Rework Profiles & Spaces, Keyboard Shortcuts and Extensions pages — tier: L3 — owner: unassigned — files: `crates/arc_ui/src/settings_page/extensions.rs` (about 1,400 lines; may be split into one file per page) — done when: same as above, and every control still works
- [x] Rework the YouTube Tweaks and X (Twitter) Tweaks pages — tier: L2 — owner: unassigned — files: `crates/arc_ui/src/settings_page/control_panels.rs` — done when: same as above
- [x] Settings polish: make the left-rail names match the page titles ("Request Log", "Import Browser Data"), label the three sync text fields, and replace the Sync page's "Set up your phone" card (it points at the Android app that is on ice) — tier: L2 — owner: unassigned — files: `crates/arc_ui/src/settings_page/{mod,privacy}.rs`, `crates/arc_ui/src/state/mod.rs` — done when: nothing in Settings mentions an Android app
- [x] Apply the Settings scroll layout (scroller as a column, content centred inside) to the History and Downloads pages if it is confirmed to fix them — tier: L1 — owner: unassigned — files: `crates/arc_ui/src/history_page.rs`, `crates/arc_ui/src/downloads_page.rs` — done when: both pages scroll with long content
- [ ] Rename the crates `arc_*` to `arona_*` (folders, package names, imports, installer scripts, README, this plan) — tier: L3 — owner: unassigned — files: whole workspace — done when: `cargo test --workspace` passes, the installer builds, no `arc_` crate name is left. Do this when the working tree has no unfinished work, because it touches almost every file
- [ ] Keep `README.md` and this plan current after the changes above — tier: L1 — owner: unassigned — done when: both match the code

### Nice to have (only if time allows)

- Full "web page, complete" save (the one roadmap item from v0.1)
- Settings search box, and an Advanced fold for technical options
- PiP: keep a hand-made window size when the video's aspect ratio changes mid-playback; if stutter returns, try moving Chromium's `CalculateNativeWinOcclusion` feature to the disabled list
- Ad blocker: the two items deferred from the review (generic cosmetic CSS built per page, and rule text kept in memory for the request log)

### Parked (decided: later)

**Release pipeline.** Not part of v0.2 work; the owner will schedule it.
- Finish the auto-updater (in the working tree, not committed: `arc_core::updater`, `arc_core/build.rs`, `scripts/update-cef.ps1`, `scripts/check-updates.ps1`, installer changes) and sign what it downloads
- Code-sign the installer (SmartScreen currently warns)
- Add CI (build and test on GitHub), a changelog and a `LICENSE` file
- Bump the version from 0.1.0 when a release is cut
- `cef.lock.json` names a `patches/cef-wrapper` folder that does not exist yet

**Security items deferred from the audit.** Fine for personal use; revisit before builds go to anyone else.
- OS sandbox for CEF processes (needs `cef_sandbox` and a different runtime layout)
- Verify Chrome extension (CRX) signatures and show an install permission prompt
- Scope extensions per profile; enforce `web_accessible_resources` for `arona-ext://`
- Key site permissions by profile and full origin (scheme, host, port)
- Wipe passwords from memory after use; owner-only permissions on token and state files
- Draw the saved-logins menu next to the field; use a real public-suffix list for login matching

**Before sharing builds with anyone else.** Replace or get rights for the bundled setup video, reconsider the name of the joke mode, and note that the exe may contain build paths with the Windows username.

### On ice

**Android** (`android/`, the `arona_ffi` JNI crate and `docs/android-port-design.md`). Moved off `main` on 2026-12-06; everything is on the `android` branch. To resume: merge that branch back, re-add `crates/arona_ffi` to the workspace, rebuild the `.so` libraries, and bring the Sync page's phone setup card back.

## v0.1 milestones (done)

- [x] Scaffold multi-crate workspace (`Cargo.toml`, `PLAN.md`, `.gitignore`) — tier: L2 — owner: antigravity — files: `Cargo.toml`, `PLAN.md`, `.gitignore` — done when: workspace manifests exist
- [x] Implement `arc_motion` spring physics engine — tier: L2 — owner: antigravity — files: `crates/arc_motion/Cargo.toml`, `crates/arc_motion/src/lib.rs` — done when: `cargo test -p arc_motion` passes
- [x] Implement `arc_core` data model, persistence, adblocker, boosts, and command bar — tier: L2 — owner: antigravity — files: `crates/arc_core/src/*.rs` — done when: `cargo test -p arc_core` passes
- [x] Implement `arc_engine` `WebEngine` trait and the CEF backend — tier: L3 — owner: antigravity — files: `crates/arc_engine/src/*.rs` — done when: `cargo check -p arc_engine` passes
- [x] Implement `arc_ui` GPUI chrome, spring motion loop, drawer, command bar, and peek windows — tier: L3 — owner: antigravity — files: `crates/arc_ui/src/*.rs` — done when: `cargo check -p arc_ui` passes
- [x] Implement `arc_app` binary and `--smoke-test` verification mode — tier: L2 — owner: antigravity — files: `crates/arc_app/src/main.rs` — done when: `cargo build --workspace` and `arona.exe --smoke-test` succeed
