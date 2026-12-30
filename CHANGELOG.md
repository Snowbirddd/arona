# Changelog

## 0.5.1

### Ad Blocking
- **Closer to uBlock Origin:** About 97% of the rules in uBlock Origin's own filter lists now have an effect, up from about 60%.
- **Blocks in time:** Blocking scripts now start before a page's own scripts, also on the first visit to a site and in embedded video players.
- **More ads hidden:** Rules that find an ad by its text or by what is around it now work, for example "hide the box that says Sponsored". More than 30,000 hiding rules did nothing before.
- **Warning before unsafe pages:** Arona asks before it opens a page that a filter list blocks as a whole, mostly scams and malware. "Go back" is the default. Before, a clicked link still opened such pages.
- **YouTube:** Ads are also removed from the data for Shorts, playlists and YouTube's newer player.
- **Fewer detours:** Links that lead through a tracking site go straight to their destination where uBlock Origin's lists know how.

### Fixes
- A page that started loading could take the keyboard from the Command Bar, which then closed, or bring Arona's window to the front.
- The video keys (S, D, R, comma and period) only work while the mouse is over a video. Before, they also caught keys meant for the rest of the page.
- On some sites, a quotation mark in one filter rule stopped all blocking scripts of that site.

## 0.5.0

### New Features
- **Favorites layout:** New grid in Settings > Appearance that shows your favorites as in the sidebar. Drag icons to arrange them, and click a square to set how many favorites a row holds.
- **Zendia-Like style:** New browser style in Settings > Appearance, modelled on the sidebar of [Zendia](https://github.com/Planckify-Labs/zendia-desktop): folders on cards, a round address field, up to four favorites per row, and soft plates instead of accent outlines.
- **Video controls:** Point at a video to change its speed, step through it frame by frame, or save the current frame as a picture (where the site allows it). Keys: S slower, D faster, R switches between normal and your last speed, comma and period step one frame (YouTube keeps its own keys for that). On by default, can be turned off in Settings > General.
- **Volume per tab:** The mini player in the sidebar has a volume slider that only affects its own tab.
- **Copy and save pictures:** Right-click a picture to copy it or to save it as PNG, whatever format the site uses. Finished picture downloads have a Copy Image button, too.
- **Downloads by website:** New option in Settings > General that saves downloads into one folder per website. Off by default.

### Improvements
- **Picture-in-picture:** The video always fills the player, also while you resize it. Snapping the player to a screen edge or corner, or maximizing it, keeps the video's shape. When a site moves on to the next video, the player follows and keeps the width you chose.
- **Saved logins menu:** Opens directly below the login field it was called from, or above it when there is no room, instead of in the top right corner. Also with Ctrl+Shift+L.
- **Pop-out windows:** Ctrl+Shift+L and right-click menus in a popped-out tab now belong to that window, not the main one.
- **New Folder** is now also in the space's right-click menu, and you can drag a tab to the top of an empty list to pin it.

### Performance
- **Hidden pages rest:** Tabs you can't see and minimized windows are now really paused. Before, they kept drawing at full speed, and an animated page could take most of a processor core. Sound, downloads and picture-in-picture keep running. As in other browsers, sites notice when you leave their tab, so a few may pause their video.
- **Faster new sites:** Opening another site no longer has to wait for a new process, which was noticeable from about eight open sites.
- **Smoother switching:** Arona's window no longer waits for a loading page when you switch or resize tabs.
- **Faster YouTube:** Video pages are shown while they load instead of only once they are complete, and ad data that used to slip through is now removed.
- **Page access for other programs:** Input methods and similar tools made Arona describe every page in full, which could take longer than loading it. They now get the visible part. Screen readers still get everything; if you start one later, Arona asks for a restart. Can be changed in Settings > Performance.
- **Efficiency mode** only slows Arona down while you use another program, no longer while you use Arona itself.
- **Game mode** now also covers pages that open while a game is running.
- **Gemini switched off:** Chromium prepared every page for Gemini in the background, although Arona doesn't have it. Two checks that contacted Google at every start are off as well.

### Fixes
- Switching tabs quickly while a page was loading could leave a tab black.
- Efficiency mode also slowed down apps opened from a link, such as Discord or Zoom.
- Updated `adblock` to 0.14 and other packages.

## 0.4.8

### New Features
- **Site search:** Type a site's name in the Command Bar (YouTube, GitHub, Reddit, pixiv and more), press Tab, and search it directly.
- **Open a list of links:** Paste several links into the Command Bar to open each in its own tab.
- **Pin to folder:** Type `pin` and part of a folder's name in the Command Bar to move the current tab there, in any Space.
- **Open apps from links:** Sites can open their desktop app (for example Discord, Zoom or a sign-in that returns to an app). Arona asks first, and can remember the answer per site.
- **Title bar in Single toolbar:** New option in Settings > Appearance > Toolbar layout to always show the title bar. Off by default.
- **Mini Window from any app:** New option in Settings > General. Off by default.
- **Hold to delete:** Clearing all history or all saved logins now needs a one-second hold, so a double-click can't do it by accident.

### Animations & Motion
- **Motion everywhere:** Buttons, rows and selections ease on hover, press and change. Tabs, favorites, downloads and settings cards slide to their new place when something is added, moved or removed. Follows the animation speed setting, and "Off" is now fully instant.
- **Things fade out, too:** Closed tabs, filtered tabs, deleted entries and closing menus fade away instead of vanishing. Tooltips fade in and out.
- **Smooth scrolling:** The mouse wheel glides in the sidebar, Settings, History and all other lists.
- **Smoother Peek:** Expanding a Peek into a tab or Split View is one continuous movement that slows down into its final place, instead of growing past it and snapping back.
- **Sliding switches:** On/off settings are now switches instead of text buttons.
- **Download ring:** The download button fills a ring while downloading and shows a tick when done. It spins when a site doesn't say how big the file is, instead of showing a made-up amount.
- Copying shows a tick, and the highlight in Settings slides to the section you pick.

### Fixes
- Opening the Command Bar with Arona maximized on a second screen could close Arona.
- Toolbar buttons no longer cover the address field in narrow windows.
- New tabs that stay black are now noticed and redrawn. What was wrong is noted in `black-tabs.log` in Arona's data folder, without page addresses.

## 0.4.7

### New Features
- **Blocking levels:** Choose how strict the ad blocker is, for all sites or per site (shield icon). Light blocks trackers only, Standard leaves each site's own content alone so fewer sites break, Strict blocks as before and stays the default.
- **Transparent and Frosted Glass windows:** New window background options in Settings > Appearance, with adjustable opacity and frost. Off by default.
- **Unload inactive tabs:** New option in Settings > Performance. Off by default.

### Ad Blocking
- Ad and tracker lists are now built in as one "Arona Filters" set, always on, including HaGeZi Multi PRO and h1toru's list.
- More tracker and ad hosts are blocked out of the box (Quantcast, PostHog, RudderStack, Klaviyo, Dynamic Yield and others).
- Filter lists are checked for updates at every start; unchanged lists are not downloaded again.
- Ad blocking scripts and hiding rules now also apply inside embedded frames such as video players, and one video pre-roll ad source gets an empty reply.
- Pages opened right after start or after switching profiles now wait until the ad blocker is ready.
- Fixed YouTube ad stripping not applying to video pages.

### Fixes
- Pages that stayed black until clicked or resized now draw on their own.
- Fixed one site's Boost script running on the next site.
- Userscript files are no longer deleted when the saved workspace cannot be read.
- The updater only accepts full installers from Arona's own release page.
- VPN: connections that close during a name lookup are cleaned up.

### Performance
- Back and Forward restore pages from cache instead of reloading them.
- No more freeze at startup while ad-block rules rebuild.
- The loading spinner no longer redraws the window at full refresh rate; History and Downloads pages do less work.
- Closing a tab no longer pushes other pages out of memory.
- Userscript code is stored in separate files, so saving while browsing writes much less. A one-time backup is kept as `state.json.pre-script-files`.
- Lighter ad hiding and site tweaks on scrolling feeds.

## 0.4.6

### New Features
- **Userscripts in Boost Studio:** Scripts with a `==UserScript==` header now run with `@match`/`@include`, `@require`, `@resource`, `@grant`, `@connect` and the `GM_*` APIs. Script menu commands appear under **Script Actions**, and the name is taken from `@name` if left empty. Scripts without a header run as before.
- **Boost Studio is back:** Restored the entry points removed in 0.4.5.
- **Allow user scripts (Tampermonkey):** Added a button in Settings > Extensions, for the toggle Chromium does not show here.

### Fixes
- Userscript code box keeps a fixed height and scrolls inside, as do other multiline fields.
- Extension pages are served with a correct MIME type and charset, fixing Tampermonkey pages.
- Pages no longer stay black until clicked after loading or switching to them.
- The hover link preview hides when the cursor leaves the link or the page, or the window loses focus.

### Performance
- Skip slow generic cosmetic selectors (`:has(...)` and substring attribute matches) that caused heavy style recalculation.

### Removals & Cleanup
- **Removed tab auto-archive.** The stored setting is kept so older versions can still read the data.
- Removed dead code and unused dependencies across the workspace, plus `scripts/proof.py`, the sync design doc and the palette benchmark.

## 0.4.5

### New Features
- **Pop Out Tab:** Open a tab in its own picture-in-picture style window from the toolbar, sidebar or context menu. It stays in the sidebar list, and clicking it focuses the window.
- **Escape to close** Peek, extension popups, and pop-out windows.
- **YouTube Tweaks:** Loop video, hide the playlist panel, hide watermarks, and more.
- **Always on top:** New window toggle in Settings > General.

### Ad Blocking & Performance
- YouTube ad data is now stripped at the network level (player responses and initial page HTML).
- Updated `adblock` to 0.13.11 and added the uBlock Origin Unbreak list.
- Fixed a severe style-recalculation slowdown from cosmetic filter CSS.
- Cosmetic scans now run when the page is idle, keeping painting and input responsive.

### Removals
- Removed the Boost Studio entry points.

## 0.4.4

### New Features
- **Saved themes:** Save and delete named custom themes.
- **Backdrop color** for favorite tiles and address bar pills.
- **OLED font smoothing** toggle (grayscale text antialiasing).
- **Google Sans** added to the UI fonts.
- **Settings search** now scrolls to and highlights the chosen setting.
- The updater moved to a pinned card in Settings, with an optional changelog.

### Fixes & Engine
- Migrated to gpui-ce 0.3.0.
- Web pages now render above the app surface while the Command Bar and menus stay transparent.
- Hardened trimming of oversized cookies.

## 0.4.3

### Animations & Motion
- **Calmer motion:** Retuned every spring preset (Snappy, Sidebar, SpaceSwipe, SplitDivider, Toast, Reveal, Dot, Edge) and lengthened tween durations for a smoother, calmer feel. The Poured entrance is unchanged.
- **Pinned tiles glide into the rail:** Switching to or from the collapsed sidebar now morphs Favorites between the icon rail and the 3-column grid, tracking the animated header so there is no bounce.
- **Peek expand-to-tab:** The live page now grows with the Peek card into the full frame instead of appearing on the last frame.
- **Toolbar switch fix:** The sidebar header animation targets the real address pill height (32 px in Arc-Like), removing the bounce when switching toolbar modes.
- **Arc-like address bar:** Softer, centred address pill in both Multiple and Single toolbar layouts.

### Performance
- **Non-blocking settings saves:** Settings changes now use the async debounced writer instead of blocking the UI on disk.
- **Faster cold start:** The compiled ad-block engine is cached by filter-list fingerprint (path, mtime, size) instead of re-reading and hashing ~36 MB of lists.
- **Fewer allocations and wakeups:** Alloc-free tab filtering and element ids, de-duplicated title/URL/status events, init script shared as `Arc<str>`, early-outs in network handlers, favicon writes only when missing, async vault/sync saves, slower tooltip, cursor and VPN polling, cached refresh-rate lookups, and `mimalloc` as the global allocator.
- **Heavy pages:** Page bounds follow the sidebar slide every frame (no bounce when it opens or collapses); if a page is slow to resize the throttle returns automatically. New opt-in **GPU boost** (Settings > General, restart needed) enables GPU rasterization and zero-copy. HTTP disk cache raised to 512 MB and parallel downloading enabled.
- **Efficiency mode has a third state:** On / Off / Windows decides (clears the process power-throttling override).

### New Features
- **Mullvad VPN module (opt-in):** Local SOCKS5 gateway with city selection in the sidebar footer flyout. Off by default (Settings > General > VPN module, restart required) because an always-on local proxy caused click freezes.

### Fixes & Cleanup
- Saved `ui_style` values stay lenient; unknown values fall back to Default.

## 0.4.2

### New Features
- **Browser style presets (Settings > Appearance):** Added a **Browser style** picker with **Default** and **Arc-Like**. Arc-Like uses viewport corner rounding, an elevated active tab card, taller Favorites tiles, a roomier frame, and also switches the toolbar layout to Multiple toolbars. Styles are stored as a lenient `ui_style` setting that falls back to Default for unknown values.
- **Arc-style top bar:** Under Arc-Like the top bar is slimmer (`34 px` instead of `38 px`), drops its bottom border, and uses a smaller, fully rounded address pill with no outline until hovered.

### Removals & Cleanup
- **Favorites per row is always automatic:** Removed the Favorites per row setting, its sync field and setter; the Favorites grid is a fixed 3 columns. Old saved values are ignored.
- **No Zen-Like style:** The Zen-Like preset was dropped before release; any saved `zen` style loads as Default.

## 0.4.1

### Engine & Performance
- **Chromium 158 (CEF 158.0.7) Upgrade:** Upgraded the bundled Chromium engine from `150.0.14` to `158.0.7` (`chromium-158.0.8127.108`) with proprietary media codecs (H.264/AAC/MP3), removed obsolete CEF 150 DLLs (`libEGL.dll`, `libGLESv2.dll`, `dxil.dll`) from the runtime manifests, and added automatic stale-DLL cleanup on upgrade in `installer/install.ps1` and `crates/arona_app/build.rs`. *(Full `AronaSetup.exe` install required for this upgrade due to the new `libcef.dll` runtime.)*
- **Always-On Slim Chromium & Heavy-Site Tuning:** Made Slim Chromium engine mode unconditional (removing the Settings toggle), dropped `--optimize-for-size` from V8 `--js-flags`, and raised `--renderer-process-limit` from `4` to `8` so heavy JS sites stay responsive while keeping ~900 MB RAM savings.

### Removals & Cleanup
- **Removed Tab Sleeping & MHTML Snapshots:** Completely removed automatic and manual tab sleeping, dynamic `ram_tab_budget` eviction, MHTML snapshot caching, scroll-restore hooks, and their Settings/context-menu controls.
- **Dependency & Codebase Diet:** Removed 11 unused crate dependencies across `arona_ui`, `arona_state`, and `arona_pages`, cleaned up dead `slim_cef_mode` and `hibernation_excluded_hosts` state/sync fields, and replaced hand-rolled query percent-encoding with `url::form_urlencoded`.

## 0.4.0

### New Features
- **System Usage Sidebar Flyout:** Replaced the sidebar footer's Easels button with a live **System Usage** button (RAM, CPU, and GPU VRAM) that opens an Orbit-glass flyout popup on hover or click-to-pin (polling at `1 s` only while open).
- **Expanded Pixiv Tweaks Suite:** Added 12 new built-in toggles in Settings > Pixiv Tweaks across **Artworks & Downloads** (Shift+Click current-page download, grid thumbnail quick-download, auto-expand "See all", hover preview lightbox, artwork hotkeys `D`/`B`/`←`/`→`/`F`), **Browsing & Filtering** (throttled `★` bookmark count badges, hide AI works, blur R-18 until hover, direct `jump.php` link unwrapping), and **Declutter** (hide Premium upsells, promos, related works, comments).
- **Expand Peek to Tab Hotkey (`Ctrl+O`):** Added a rebindable `Expand Peek to Tab` shortcut (`Ctrl+O` by default) that works whether the Peek WebView or main window has focus.

### Fixes & Performance
- **Peek Closing & Expanding Animation:** Kept native CEF child HWNDs hidden while `closing_inline_peek` animates and kept the frosted backdrop opaque during close so the closing transition renders smoothly without being covered or flashing dark.
- **Ad Blocker Element Picker → Filter List:** Cleaned generated selectors for Tailwind/CSS-in-JS classes, normalized `www.` hosts, added `Enter` submit in the picker bar, persisted picked rules immediately, and listed picked rules for the active site directly inside the Shield popover with one-click removal.
- **Zero-thread-spawn CEF resize coalescing:** Replaced per-flush OS thread spawning (`std::thread::spawn` + `18 ms` sleep) in `cef_backend` with a single long-lived coalescing worker.
- **Minimized spring snap & unfocused polling backoff:** Snapped all springs (including theme color springs and rail-transition state) immediately on window minimize via `snap_all_springs()`, skipped Win32 cursor syscalls while unfocused (backing off auto-hide polling to `350 ms`), and paused Command Bar live-backdrop capture while inactive (`250 ms` backoff).
- **Downloads & background I/O:** Capped rendered download cards on `arona://downloads` to the newest `150` items, moved Zen import icon disk writes onto a background thread, and added an automatic startup sweep for orphaned `snapshots/*.mhtml` files.

## 0.3.5

### Animations & Motion
- **Smooth animations (monitor-adaptive):** Added a **Smooth animations** toggle in Settings > Appearance that queries the active monitor's refresh rate (`EnumDisplaySettingsW`) and steps motion springs at display cadence with `360 Hz` sub-stepping.
- **Peek, Sidebar & Folder Transitions:** Added Peek expand-to-tab (`1.0 -> 2.0`) and close (`1.0 -> 0.0`) animations with deferred backdrop cleanup, fixed Essentials upward jump when switching from Multiple Toolbars to Single Toolbar, added smooth Collapsed Sidebar cross-fade, fixed tab-switch animations when leaving Settings, and animated folder collapse/expand while keeping open tabs pinned smoothly at the top.

### UI, Resizing & Settings Polish
- **Inline Tab Renaming:** Added a compact `22 px` inline rename field matching tab row height and click-away dismissal on left/right click outside the field.
- **Faster WebView Resizing:** Added `16 ms` (`18 ms` trailing flush) CEF resize coalescing with `SWP_NOCOPYBITS` to eliminate resize lag and smear.
- **Settings Layout:** Added responsive compact top-pill navigation below `720 px` width, disabled/dimmed `Tab timeout` when `Sleep background tabs` is off, and raised collapsed-sidebar toasts above the rail footer.

## 0.3.4

### Memory & Tab Management
- **Dynamic live-tab budget & lower RAM usage:** Added RAM-aware live-tab capping (`ram_tab_budget`), CEF renderer process/JS memory tuning, periodic working-set trimming (`trim_working_sets`), favicon cache caps, and Peek backdrop release.
- **Sleep background tabs & scroll restore:** Added a **Sleep background tabs** On/Off toggle in Settings > Performance > Memory & tabs and preserved scroll position when restoring slept tabs.

## 0.3.3

### Features & Fixes
- **Pixiv Tweaks download panel:** Added a native Pixiv Tweaks panel to download original images from artwork pages (and ugoira as `.zip`) with a `pximg.net` `Referer` header fix in the engine.
- **Version reporting fix:** Fixed `APP_VERSION` reporting `0.3.2.1` instead of `0.3.3`.

## 0.3.2.1

- Fix missing Windows 11 taskbar icon when pinning Arona by stamping `System.AppUserModel.ID` (`dev.arona.browser`) onto Start Menu, Desktop, and Taskbar shortcuts and setting `PKEY_AppUserModel_*` relaunch properties on browser windows safely via `PROPVARIANT::from`.
- Register `HKCU\Software\Classes\AppUserModelId\dev.arona.browser` icon metadata during installation.
- Preserve custom window icon presets across taskbar relaunch properties and support 4-part `VERSIONINFO` quads (`0.3.2.1`) in the Windows executable metadata.

## 0.3.2

### Features
- **Scoped Command Bar & Session Snapshots:** Added `@tabs`, `@pins`, `@history`, and `@closed` filter chips inside the Command Bar (with 1-click/Enter restore for archived tabs), a collapsible **Recently closed** strip and virtualized `uniform_list` scrolling on `arona://history`, and `> Save Session Snapshot` / `> Restore Last Session Snapshot`.
- **Appearance, Accessibility & Sidebar Polish:** Added Windows OS reduced-motion baseline (`SPI_GETCLIENTAREAANIMATION`) with `System / Off / On` override, `Ctrl+Alt+Shift+0` emergency appearance reset, **Expand collapsed sidebar on hover** (`CollapsedSidebar` 52 px rail), and rich tab hover tooltips (`Sleeping` / `Playing audio` / `Muted` / `Zoom %`).
- **Ad Blocker Rule Tester & Regional Lists:** Added a Live URL Rule Tester card and automatic Windows locale regional list suggestion banner (e.g., `de-*` -> `EasyList Germany`) in Settings > Ad Blocker.

### Hardening, CEF & Build Tooling
- **Engine & Security:** Consolidated `VideoCaptureService` into the browser process under Slim CEF mode, enforced MV3 `web_accessible_resources` `matches` origin scoping, moved Windows Hello credential re-auth off the GPUI UI thread, and blocked bare public suffixes (e.g., `@@||co.uk^$document`) from document allowlists.
- **Cross-Compile & Release Tooling:** Added `llvm-rc` resource embedding fallback in `arona_app/build.rs`, `-Clean` support in `scripts/build-remote.ps1`, optional `-CertThumbprint` Authenticode signing for `arona.exe` in `installer/build-installer.ps1`, and self-hosted sync server docs in `crates/arona_sync_server/README.md`.

## 0.3.1

### Features
- **Multiple toolbars alignment & native titlebar:** full-width `38 px` Windows-native top bar across Multiple toolbars and Collapsed sidebar modes with far-left sidebar collapse/nav controls, true-centered `620 px` address bar aligned directly with the Command Bar axis, and flush top-aligned Favorites (preserving Single toolbar layout and height).
- **Floating hover link pill:** moved link hover previews out of the address bar into a click-through, DWM-rounded bottom-left overlay pill above the page.
- **Tab & keyboard power-user polish:** added inline sidebar tab filter (`Ctrl+Shift+A` + `Esc` to close), `Move Active Tab Up/Down` (`Ctrl+Shift+Up/Down`), `Jump to Playing Audio Tab` (`Alt+A`), toolbar layout toggle shortcuts (`Ctrl+Shift+B` Single/Multiple, `Alt+Shift+B` Single/Collapsed, `Ctrl+Alt+Shift+B` Multiple/Collapsed, `Ctrl+Alt+B` cycle), and tracking-stripped `Copy Link Address` in the page link context menu.
- **Collapsed sidebar folders:** pinned folders now appear directly in the `52 px` collapsed rail and can be expanded/collapsed in place.
- **Sync server 0.3.x parity:** synced workspace payloads now cover toolbar layout, shortcuts, appearance, filter subscriptions, site zoom, performance limits, and site control panels.

### Performance & CEF Slimming
- **Slim Chromium engine mode (on by default):** added `slim_cef_mode` in Settings > Performance (`--process-per-site`, `--renderer-process-limit=6`, `--js-flags=--optimize-for-size`, `--use-angle=d3d11`, `--disable-vulkan`), disabled unused Chromium ML/telemetry/stack-profiler overhead, capped disk/media caches (`128 MB` / `64 MB`), and pruned obsolete telemetry directories.
- **Asset & startup diet (`-79 MB` installed):** pruned default locales to `en-US.pak` (`48.52 MB -> 576 KB`), moved the `31 MB` WebGPU/SwiftShader stack to an optional manifest, stopped sequentially reading `libcef.dll` + `resources.pak` (`307 MB`) at startup, removed redundant Efficiency mode, and split monolithic CEF handlers into focused modules.

## 0.3.0

### Features
- **Hover link preview:** hovering links in web pages shows a non-occluded URL preview pill in the sidebar (or in the top address bar when the sidebar is collapsed / in Collapsed Sidebar rail mode).
- **Clean URL copy & tab power actions:** `Ctrl+Shift+C` automatically strips common tracking query parameters (`utm_*`, `fbclid`, `gclid`, `si`, etc.) with a `"Copied clean URL"` toast; added `Duplicate Active Tab` (`Ctrl+Shift+D`) and Command Bar actions `> Close Duplicate Tabs`, `> Sleep Inactive Tabs`, and `> Copy All Tab URLs`.
- **Paste & Go & Space dock scroll:** `Ctrl+Shift+V` in the Command Bar or New Tab search immediately navigates/searches clipboard contents; scroll wheel over the Space switcher (both full sidebar and 52 px rail) switches Spaces with 180 ms debounce.
- **Multiple toolbars address-bar icons:** lock and shield icons smoothly animate into the top address bar exclusively in **Multiple toolbars** mode and open Site Info / Ad Blocker popovers on click.
- **Downloads & Ad Blocker:** added download-interrupted failure toast alongside completion toasts, and added the **uBlock Origin – Privacy** one-click preset filter list.

## 0.2.6

### Features
- **Zen-style 3-mode Toolbar layout:** added a 3-card visual **Toolbar layout** picker in Settings > Appearance (**Single toolbar**, **Multiple toolbars**, **Collapsed sidebar** `52 px` icon-only vertical rail) with spring-animated transitions, top-aligned Favorites in Multiple toolbars, and rebindable hotkeys (`Ctrl+Shift+B` for Single <-> Multiple, `Ctrl+Alt+B` for Single -> Multiple -> Collapsed).
- **Non-YouTube video player ad blocking:** added uBlock Origin `$redirect=` video/player resources (`noop-1s.mp4`, `noop-0.1s.mp3`, `noopvast-2.0/3.0/4.0`, `noopvmap-1.0`, `google-ima.js`, `gpt.js`, `amazon-apstag.js`), `json-prune-fetch-response` / `json-prune-xhr-response` / `xml-prune` / `m3u8-prune` scriptlets, and a CORS-safe `200 OK` / `206 Partial Content` CEF redirect handler.
- **Ad-block engine rebuild:** split `adblock` into a two-layer Base + `<1 ms` Overlay engine (`~54 µs` user-rule/toggle rebuilds), added binary `.dat` snapshot caching (`~22×` faster cold filter-list load), conditional `ETag` / `If-Modified-Since` (`304`) list refreshes, `!#if`/`!#endif` conditionals, `$responseheader=` stripping, a native streaming `CefResponseFilter` for HLS `.m3u8` SSAI & VAST/VMAP XML pruning, and a **Live request log** card in Settings > Ad Blocker with 1-click Allow / Block host.
- **Dev build labeling:** dev/remote builds display `Version dev.` while release builds display the `Cargo.toml` version.

## 0.2.5

### Features
- **Collapsed folder open tabs:** minimized pinned folders keep open tabs (active, split, live WebView, or playing audio — including nested subfolders) visible underneath the folder row while hiding closed/sleeping ones.
- **Performance settings & CPU limits:** moved Performance into its own Settings category with configurable **Tab timeout** (`1m` / `5m` / `15m` / `30m` / `1h` / `Never`), **Core count limit** (`2` / `4` / `6` / `8` / `Unlimited`), and **CPU usage cap** (`25%` / `50%` / `75%` / `Unlimited`) enforced live across Arona and all CEF subprocesses via a Windows Job Object.
- **Clickable title bar:** clicking the top bar page title opens the address bar prefilled with the current URL.

### Performance
- **Startup & state persistence:** overlapped full ad-block engine compilation with GPUI/CEF startup (still applied before restored tabs load), coalesced debounced `state.json` saves into a single background writer thread, moved favicon disk writes off the UI thread, and fixed O(N²) password vault merge on launch.
- **CEF & ad blocking:** cut per-navigation `url_cosmetic_resources` calls from 4× to 1× via a per-tab document-start bundle cache, cached `builtin_resources()` in `OnceLock`, trimmed filter-list preprocessing allocations, deduplicated session-history snapshots to `is_loading == 0`, precomputed extension directory keys, and dropped the `views` mutex before Win32/CEF HWND calls.
- **UI, sidebar & backdrop:** backed off auto-hide cursor and Command Bar backdrop polling when idle, gated Game Mode polling/yield to state transitions, removed duplicate `sync_webview_bounds` and web-tab switch springs, resolved `active_theme` once per frame, skipped collapsed folder recursion and full download sorting in the sidebar footer, downsampled `DIBSection` directly with a separable 1D blur, and cached `TextField` line shaping.
- **Pages, Command Bar & network:** switched History, Privacy, Passwords, and Downloads filtering to zero-alloc ASCII search with partial sorting, capped empty and `>` Command Bar palette queries, cached default-browser registry and Settings theme checks, and reused a shared `WinHttpOpen` session for autocomplete.
- **In-page timers & release binary:** guarded YouTube and media probe timers on `!document.hidden`, enabled fat LTO, `codegen-units = 1`, and `panic = "abort"` for release builds, and aligned `parking_lot` to `0.12` (cutting `arona.exe` from ~29.6 MB to ~17.8 MB).

## 0.2.4

### Fixes
- **Ad blocking at launch:** the full filter-list engine is built before any tab loads again.
  Since 0.2.3, tabs restored at launch could load on an engine without the lists and stay
  unfiltered until reloaded.
- **Ad-block rebuilds:** a background rebuild whose settings changed while it ran now starts a
  fresh build instead of being dropped, and can no longer leave a later rebuild skipped.
- **Input lag on new tabs:** Arona only takes keyboard focus back from a web page when the page
  actually holds it, instead of on every new tab and text-field click.

### Ad blocking
- Requests that belong to no tab, such as those from service workers and shared workers, now go
  through the ad blocker. Blocks show in the recent-blocked list, not in a tab's counter.
- EasyList Germany is available as a filter list.

## 0.2.3

Security release. Fixes from a source audit of the whole workspace (sync and Android excluded).

### Security
- **Popup blocker:** the OAuth/checkout popup exemption matches the URL path only, not the query
  string, so an ad URL can no longer carry `?x=/sso` to dodge the blocker. Extension URLs
  (`arona-ext://`, `chrome-extension://`) are no longer exempt from it.
- **Popups:** extension URLs never get a native popup window; they open as tabs, where an extension
  page may only open its own extension's pages. Popups that are not recognised sign-in flows are
  titled "Arona — Popup from a website" instead of "Arona — Sign In".
- **Extensions:** web pages can only load files that an extension lists in
  `web_accessible_resources`; anything else under `arona-ext://` returns 404. This stops sites from
  reading extension files or detecting installed extensions. Extensions added before 0.2.3 must be
  re-added once to record their list.
- **Ad-block scriptlets:** `trusted-set-constant`, `cookie-remover` and `set-local-storage-item`
  only run from your own custom rules, never from subscribed filter lists.
- **Ad-block exceptions:** `@@||host$document` only applies when `document` is the only option and
  the host contains a dot, so scoped exceptions stay scoped.
- **Links and images:** the page context menu offers open, split, peek and save only for http(s)
  URLs (other schemes can only be copied); easel cards check the scheme before opening.
- **Autofill:** saved logins are never filled into forms that submit to `javascript:`. Address and
  card fill only touches fields that are on screen and not covered by another element.
- **Site matching:** same-site checks (password autofill, ad-block third-party detection) use the
  Public Suffix List instead of a hand-written list, so `evil.github.io` or `evil.myshopify.com`
  is no longer "the same site" as another tenant of that host.
- **Passwords:** showing or copying a password and exporting the vault to CSV ask Windows (Hello,
  PIN or password) to confirm it is you; one confirmation lasts 5 minutes. If Windows has no
  sign-in method set up, nothing is asked.
- **CSV export:** text fields that start with `=`, `+`, `-` or `@` get a leading `'` so a
  spreadsheet does not run them as formulas. The password column is left exact.
- **Element zapper:** page script can no longer overwrite the zapper's state flag to capture its
  nonce; the saved selector list is capped at 500.

### Changed
- Release builds no longer embed the build machine's repo path (two dev-only fallbacks for the
  first-run page and icons are now debug-only).
- New dependency: `psl` (already in the lockfile); `windows` gains the WinRT features used for the
  re-authentication prompt.

## 0.2.2
- Fix the New Tab Page search focus and border.

## 0.2.1
- Move the address bar into the title bar when the sidebar is hidden.

## 0.2.0
- Keep-open-tabs setting, footer icon spread, restart without PowerShell, panic log.
- First-run setup page without the video and the extra question.
- X download button finds posts and the action row without `data-testid`.
- Picture zoom toggle and settings search; Request Log removed.
- Crates split into `arona_ui_kit`, `arona_state`, `arona_pages` and a thin `arona_ui` shell.
