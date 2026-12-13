# Changelog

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
