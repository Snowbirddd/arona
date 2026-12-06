# Arona Android Port — Architecture & Design Notes

## Goals
- Bring Arona's Spaces, Favorites, Pinned Folders, minimalist `#000000` AMOLED-ready UI, Adblock, Boosts, and self-hosted E2EE Sync to Android.
- **Maximize code reuse** with desktop Arona by sharing `arc_core` (domain model, adblock, boosts, URL/command ranking, and E2EE sync) via Rust FFI.
- Keep zero AI, zero telemetry, and a small, fast native mobile feel.

---

## 1. Architecture: Shared Rust Core + Native Kotlin / Jetpack Compose UI
Desktop Arona uses GPUI (`rake`), which targets desktop OSes (Windows/macOS/Linux) and does not provide an Android Activity/IME/touch backend. For Android, the cleanest architecture is:

- **Shared Rust Core (`crates/arc_core` + thin `crates/arona_ffi`)**:
  - Gate Windows-only modules (`windows` DPAPI in `password_vault.rs`, WinHttp in `extensions.rs`, desktop browser importers in `browser_import.rs`) behind `#[cfg(windows)]`.
  - Expose `arc_core` to Kotlin using **Mozilla UniFFI** (`uniffi`) compiled with `cargo-ndk` into `arm64-v8a` (and `x86_64` for emulators).
  - Keeps one source of truth for Spaces, Pinned Folders, Favorites, Themes, Adblock rules, Boost CSS/JS compilation, Autofill origin matching, and **self-hosted Docker E2EE Sync** (see `docs/self-hosted-sync-design.md`).
- **Native UI Layer (`android/` — Kotlin + Jetpack Compose)**:
  - Native 120Hz touch physics, predictive back gesture, edge-to-edge system bars, Android IME/clipboard/share-sheet intents, and true `#000000` AMOLED dark rendering.

---

## 2. Web Engine Options

| Engine | Pros | Trade-offs |
|---|---|---|
| **Option A: Android System `WebView` (`androidx.webkit`)** *(Recommended for v1)* | Tiny APK (~10–15 MB); automatic Chromium security updates via OS/Play Store; `shouldInterceptRequest` hooks directly into `arc_core` Adblock; `evaluateJavascript` + `WebMessagePort` supports Boosts & Autofill; multi-profile isolation via `WebViewCompat.setProfile` (WebKit 1.11+) | No Chrome WebExtensions API on Android System WebView |
| **Option B: Mozilla `GeckoView`** *(Optional v2 / flavor if mobile extensions are required)* | Full WebExtensions support on Android (uBlock Origin, Dark Reader, etc.); built-in tracking protection & container isolation | Larger APK (~70–90 MB per ABI); heavier maintenance and separate engine from desktop WebView2 |

**Recommendation**: Build v1 on `androidx.webkit` behind a clean Kotlin `WebEngine` interface (mirroring `crates/arc_engine::WebEngine`) so `GeckoView` can be plugged in later as a build flavor if mobile extensions become a priority.

---

## 3. Mobile UX Mapping (Thumb-First Arona)
- **Bottom Chrome & Immersive Reading**:
  - Sleek bottom URL pill (auto-hides smoothly on scroll, leaving true edge-to-edge content).
  - **Swipe left/right on the URL pill** to switch Spaces (with smooth background color transition).
  - **Tap URL pill** → Command Bar overlay (instant URL/search, open tabs, Favorites, history).
  - **Swipe up on URL pill (or tap tab switcher)** → Bottom sheet showing:
    - Favorites grid (respects synced `favorites_per_row` preference)
    - Pinned Folders accordion
    - Today tabs + `↓ Clear`
    - Bottom Space switcher dots & Settings button
- **Arona New Tab Page**: Native Compose screen with Arona icon, clock, search bar, Favorites tiles, and recent history.
- **Share-Sheet Peek**: Opening a link from another Android app launches a lightweight floating **Arona Peek** bottom sheet / overlay (promote to full tab with one tap).

---

## 4. Security, Password Vault & Android Autofill
- **Key Storage**: Replace Windows DPAPI with **Android Keystore** (hardware-backed AES-256-GCM key via `KeyStore` / EncryptedSharedPreferences) to protect the local Password Vault and the Sync Passphrase.
- **Biometric Unlock**: Optional `BiometricPrompt` (fingerprint/face) before revealing or autofilling credentials.
- **Autofill**:
  - In-browser autofill via `arc_core`'s origin-guarded candidate matcher + JS bridge.
  - Optional Android system `AutofillService` (v2) so Arona's synced vault can autofill in other Android apps too.

---

## 5. Sync with Desktop Arona
Uses the exact same **self-hosted `arona-sync` Docker container** (`docs/self-hosted-sync-design.md`) via the shared Rust sync client:
- Syncs `workspace` (Spaces, Pinned Folders, Favorites, Space Themes, Adblock rules, Boosts), `vault` (Passwords), and `history`.
- Background sync via `WorkManager` + foreground SSE listener while the app is active.
- Works seamlessly over LAN, Tailscale/WireGuard, or HTTPS reverse proxy.
- Supports **Send Tab** between Desktop ↔ Android via per-device `devices/<device_id>` snapshots.

---

## 6. Repo Layout & Phased Rollout

```text
arc-gpui/
├── crates/
│   ├── arc_core/          # Shared pure-Rust core (Windows bits cfg-gated)
│   ├── arona_ffi/         # Thin UniFFI bindings for Kotlin/Android
│   └── arona_sync_server/ # Self-hosted Docker sync server (optional)
├── android/               # Gradle + Kotlin + Jetpack Compose app
└── docs/
    ├── self-hosted-sync-design.md
    └── android-port-design.md
```

### Suggested Phases
1. **Phase 1 (Foundation)**: Gate Windows-only deps in `arc_core`, add `crates/arona_ffi` (UniFFI + `cargo-ndk`), build minimal Jetpack Compose + `WebView` shell with Spaces, Favorites, Pinned Folders, Today tabs, New Tab Page, and Adblock.
2. **Phase 2 (Sync & Vault)**: Wire shared E2EE Docker sync client + Android Keystore + Biometric-protected Password Vault + Boosts injection.
3. **Phase 3 (Polish & Power Features)**: Share-sheet Peek, Send Tab Desktop ↔ Android, Android `AutofillService`, and optional `GeckoView` flavor for mobile extensions.
