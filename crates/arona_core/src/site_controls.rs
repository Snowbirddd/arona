//! Native built-in Control Panels for X (Twitter), YouTube, and Adblock/YouTube Ad-Blocking.
//!
//! Replaces third-party MV3 extensions (`Control Panel for Twitter`, `Control Panel for YouTube`,
//! and AdGuard's YouTube/cosmetic helpers) with persisted, zero-overhead CSS + lightweight DOM
//! observers injected only on matching hosts.

use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

/// How much the ad blocker blocks, for every site or for one site. Ordered weakest first.
/// "Off" for a site is the allowlist.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockLevel {
    /// Trackers only: ads load and nothing is hidden.
    Light,
    /// Ads and trackers, but never the page's own (same-site) requests, so fewer sites break.
    Standard,
    /// Ads and trackers, including same-site requests.
    #[default]
    Strict,
}

impl BlockLevel {
    pub const ALL: [Self; 3] = [Self::Light, Self::Standard, Self::Strict];

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Standard => "Standard",
            Self::Strict => "Strict",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Light => "Blocks trackers only. Ads are shown.",
            Self::Standard => {
                "Blocks ads and trackers, but leaves each site's own content alone. Fewer sites break."
            }
            Self::Strict => "Blocks the most, including ads a site serves itself. Some sites may break.",
        }
    }
}

/// Extra AdGuard-grade adblock controls beyond the per-profile `adblock_enabled` switch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdblockExtraSettings {
    /// Inject compiled cosmetic CSS hiding rules from enabled filter lists and custom rules.
    #[serde(default = "default_true")]
    pub cosmetic_filtering: bool,
    /// Block ad/tracker popup windows automatically.
    #[serde(default = "default_true")]
    pub block_popups: bool,
    /// Native YouTube ad-skipper and ad-slot hider (replaces AdGuard MV3 on YouTube).
    #[serde(default = "default_true")]
    pub youtube_ad_blocking: bool,
    /// Blocking level for sites without an entry in `site_levels`.
    #[serde(default)]
    pub level: BlockLevel,
    /// Per-site level by host (no `www.`); also applies to subdomains.
    #[serde(default)]
    pub site_levels: std::collections::BTreeMap<String, BlockLevel>,
    /// CEF profile names (`Profile::webview_profile`) whose external adblock extensions
    /// (e.g. AdGuard MV3, uBO) were already disabled once when Arona's built-in blocker took
    /// over, so manual re-enables are never fought.
    #[serde(default)]
    pub disabled_external_adblockers_profiles: Vec<String>,
}

impl Default for AdblockExtraSettings {
    fn default() -> Self {
        Self {
            cosmetic_filtering: true,
            block_popups: true,
            youtube_ad_blocking: true,
            level: BlockLevel::default(),
            site_levels: Default::default(),
            disabled_external_adblockers_profiles: Vec::new(),
        }
    }
}

fn site_level_key(host: &str) -> String {
    let lower = host.trim().to_ascii_lowercase();
    lower.strip_prefix("www.").unwrap_or(&lower).to_owned()
}

/// The closest entry for `host` or a parent domain, else the global `level`.
pub(crate) fn level_for_host(
    level: BlockLevel,
    site_levels: &std::collections::BTreeMap<String, BlockLevel>,
    host: &str,
) -> BlockLevel {
    let mut rest = if site_levels.is_empty() { None } else { Some(host) };
    while let Some(h) = rest {
        if let Some(level) = site_levels.get(h) {
            return *level;
        }
        rest = h.split_once('.').map(|(_, parent)| parent);
    }
    level
}

impl AdblockExtraSettings {
    /// Whether any site uses [`BlockLevel::Light`], which needs its own trackers-only engine.
    pub fn uses_light(&self) -> bool {
        self.level == BlockLevel::Light || self.site_levels.values().any(|l| *l == BlockLevel::Light)
    }

    /// Blocking level for pages on `host`.
    pub fn level_for(&self, host: &str) -> BlockLevel {
        level_for_host(self.level, &self.site_levels, &site_level_key(host))
    }

    /// Sets the level for `host`, without storing an entry when it already applies.
    pub fn set_site_level(&mut self, host: &str, level: BlockLevel) {
        let key = site_level_key(host);
        self.site_levels.remove(&key);
        if !key.is_empty() && level_for_host(self.level, &self.site_levels, &key) != level {
            self.site_levels.insert(key, level);
        }
    }
}

/// Returns `true` if an installed Chromium extension is a known external adblocker that
/// overlaps with Arona's built-in Brave/uBO engine.
pub fn is_external_adblocker_extension(name: &str, runtime_id: &str) -> bool {
    const KNOWN_IDS: &[&str] = &[
        "bgnkhhnnamicmpeenaelnjfhikgbkllg", // AdGuard AdBlocker MV3
        "cjpalhdlnbpafiamejdnhcphjbkeiagm", // uBlock Origin
        "ddkjiahejlhfcafbddmgiahcphecmpfh", // uBlock Origin Lite
        "cfhdojbkjhnklbpkdaibdccddilifddb", // Adblock Plus
        "gighmmpiobklfepjocnamgkkbiglidom", // AdBlock
    ];
    let id_lower = runtime_id.trim().to_ascii_lowercase();
    if KNOWN_IDS.contains(&id_lower.as_str()) {
        return true;
    }
    let name_lower = name.trim().to_ascii_lowercase();
    name_lower.contains("adguard")
        || name_lower.contains("ublock")
        || name_lower.contains("adblock")
}

/// Built-in Control Panel for X (Twitter) settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XControlPanelSettings {
    #[serde(default)]
    pub enabled: bool,
    // Timeline & Feeds
    #[serde(default = "default_true")]
    pub default_to_following: bool,
    #[serde(default = "default_true")]
    pub hide_for_you_timeline: bool,
    #[serde(default = "default_true")]
    pub hide_promoted_tweets: bool,
    #[serde(default = "default_true")]
    pub hide_who_to_follow: bool,
    #[serde(default = "default_true")]
    pub hide_grok: bool,
    #[serde(default = "default_true")]
    pub hide_premium_upsells: bool,
    // Sidebar & Navigation
    #[serde(default = "default_true")]
    pub hide_sidebar_content: bool,
    #[serde(default)]
    pub hide_explore_nav: bool,
    #[serde(default)]
    pub hide_communities_nav: bool,
    #[serde(default = "default_true")]
    pub hide_chat_drawer: bool,
    // Posts & Media
    #[serde(default = "default_true")]
    pub hide_views: bool,
    #[serde(default)]
    pub hide_metrics: bool,
    #[serde(default = "default_true")]
    pub disable_video_looping: bool,
    #[serde(default)]
    pub full_width_content: bool,
    #[serde(default = "default_true")]
    pub clean_tweet_links: bool,
    /// Adds a download button to posts that contain a video or GIF.
    #[serde(default = "default_true")]
    pub download_media: bool,
}

impl Default for XControlPanelSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            default_to_following: true,
            hide_for_you_timeline: true,
            hide_promoted_tweets: true,
            hide_who_to_follow: true,
            hide_grok: true,
            hide_premium_upsells: true,
            hide_sidebar_content: true,
            hide_explore_nav: false,
            hide_communities_nav: false,
            hide_chat_drawer: true,
            hide_views: true,
            hide_metrics: false,
            disable_video_looping: true,
            full_width_content: false,
            clean_tweet_links: true,
            download_media: true,
        }
    }
}

/// Built-in Control Panel for YouTube settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YouTubeControlPanelSettings {
    #[serde(default)]
    pub enabled: bool,
    // Feed & Discovery
    #[serde(default = "default_true")]
    pub hide_shorts: bool,
    #[serde(default)]
    pub hide_home_feed: bool,
    #[serde(default)]
    pub hide_related_videos: bool,
    #[serde(default = "default_true")]
    pub hide_mixes: bool,
    #[serde(default = "default_true")]
    pub hide_playables: bool,
    #[serde(default = "default_true")]
    pub hide_merch_and_promotions: bool,
    // Watch Page & Player
    #[serde(default = "default_true")]
    pub disable_autoplay: bool,
    #[serde(default)]
    pub hide_comments: bool,
    #[serde(default)]
    pub hide_live_chat: bool,
    #[serde(default = "default_true")]
    pub hide_end_cards: bool,
    #[serde(default)]
    pub theater_mode_default: bool,
    #[serde(default = "default_true")]
    pub hide_ai_summaries: bool,
    #[serde(default)]
    pub hide_watermark: bool,
    #[serde(default)]
    pub loop_video: bool,
    #[serde(default)]
    pub hide_playlist_panel: bool,
    // Browsing & Sharing
    #[serde(default = "default_true")]
    pub clean_share_links: bool,
    // Appearance
    #[serde(default)]
    pub oled_mode: bool,
}

impl Default for YouTubeControlPanelSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            hide_shorts: true,
            hide_home_feed: false,
            hide_related_videos: false,
            hide_mixes: true,
            hide_playables: true,
            hide_merch_and_promotions: true,
            disable_autoplay: true,
            hide_comments: false,
            hide_live_chat: false,
            hide_end_cards: true,
            theater_mode_default: false,
            hide_ai_summaries: true,
            hide_watermark: false,
            loop_video: false,
            hide_playlist_panel: false,
            clean_share_links: true,
            oled_mode: false,
        }
    }
}

/// Built-in Control Panel for Reddit settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RedditControlPanelSettings {
    pub enabled: bool,
    // Feed
    pub hide_ads: bool,
    pub hide_recommendations: bool,
    pub hide_trending: bool,
    pub hide_ai_answers: bool,
    // Layout
    pub hide_right_sidebar: bool,
    pub hide_left_sidebar: bool,
    pub wide_feed: bool,
    pub hide_chat: bool,
    pub hide_promos: bool,
    // Browsing
    pub dismiss_app_popups: bool,
    pub disable_autoplay: bool,
    pub hide_counts: bool,
    pub clean_links: bool,
    pub use_old_reddit: bool,
}

impl Default for RedditControlPanelSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            hide_ads: true,
            hide_recommendations: true,
            hide_trending: true,
            hide_ai_answers: true,
            hide_right_sidebar: false,
            hide_left_sidebar: false,
            wide_feed: false,
            hide_chat: false,
            hide_promos: true,
            dismiss_app_popups: true,
            disable_autoplay: true,
            hide_counts: false,
            clean_links: true,
            use_old_reddit: false,
        }
    }
}

/// Built-in Pixiv tweaks (downloads, browsing helpers, declutter).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PixivControlPanelSettings {
    pub enabled: bool,
    pub download_button: bool,
    pub grid_download_button: bool,
    pub auto_expand_manga: bool,
    pub hover_preview: bool,
    pub keyboard_shortcuts: bool,
    pub bookmark_badges: bool,
    pub hide_ai_works: bool,
    pub blur_nsfw: bool,
    pub unwrap_jump_links: bool,
    pub hide_premium_upsells: bool,
    pub hide_promos: bool,
    pub hide_related_works: bool,
    pub hide_comments: bool,
}

impl Default for PixivControlPanelSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            download_button: true,
            grid_download_button: true,
            auto_expand_manga: true,
            hover_preview: false,
            keyboard_shortcuts: true,
            bookmark_badges: true,
            hide_ai_works: false,
            blur_nsfw: false,
            unwrap_jump_links: true,
            hide_premium_upsells: true,
            hide_promos: true,
            hide_related_works: false,
            hide_comments: false,
        }
    }
}

pub fn is_pixiv_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    h == "pixiv.net" || h.ends_with(".pixiv.net")
}

pub fn is_x_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    h == "x.com"
        || h.ends_with(".x.com")
        || h == "twitter.com"
        || h.ends_with(".twitter.com")
}

pub fn is_youtube_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    h == "youtube.com" || h.ends_with(".youtube.com") || h == "youtu.be"
}

pub fn is_reddit_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    h == "reddit.com" || h.ends_with(".reddit.com")
}

fn compile_style_upsert_js(style_id: &str, css: &str) -> String {
    let id_json = serde_json::to_string(style_id).unwrap_or_else(|_| "\"\"".into());
    let css_json = serde_json::to_string(css).unwrap_or_else(|_| "\"\"".into());
    format!(
        "(() => {{ try {{ const id = {id_json}; let st = document.getElementById(id); \
         const css = {css_json}; \
         if (!css) {{ if (st) st.remove(); return; }} \
         if (!st) {{ st = document.createElement('style'); st.id = id; (document.head || document.documentElement).appendChild(st); }} \
         if (st.textContent !== css) st.textContent = css; \
         }} catch (_) {{}} }})();"
    )
}

/// Compiles native YouTube ad-slot hiding and ad-skipping JS (runs only on YouTube hosts).
pub fn compile_youtube_adblock_js(enabled: bool, host: &str) -> Option<String> {
    if !is_youtube_host(host) {
        return None;
    }
    if !enabled {
        // Also stops an already-running skipper loop (it checks this flag every tick).
        return Some(format!(
            "{}\n(() => {{ window.__aronaYtAdOn = false; }})();",
            compile_style_upsert_js("__arona_yt_adblock", "")
        ));
    }
    let css = concat!(
        "ytd-ad-slot-renderer, ytd-banner-promo-renderer, ytd-statement-banner-renderer, ",
        "ytd-in-feed-ad-layout-renderer, ytd-display-ad-renderer, ytd-promoted-sparkles-web-renderer, ",
        "ytd-promoted-video-renderer, ytd-action-companion-ad-renderer, ytd-companion-slot-renderer, ",
        "#player-ads, #masthead-ad, .ytp-ad-overlay-container, .ytp-ad-message-container, ",
        ".ytd-mealbar-promo-renderer, tp-yt-paper-dialog:has(ytd-enforcement-message-view-model) ",
        "{ display: none !important; }"
    );
    let style_js = compile_style_upsert_js("__arona_yt_adblock", css);
    let skipper = r#"(() => {
  try {
    window.__aronaYtAdOn = true;
    if (window.__aronaYtAdSkip) return;
    window.__aronaYtAdSkip = true;
    let adTimer = null;
    const stopTimer = () => {
      if (adTimer !== null) {
        clearInterval(adTimer);
        adTimer = null;
      }
    };
    const startTimer = () => {
      if (adTimer === null) {
        adTimer = setInterval(tick, 750);
      }
    };
    // Also in hidden tabs: people listen to those.
    const tick = () => {
      if (!window.__aronaYtAdOn) {
        stopTimer();
        return;
      }
      try {
        const player = document.querySelector('.html5-video-player');
        const skip = document.querySelector('.ytp-skip-ad-button, .ytp-ad-skip-button, .ytp-ad-skip-button-modern');
        if (skip) skip.click();
        if (player && player.classList.contains('ad-showing')) {
          startTimer();
          const v = player.querySelector('video');
          if (v && Number.isFinite(v.duration) && v.duration > 0) {
            v.muted = true;
            v.currentTime = v.duration;
          }
        } else {
          stopTimer();
        }
      } catch (_) {}
    };
    tick();
    // The player changes classes constantly: check at most five times a second.
    let queued = false;
    new MutationObserver(() => {
      if (queued || !window.__aronaYtAdOn) return;
      queued = true;
      setTimeout(() => { queued = false; tick(); }, 200);
    }).observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ['class'] });
    document.addEventListener('visibilitychange', tick);
  } catch (_) {}
})();"#;
    Some(format!("{style_js}\n{skipper}"))
}

/// Compiles the native Control Panel for X CSS + DOM helpers (returns `None` on non-X hosts).
pub fn compile_x_control_panel_js(cfg: &XControlPanelSettings, host: &str) -> Option<String> {
    if !is_x_host(host) {
        return None;
    }
    if !cfg.enabled {
        return Some(format!(
            "{}\n(() => {{ window.__aronaCpXCfg = null; window.__aronaXDlApply && window.__aronaXDlApply(); }})();",
            compile_style_upsert_js("__arona_cp_x", "")
        ));
    }

    let mut css = String::new();
    if cfg.hide_grok {
        css.push_str(
            "a[href='/i/grok'], a[href^='/i/grok?'], [data-testid='GrokDrawer'], \
             [aria-label*='Grok' i], [data-testid='grokImgGen'] { display: none !important; }\n",
        );
    }
    if cfg.hide_premium_upsells {
        css.push_str(
            "a[href='/i/premium_sign_up'], a[href='/i/verified-orgs-signup'], a[href='/jobs'], \
             a[href*='/creator-subscriptions'], [data-testid='super-upsell-UpsellCardRenderProperties'], \
             aside[aria-label*='Subscribe to Premium' i] { display: none !important; }\n",
        );
    }
    if cfg.hide_sidebar_content {
        css.push_str(
            "[data-testid='sidebarColumn'] [aria-label*='Timeline: Trending' i], \
             [data-testid='sidebarColumn'] [data-testid='trend'], \
             [data-testid='sidebarColumn'] aside { display: none !important; }\n",
        );
    }
    if cfg.hide_explore_nav {
        css.push_str("a[data-testid='AppTabBar_Explore_Link'] { display: none !important; }\n");
    }
    if cfg.hide_communities_nav {
        css.push_str(
            "a[data-testid='AppTabBar_Communities_Link'], a[href$='/communities'] { display: none !important; }\n",
        );
    }
    if cfg.hide_chat_drawer {
        css.push_str("[data-testid='DMDrawer'] { display: none !important; }\n");
    }
    if cfg.hide_views {
        css.push_str("a[href$='/analytics'] { display: none !important; }\n");
    }
    if cfg.hide_metrics {
        css.push_str(
            "[data-testid='reply'] span[data-testid='app-text-transition-container'], \
             [data-testid='retweet'] span[data-testid='app-text-transition-container'], \
             [data-testid='like'] span[data-testid='app-text-transition-container'], \
             [data-testid='bookmark'] span[data-testid='app-text-transition-container'] \
             { visibility: hidden !important; }\n",
        );
    }
    if cfg.download_media {
        css.push_str(
            ".arona-x-dl:hover { color: rgb(29, 155, 240) !important; background: rgba(29, 155, 240, 0.1) !important; }\n",
        );
    }
    if cfg.full_width_content {
        css.push_str(
            "header[role='banner'] { flex-grow: 0 !important; } \
             main[role='main'] { flex: 1 1 auto !important; align-items: stretch !important; width: auto !important; max-width: none !important; } \
             main[role='main'] > div, \
             main[role='main'] > div > div, \
             main[role='main'] > div > div > div { width: 100% !important; max-width: none !important; flex: 1 1 auto !important; } \
             [data-testid='sidebarColumn'] { display: none !important; } \
             [data-testid='primaryColumn'] { width: 100% !important; max-width: none !important; flex: 1 1 auto !important; margin: 0 !important; } \
             [data-testid='primaryColumn'] > div, \
             [data-testid='primaryColumn'] section > div, \
             [data-testid='primaryColumn'] [data-testid='cellInnerDiv'] > div { max-width: none !important; width: 100% !important; }\n",
        );
    }

    let style_js = compile_style_upsert_js("__arona_cp_x", &css);
    let cfg_json = serde_json::to_string(cfg).unwrap_or_else(|_| "{}".into());
    let runtime = format!(
        r#"(() => {{
  try {{
    window.__aronaCpXCfg = {cfg_json};
    const apply = () => {{
      const c = window.__aronaCpXCfg;
      if (!c) return;
      try {{
        if (c.hide_for_you_timeline || c.default_to_following) {{
          const tabs = Array.from(document.querySelectorAll('[role="tablist"] [role="tab"]'));
          const forYou = tabs.find((t) => /for you/i.test((t.textContent || '').trim()));
          const following = tabs.find((t) => /following/i.test((t.textContent || '').trim()));
          if (c.default_to_following && forYou && following && forYou.getAttribute('aria-selected') === 'true' && !window.__aronaCpXSwitchedFollowing) {{
            window.__aronaCpXSwitchedFollowing = true;
            following.click();
          }}
          if (c.hide_for_you_timeline && forYou && forYou.parentElement) {{
            forYou.parentElement.style.display = 'none';
          }}
        }}
        if (c.hide_promoted_tweets) {{
          document.querySelectorAll('article[data-testid="tweet"]').forEach((art) => {{
            if (art.dataset.aronaAdChecked) return;
            const spans = art.querySelectorAll('span');
            for (const sp of spans) {{
              const txt = (sp.textContent || '').trim();
              if (txt === 'Ad' || txt === 'Promoted') {{
                const cell = art.closest('[data-testid="cellInnerDiv"]') || art;
                cell.style.display = 'none';
                break;
              }}
            }}
            art.dataset.aronaAdChecked = '1';
          }});
        }}
        if (c.hide_who_to_follow) {{
          document.querySelectorAll('[data-testid="UserCell"]').forEach((cell) => {{
            const sec = cell.closest('aside, section');
            if (sec && /who to follow/i.test(sec.textContent || '')) {{
              sec.style.display = 'none';
            }}
          }});
        }}
        if (c.disable_video_looping) {{
          document.querySelectorAll('video').forEach((v) => {{ if (v.loop) v.loop = false; }});
        }}
        if (window.__aronaXDlApply) window.__aronaXDlApply();
      }} catch (_) {{}}
    }};
    if (!window.__aronaCpXInit) {{
      window.__aronaCpXInit = true;
      // `apply` rescans the page, and the feed changes constantly: run it at most every 200 ms.
      let queued = false;
      new MutationObserver(() => {{
        if (queued) return;
        queued = true;
        setTimeout(() => {{ queued = false; apply(); }}, 200);
      }}).observe(document.documentElement, {{ childList: true, subtree: true }});
      document.addEventListener('copy', () => {{
        const c = window.__aronaCpXCfg;
        if (!c || !c.clean_tweet_links) return;
        try {{
          const sel = window.getSelection();
          const txt = sel ? sel.toString() : '';
          if (/^https?:\/\/(x|twitter)\.com\//i.test(txt) && txt.includes('?')) {{
            const u = new URL(txt);
            u.searchParams.delete('s');
            u.searchParams.delete('t');
            navigator.clipboard && navigator.clipboard.writeText(u.toString()).catch(() => {{}});
          }}
        }} catch (_) {{}}
      }});
    }}
    apply();
  }} catch (_) {{}}
}})();"#
    );
    Some(format!("{style_js}\n{runtime}\n{X_DOWNLOAD_RUNTIME}"))
}

/// Page script that adds a download button to X posts with a video or GIF. It reads
/// `window.__aronaCpXCfg` (null when the panel is off) and defines `window.__aronaXDlApply`.
///
/// Videos are blob streams, so the real MP4 links are collected from X's own API responses
/// (the hook runs from document start) and matched to the player through its poster image id.
/// GIFs are plain MP4 files and download directly. X serves GIFs as MP4, so they save as MP4.
const X_DOWNLOAD_RUNTIME: &str = r#"(() => {
  try {
    const vids = (window.__aronaXVids = window.__aronaXVids || {});
    if (!window.__aronaXHook) {
      window.__aronaXHook = true;
      const scan = (t) => {
        if (typeof t !== 'string' || !t.includes('video.twimg.com')) return;
        t = t.replace(/\\\//g, '/');
        const re = /https:\/\/video\.twimg\.com\/(?:ext_tw_video|amplify_video)\/(\d+)\/[^"'\s\\]*?\.mp4[^"'\s\\]*/g;
        let m;
        while ((m = re.exec(t))) {
          const r = /\/(\d+)x(\d+)\//.exec(m[0]);
          const px = r ? r[1] * r[2] : 0;
          if (!vids[m[1]] || px > vids[m[1]].px) vids[m[1]] = { url: m[0], px };
        }
      };
      // Read at call time so toggling the setting needs no reload.
      const dlOn = () => !!(window.__aronaCpXCfg && window.__aronaCpXCfg.download_media);
      const of = window.fetch;
      window.fetch = function (...a) {
        const p = of.apply(this, a);
        try {
          const u = dlOn() && String((a[0] && a[0].url) || a[0]);
          if (u && u.includes('/i/api/')) p.then((r) => r.clone().text().then(scan, () => {}), () => {});
        } catch (_) {}
        return p;
      };
      const send = XMLHttpRequest.prototype.send;
      XMLHttpRequest.prototype.send = function (...a) {
        if (dlOn()) this.addEventListener('load', () => {
          try {
            if (this.responseURL.includes('/i/api/') && (this.responseType === '' || this.responseType === 'text')) scan(this.responseText);
          } catch (_) {}
        });
        return send.apply(this, a);
      };
    }
    const toast = (msg) => {
      const d = document.createElement('div');
      d.textContent = msg;
      d.style.cssText = 'position:fixed;bottom:24px;left:50%;transform:translateX(-50%);background:#1d9bf0;color:#fff;padding:8px 14px;border-radius:8px;z-index:2147483647;font:14px sans-serif';
      document.body.appendChild(d);
      setTimeout(() => d.remove(), 2500);
    };
    const mediaUrl = (v) => {
      const src = v.currentSrc || v.src || '';
      if (/^https:\/\/video\.twimg\.com\/tweet_video\//.test(src)) return src;
      const m = /_video_thumb\/(\d+)\//.exec(v.poster || '');
      return m && vids[m[1]] ? vids[m[1]].url : null;
    };
    const download = async (art, btn) => {
      const v = art.querySelector('video');
      const url = v && mediaUrl(v);
      if (!url) { console.warn('[arona] no video link', v && v.poster, v && v.currentSrc, Object.keys(vids)); toast('Video link not found. Reload the page and try again.'); return; }
      const a0 = art.querySelector('a[href*="/status/"]');
      const id = /\/status\/(\d+)/.exec((a0 && a0.getAttribute('href')) || location.pathname);
      btn.style.opacity = '0.5';
      try {
        const r = await fetch(url);
        if (!r.ok) throw new Error(r.status);
        const a = document.createElement('a');
        a.href = URL.createObjectURL(await r.blob());
        a.download = 'x-' + (id ? id[1] : Date.now()) + '.mp4';
        document.body.appendChild(a);
        a.click();
        a.remove();
        setTimeout(() => URL.revokeObjectURL(a.href), 60000);
      } catch (_) {
        toast('Download failed.');
      } finally {
        btn.style.opacity = '';
      }
    };
    window.__aronaXDlApply = () => {
      const on = window.__aronaCpXCfg && window.__aronaCpXCfg.download_media;
      document.querySelectorAll('article').forEach((art) => { try {
        const has = art.querySelector('.arona-x-dl');
        if (!on) { if (has) has.remove(); return; }
        if (has || !art.querySelector('video')) return;
        // X dropped its data-testid attributes. The action row is the last role="group" with
        // several children (reply, repost, like, bookmark); the player controls group has one.
        const bar = [...art.querySelectorAll('[role="group"]')].filter((g) => g.children.length >= 3 && !g.querySelector('video')).pop();
        if (!bar) return;
        const gif = /\/tweet_video\//.test(art.querySelector('video').currentSrc || art.querySelector('video').src || '');
        const btn = document.createElement('div');
        btn.className = 'arona-x-dl';
        btn.setAttribute('role', 'button');
        btn.title = gif ? 'Download GIF (MP4)' : 'Download video';
        btn.style.cssText = 'display:flex;align-items:center;justify-content:center;width:34px;height:34px;border-radius:9999px;cursor:pointer;color:rgb(113,118,123)';
        // Built with the DOM API, not innerHTML: X may enforce Trusted Types.
        const ns = 'http://www.w3.org/2000/svg';
        const svg = document.createElementNS(ns, 'svg');
        svg.setAttribute('viewBox', '0 0 24 24');
        svg.setAttribute('width', '19');
        svg.setAttribute('height', '19');
        svg.setAttribute('fill', 'currentColor');
        const path = document.createElementNS(ns, 'path');
        path.setAttribute('d', 'M11 3h2v9.2l3.3-3.3 1.4 1.4L12 16l-5.7-5.7 1.4-1.4 3.3 3.3V3zM5 19h14v2H5v-2z');
        svg.appendChild(path);
        btn.appendChild(svg);
        btn.addEventListener('click', (e) => { e.preventDefault(); e.stopPropagation(); download(art, btn); });
        // After the third button (like), before the bookmark/share cluster.
        bar.insertBefore(btn, bar.children[3] || null);
      } catch (e) { console.warn('[arona] download button', e); } });
    };
    window.__aronaXDlApply();
  } catch (_) {}
})();"#;

/// Compiles the native Control Panel for YouTube CSS + DOM helpers (returns `None` on non-YouTube hosts).
pub fn compile_youtube_control_panel_js(
    cfg: &YouTubeControlPanelSettings,
    host: &str,
) -> Option<String> {
    if !is_youtube_host(host) {
        return None;
    }
    if !cfg.enabled {
        return Some(format!(
            "{}\n(() => {{ window.__aronaCpYtCfg = null; \
             if (window.__aronaYtForcedDark) {{ window.__aronaYtForcedDark = false; document.documentElement.removeAttribute('dark'); }} \
             document.querySelectorAll('video[data-arona-loop]').forEach((v) => {{ v.loop = false; delete v.dataset.aronaLoop; }}); }})();",
            compile_style_upsert_js("__arona_cp_yt", "")
        ));
    }

    let mut css = String::new();
    if cfg.hide_shorts {
        css.push_str(
            "ytd-reel-shelf-renderer, ytd-rich-shelf-renderer[is-shorts], \
             ytd-guide-entry-renderer:has(a[title='Shorts']), \
             ytd-mini-guide-entry-renderer[aria-label='Shorts'], \
             ytd-video-renderer:has(a[href^='/shorts/']), \
             ytd-grid-video-renderer:has(a[href^='/shorts/']), \
             ytd-rich-item-renderer:has(a[href^='/shorts/']) { display: none !important; }\n",
        );
    }
    if cfg.hide_home_feed {
        css.push_str("ytd-browse[page-subtype='home'] ytd-rich-grid-renderer { display: none !important; }\n");
    }
    if cfg.hide_related_videos {
        css.push_str("ytd-watch-flexy #related { display: none !important; }\n");
    }
    if cfg.hide_mixes {
        css.push_str(
            "ytd-radio-renderer, ytd-compact-radio-renderer, \
             ytd-rich-item-renderer:has(ytd-playlist-thumbnail[is-mix]) { display: none !important; }\n",
        );
    }
    if cfg.hide_playables {
        css.push_str(
            "ytd-rich-section-renderer:has(ytd-mini-game-card-view-model), \
             ytd-rich-shelf-renderer:has(a[href*='/playables']) { display: none !important; }\n",
        );
    }
    if cfg.hide_merch_and_promotions {
        css.push_str(
            "ytd-merch-shelf-renderer, ytd-ticket-shelf-renderer, \
             ytd-paid-content-overlay-renderer, .ytp-paid-content-overlay, \
             ytd-rich-item-renderer:has(.badge-style-type-members-only) { display: none !important; }\n",
        );
    }
    if cfg.hide_comments {
        css.push_str("ytd-comments#comments { display: none !important; }\n");
    }
    if cfg.hide_live_chat {
        css.push_str("ytd-live-chat-frame#chat, #chat-container { display: none !important; }\n");
    }
    if cfg.hide_end_cards {
        css.push_str(
            ".ytp-ce-element, .ytp-cards-teaser, .ytp-endscreen-content { display: none !important; }\n",
        );
    }
    if cfg.hide_ai_summaries {
        css.push_str(
            "ytd-expandable-metadata-renderer[has-video-summary], \
             button[aria-label='Ask'], ytd-video-description-ai-summary-section-renderer \
             { display: none !important; }\n",
        );
    }
    if cfg.hide_watermark {
        css.push_str(".ytp-watermark { display: none !important; }\n");
    }
    if cfg.hide_playlist_panel {
        css.push_str("ytd-playlist-panel-renderer { display: none !important; }\n");
    }

    if cfg.oled_mode {
        // Pure black surfaces. Scoped to `html[dark]`, which the runtime below switches on.
        css.push_str(
            "html[dark], html[dark] [dark] { --yt-spec-base-background: #000 !important; \
             --yt-spec-raised-background: #000 !important; --yt-spec-menu-background: #0a0a0a !important; \
             --yt-spec-general-background-a: #000 !important; --yt-spec-general-background-b: #000 !important; \
             --yt-spec-general-background-c: #000 !important; --yt-spec-brand-background-solid: #000 !important; \
             --yt-spec-brand-background-primary: #000 !important; --yt-spec-brand-background-secondary: #000 !important; }\n",
        );
        css.push_str(
            "html[dark], html[dark] body, html[dark] ytd-app, html[dark] #page-manager, \
             html[dark] #masthead-container #background, html[dark] ytd-masthead, html[dark] #guide-content, \
             html[dark] ytd-mini-guide-renderer, html[dark] ytd-mini-guide-entry-renderer, \
             html[dark] ytd-feed-filter-chip-bar-renderer, html[dark] #chips-wrapper \
             { background-color: #000 !important; }\n",
        );
        // The glow behind the player ("ambient mode") would light the black back up.
        css.push_str("html[dark] #cinematics, html[dark] #cinematics-container { display: none !important; }\n");
    }

    let style_js = compile_style_upsert_js("__arona_cp_yt", &css);
    let cfg_json = serde_json::to_string(cfg).unwrap_or_else(|_| "{}".into());
    let runtime = format!(
        r#"(() => {{
  try {{
    window.__aronaCpYtCfg = {cfg_json};
    const apply = () => {{
      const c = window.__aronaCpYtCfg;
      if (!c) return;
      try {{
        const page = document.documentElement;
        if (c.oled_mode && !page.hasAttribute('dark')) {{
          window.__aronaYtForcedDark = true;
          page.setAttribute('dark', '');
        }} else if (!c.oled_mode && window.__aronaYtForcedDark) {{
          window.__aronaYtForcedDark = false;
          page.removeAttribute('dark');
        }}
        if (c.disable_autoplay) {{
          const btn = document.querySelector('.ytp-autonav-toggle-button[aria-checked="true"]');
          if (btn) btn.click();
        }}
        if (c.theater_mode_default && location.pathname === '/watch') {{
          const flexy = document.querySelector('ytd-watch-flexy');
          if (flexy && !flexy.hasAttribute('theater')) {{
            const sizeBtn = document.querySelector('.ytp-size-button');
            if (sizeBtn) sizeBtn.click();
          }}
        }}
        const vid = document.querySelector('video.html5-main-video');
        if (vid) {{
          if (c.loop_video) {{ vid.loop = true; vid.dataset.aronaLoop = '1'; }}
          else if (vid.dataset.aronaLoop) {{ vid.loop = false; delete vid.dataset.aronaLoop; }}
        }}
      }} catch (_) {{}}
    }};
    if (!window.__aronaCpYtInit) {{
      window.__aronaCpYtInit = true;
      window.addEventListener('yt-navigate-finish', () => setTimeout(apply, 350));
      setTimeout(apply, 800);
      // YouTube's share dialog writes through the Clipboard API, so clean the text there.
      const clip = navigator.clipboard;
      if (clip && clip.writeText) {{
        const write = clip.writeText.bind(clip);
        clip.writeText = (text) => {{
          const now = window.__aronaCpYtCfg;
          if (now && now.clean_share_links) {{
            try {{
              const u = new URL(text);
              if (/(^|\.)(youtube\.com|youtu\.be)$/i.test(u.hostname)) {{
                ['si', 'utm_source', 'utm_medium', 'utm_campaign', 'utm_name', 'utm_term', 'utm_content', 'pp', 'app', 'feature', 'src_param']
                  .forEach((k) => u.searchParams.delete(k));
                text = u.toString();
              }}
            }} catch (_) {{}}
          }}
          return write(text);
        }};
      }}
    }}
    apply();
  }} catch (_) {{}}
}})();"#
    );
    Some(format!("{style_js}\n{runtime}"))
}

/// Page script of the Reddit panel. It reads `window.__aronaCpRdCfg` (null when the panel is off),
/// so running it again after a settings change applies the new values to the open page.
const REDDIT_RUNTIME: &str = r#"(() => {
  try {
    const c = window.__aronaCpRdCfg || {};
    const host = location.hostname;
    if (c.use_old_reddit && (host === 'reddit.com' || host === 'www.reddit.com')
        && !/^\/(media|gallery|poll|answers|settings|chat)\b/.test(location.pathname)) {
      location.replace('https://old.reddit.com' + location.pathname + location.search + location.hash);
      return;
    }
    window.__aronaCpRdApply = () => {
      const c = window.__aronaCpRdCfg || {};
      try {
        // Vote and comment counts live in shadow roots, which page CSS cannot reach.
        if (!window.__aronaCpRdSheet) {
          window.__aronaCpRdSheet = new CSSStyleSheet();
          window.__aronaCpRdSheet.replaceSync('faceplate-number { visibility: hidden !important; }');
        }
        const sheet = window.__aronaCpRdSheet;
        document.querySelectorAll('shreddit-post, shreddit-comment-action-row').forEach((el) => {
          const root = el.shadowRoot;
          if (!root) return;
          const has = root.adoptedStyleSheets.includes(sheet);
          if (c.hide_counts && !has) root.adoptedStyleSheets = [...root.adoptedStyleSheets, sheet];
          if (!c.hide_counts && has) root.adoptedStyleSheets = root.adoptedStyleSheets.filter((s) => s !== sheet);
        });
        if (c.disable_autoplay) {
          const videos = Array.from(document.querySelectorAll('video'));
          document.querySelectorAll('shreddit-player, shreddit-player-2').forEach((p) => {
            p.removeAttribute('autoplay');
            const v = p.shadowRoot && p.shadowRoot.querySelector('video');
            if (v) videos.push(v);
          });
          videos.forEach((v) => {
            if (v.dataset.aronaNoAuto) return;
            v.dataset.aronaNoAuto = '1';
            v.autoplay = false;
            const stop = () => {
              const now = window.__aronaCpRdCfg;
              if (now && now.disable_autoplay && !navigator.userActivation.isActive) v.pause();
            };
            v.addEventListener('play', stop);
            if (!v.paused) stop();
          });
        }
      } catch (_) {}
    };
    if (!window.__aronaCpRdInit && window.__aronaCpRdCfg) {
      window.__aronaCpRdInit = true;
      let queued = false;
      new MutationObserver(() => {
        if (queued) return;
        queued = true;
        setTimeout(() => { queued = false; window.__aronaCpRdApply(); }, 200);
      }).observe(document.documentElement, { childList: true, subtree: true });
      // Reddit's "Copy link" writes to the clipboard directly, so clean the text there.
      const clip = navigator.clipboard;
      if (clip && clip.writeText) {
        const write = clip.writeText.bind(clip);
        clip.writeText = (text) => {
          const now = window.__aronaCpRdCfg;
          if (now && now.clean_links) {
            try {
              const u = new URL(text);
              if (/(^|\.)reddit\.com$/i.test(u.hostname)) {
                ['share_id', 'utm_source', 'utm_medium', 'utm_name', 'utm_term', 'utm_content', 'utm_campaign', 'rdt']
                  .forEach((k) => u.searchParams.delete(k));
                text = u.toString();
              }
            } catch (_) {}
          }
          return write(text);
        };
      }
    }
    window.__aronaCpRdApply();
  } catch (_) {}
})();"#;

/// Compiles the native Control Panel for Reddit CSS + DOM helpers (returns `None` on other hosts).
pub fn compile_reddit_control_panel_js(
    cfg: &RedditControlPanelSettings,
    host: &str,
) -> Option<String> {
    if !is_reddit_host(host) {
        return None;
    }
    if !cfg.enabled {
        return Some(format!(
            "{}\n(() => {{ window.__aronaCpRdCfg = null; window.__aronaCpRdApply && window.__aronaCpRdApply(); }})();",
            compile_style_upsert_js("__arona_cp_reddit", "")
        ));
    }

    // One rule per switch: a selector Chromium rejects only drops its own rule.
    // The `.thing`, `.side` and `.midcol` selectors are for old.reddit.com.
    let rules: [(bool, &str); 10] = [
        (
            cfg.hide_ads,
            "shreddit-ad-post, shreddit-comments-page-ad, shreddit-comment-tree-ad, shreddit-sidebar-ad, \
             article:has(shreddit-ad-post), .thing.promoted, .promotedlink { display: none !important; }",
        ),
        (
            cfg.hide_recommendations,
            "in-feed-community-recommendations, shreddit-feed article:has(shreddit-post[recommendation-source]), \
             aside[aria-label*='recommended' i] { display: none !important; }",
        ),
        (
            cfg.hide_trending,
            "faceplate-tracker[source='popular_carousel'], [data-testid='trending-searches'], \
             .trending-subreddits { display: none !important; }",
        ),
        (
            cfg.hide_ai_answers,
            "a[href^='/answers'], a[href*='reddit.com/answers'], reddit-answers-entrypoint \
             { display: none !important; }",
        ),
        (
            cfg.hide_right_sidebar,
            "#right-sidebar-container, body > .side { display: none !important; }",
        ),
        (
            cfg.hide_left_sidebar,
            "reddit-sidebar-nav, #left-sidebar-container, #flex-left-nav-container { display: none !important; }",
        ),
        (
            cfg.wide_feed,
            "#subgrid-container, main#main-content { width: 100% !important; max-width: none !important; } \
             .main-container { grid-template-columns: minmax(0, 1fr) auto !important; }",
        ),
        (
            cfg.hide_chat,
            "reddit-chat-header-button, #header-action-item-chat-button, a[href*='chat.reddit.com'], rs-app \
             { display: none !important; }",
        ),
        (
            cfg.hide_promos,
            "a[href^='/premium'], a[href^='/games'], a[href^='/achievements'], achievements-entrypoint, \
             games-section-badge-controller, .premium-banner-outer { display: none !important; }",
        ),
        (
            cfg.dismiss_app_popups,
            "shreddit-async-loader[bundlename='app_selector'], xpromo-app-selector, .XPromoPopup \
             { display: none !important; }",
        ),
    ];
    let mut css = String::new();
    for (on, rule) in rules {
        if on {
            css.push_str(rule);
            css.push('\n');
        }
    }
    if cfg.hide_counts {
        css.push_str(
            "shreddit-post faceplate-number, shreddit-comment faceplate-number, .midcol .score, \
             .tagline .score { visibility: hidden !important; }\n",
        );
    }

    let style_js = compile_style_upsert_js("__arona_cp_reddit", &css);
    let cfg_json = serde_json::to_string(cfg).unwrap_or_else(|_| "{}".into());
    Some(format!(
        "{style_js}\nwindow.__aronaCpRdCfg = {cfg_json};\n{REDDIT_RUNTIME}"
    ))
}

const PIXIV_RUNTIME: &str = r##"(() => {
  if (window.__aronaPxInit) { window.__aronaPxApply && window.__aronaPxApply(); return; }
  window.__aronaPxInit = true;
  const cfg = () => window.__aronaCpPxCfg || {};
  const on = (k) => { const c = cfg(); return !!(c.enabled && c[k]); };
  const idOf = () => { const m = location.pathname.match(/\/artworks\/(\d+)/); return m ? m[1] : null; };
  const toast = (msg) => {
    try {
      let t = document.getElementById('arona-px-toast');
      if (!t) {
        t = document.createElement('div');
        t.id = 'arona-px-toast';
        t.style.cssText = 'position:fixed;right:20px;bottom:76px;z-index:2147483647;padding:8px 12px;border-radius:8px;background:#222;color:#fff;font:13px system-ui,sans-serif;box-shadow:0 2px 10px rgba(0,0,0,.4)';
        document.documentElement.appendChild(t);
      }
      t.textContent = msg;
      t.style.display = 'block';
      clearTimeout(t.__h);
      t.__h = setTimeout(() => { t.style.display = 'none'; }, 3500);
    } catch (e) {}
  };
  const getJson = async (path) => {
    const r = await fetch(path, { credentials: 'include' });
    if (r.status === 429) { const e = new Error('rate limited'); e.status = 429; throw e; }
    const j = await r.json();
    if (j.error) throw new Error(j.message || 'pixiv error');
    return j.body;
  };

  // ---- metadata cache + throttled queue (max 2 in flight, >=250ms apart, pauses on 429) ----
  const metaP = new Map(), metaDone = new Map(), pagesP = new Map(), queued = new Set(), queue = [];
  let active = 0, lastStart = 0, pauseUntil = 0, pumpTimer = null;
  const fetchMeta = (id) => {
    let p = metaP.get(id);
    if (!p) {
      p = getJson('/ajax/illust/' + id).then((b) => { metaDone.set(id, b); paintBadges(id); applyGrid(); return b; })
        .catch((e) => { metaP.delete(id); if (e.status === 429) pauseUntil = Date.now() + 15000; throw e; });
      metaP.set(id, p);
    }
    return p;
  };
  const fetchPages = (id) => {
    let p = pagesP.get(id);
    if (!p) { p = getJson('/ajax/illust/' + id + '/pages').catch((e) => { pagesP.delete(id); throw e; }); pagesP.set(id, p); }
    return p;
  };
  const pump = () => {
    if (pumpTimer || active >= 2 || !queue.length) return;
    const wait = Math.max(0, lastStart + 250 - Date.now(), pauseUntil - Date.now());
    pumpTimer = setTimeout(() => {
      pumpTimer = null;
      if (active >= 2 || !queue.length) return;
      const id = queue.shift();
      active++; lastStart = Date.now();
      fetchMeta(id).catch((e) => { if (e.status === 429) queue.unshift(id); else queued.delete(id); })
        .finally(() => { active--; if (metaDone.has(id)) queued.delete(id); pump(); });
      pump();
    }, wait);
  };
  const enqueue = (id) => { if (metaDone.has(id) || queued.has(id)) return; queued.add(id); queue.push(id); pump(); };

  // ---- download ----
  const originals = () => [...document.querySelectorAll('a[href*="img-original"]')];
  // ponytail: "page in view" = original-image link nearest the viewport centre; fragile if Pixiv changes markup.
  const pageInView = () => {
    const l = originals(); if (!l.length) return 0;
    const mid = innerHeight / 2; let best = 0, bd = 1e9;
    l.forEach((a, i) => { const r = a.getBoundingClientRect(); const d = Math.abs((r.top + r.bottom) / 2 - mid); if (d < bd) { bd = d; best = i; } });
    return best;
  };
  const download = async (id, onlyPage) => {
    if (!id) return;
    try {
      const info = await fetchMeta(id);
      let urls;
      if (info.illustType === 2) {
        urls = [(await getJson('/ajax/illust/' + id + '/ugoira_meta')).originalSrc];
      } else {
        urls = (await fetchPages(id)).map((p) => p.urls && p.urls.original);
        if (onlyPage != null && urls.length > 1) urls = [urls[Math.min(onlyPage, urls.length - 1)]];
      }
      urls = urls.filter(Boolean);
      if (!urls.length) throw new Error('no image');
      for (const u of urls) {
        chrome.webview.postMessage(JSON.stringify({ type: 'download', url: u }));
        await new Promise((r) => setTimeout(r, 150));
      }
      toast(info.illustType === 2 ? 'Downloading animation (zip of frames)' : urls.length > 1 ? 'Downloading ' + urls.length + ' images' : 'Downloading image');
    } catch (e) {
      console.warn('[arona] pixiv download', e);
      toast('Download failed.');
    }
  };

  // ---- grid helpers ----
  const thumbs = () => [...document.querySelectorAll('a[href*="/artworks/"]')].filter((a) => a.querySelector('img'));
  const thumbId = (a) => { const m = (a.getAttribute('href') || '').match(/\/artworks\/(\d+)/); return m ? m[1] : null; };
  const cardOf = (a) => a.closest('li') || a.parentElement;
  const fmt = (n) => n >= 1000 ? (n / 1000).toFixed(1).replace(/\.0$/, '') + 'k' : String(n);
  const paintBadges = (only) => {
    if (!on('bookmark_badges')) return;
    for (const a of thumbs()) {
      const id = thumbId(a); if (!id || (only && id !== only)) continue;
      const m = metaDone.get(id); const host = a.parentElement; if (!m || !host) continue;
      let b = host.querySelector(':scope > .arona-px-badge');
      if (!b) {
        if (getComputedStyle(host).position === 'static') { host.style.position = 'relative'; host.dataset.aronaPxPos = '1'; }
        b = document.createElement('span'); b.className = 'arona-px-badge';
        host.appendChild(b);
      }
      b.textContent = '★ ' + fmt(m.bookmarkCount || 0);
    }
  };
  const removeBadges = () => {
    document.querySelectorAll('.arona-px-badge').forEach((b) => b.remove());
    document.querySelectorAll('[data-arona-px-pos]').forEach((h) => { h.style.position = ''; delete h.dataset.aronaPxPos; });
  };
  const io = new IntersectionObserver((es) => {
    for (const e of es) if (e.isIntersecting && (on('bookmark_badges') || on('hide_ai_works'))) { const id = thumbId(e.target); if (id) enqueue(id); }
  }, { rootMargin: '200px' });
  const applyGrid = () => {
    const curId = idOf();
    for (const a of thumbs()) {
      if (!a.dataset.aronaPxObs) { a.dataset.aronaPxObs = '1'; io.observe(a); }
      const card = cardOf(a); if (!card) continue;
      const id = thumbId(a);
      const txt = card.textContent || '';
      let ai = false;
      if (on('hide_ai_works') && id !== curId) {
        const m = metaDone.get(id);
        ai = (m && m.aiType === 2) || !!card.querySelector('a[href*="ai_type"], a[href*="/AI"]') || /AI生成|AI-generated/i.test(txt);
      }
      ai ? card.setAttribute('data-arona-px-ai', '') : card.removeAttribute('data-arona-px-ai');
      const nsfw = on('blur_nsfw') && /R-18/.test(txt);
      nsfw ? card.setAttribute('data-arona-px-nsfw', '') : card.removeAttribute('data-arona-px-nsfw');
    }
    on('bookmark_badges') ? paintBadges() : removeBadges();
  };
  const clearGrid = () => {
    document.querySelectorAll('[data-arona-px-ai]').forEach((n) => n.removeAttribute('data-arona-px-ai'));
    document.querySelectorAll('[data-arona-px-nsfw]').forEach((n) => n.removeAttribute('data-arona-px-nsfw'));
    removeBadges();
  };

  // ---- declutter / sections / jump links ----
  const css = () => {
    const c = cfg(); const s = [];
    if (!c.enabled) return '';
    s.push('[data-arona-px-ai],[data-arona-px-sect]{display:none!important}');
    s.push('[data-arona-px-nsfw] img{filter:blur(16px)!important;transition:filter .15s}[data-arona-px-nsfw]:hover img{filter:none!important}');
    s.push('.arona-px-badge{position:absolute;left:4px;bottom:4px;z-index:5;padding:1px 6px;border-radius:999px;background:rgba(0,0,0,.65);color:#fff;font:600 11px system-ui,sans-serif;pointer-events:none}');
    s.push('html.arona-px-fit a[href*="img-original"] img{width:100%!important;max-width:100%!important;height:auto!important}');
    if (c.hide_premium_upsells) s.push('a[href*="/premium/"],a[href*="/premium?"],a[href$="/premium"],li:has(> a[href*="/premium"]){display:none!important}');
    if (c.hide_promos) s.push('ins.adsbygoogle,iframe[src*="doubleclick"],iframe[src*="adservice"],iframe[src*="/ads"],[id^="adsdk"],[class*="gtm-ad"],a[href*="booth.pm"],a[href*="fanbox.cc"],a[href*="pixiv.net/request"]{display:none!important}');
    return s.join('\n');
  };
  const markSections = () => {
    const want = { rel: on('hide_related_works'), cmt: on('hide_comments') };
    const art = !!idOf();
    document.querySelectorAll('h2,h3').forEach((h) => {
      const t = (h.textContent || '').trim();
      const kind = /^(関連作品|Related works?)$/i.test(t) ? 'rel' : /^(コメント|Comments?)$/i.test(t) ? 'cmt' : null;
      if (!kind) return;
      const sec = h.closest('section') || h.parentElement; if (!sec) return;
      art && want[kind] ? sec.setAttribute('data-arona-px-sect', kind) : sec.removeAttribute('data-arona-px-sect');
    });
  };
  const unwrapLinks = () => {
    const enabled = on('unwrap_jump_links');
    document.querySelectorAll(enabled ? 'a[href*="jump.php"]' : 'a[data-arona-px-jump]').forEach((a) => {
      try {
        if (!enabled) { a.href = a.dataset.aronaPxJump; delete a.dataset.aronaPxJump; return; }
        const u = new URL(a.href, location.href);
        if (!/\/jump\.php$/.test(u.pathname)) return;
        const raw = u.searchParams.get('url') || decodeURIComponent(u.search.slice(1));
        const t = new URL(raw);
        if (t.protocol !== 'http:' && t.protocol !== 'https:') return; // never inject javascript: etc.
        a.dataset.aronaPxJump = a.href; a.href = t.href;
      } catch (e) {}
    });
  };

  // ---- artwork page: download button, auto-expand ----
  let expandedFor = null;
  const artworkPage = () => {
    const id = idOf();
    let btn = document.getElementById('arona-px-dl');
    const show = !!(on('download_button') && id);
    if (!show) { if (btn) btn.remove(); }
    else if (!btn) {
      btn = document.createElement('button');
      btn.id = 'arona-px-dl'; btn.type = 'button'; btn.textContent = 'Download';
      btn.title = 'Download original image(s). Shift+click: only the page in view';
      btn.style.cssText = 'position:fixed;right:20px;bottom:20px;z-index:2147483647;padding:10px 16px;border:0;border-radius:999px;background:#0096fa;color:#fff;font:600 14px system-ui,sans-serif;cursor:pointer;box-shadow:0 2px 10px rgba(0,0,0,.35)';
      btn.addEventListener('click', (e) => download(idOf(), e.shiftKey ? pageInView() : null));
      document.documentElement.appendChild(btn);
    }
    if (on('auto_expand_manga') && id && expandedFor !== id) {
      const b = [...document.querySelectorAll('button,div[role="button"]')].find((x) => /^(すべて見る|See all|Show all)/i.test((x.textContent || '').trim()));
      if (b) { expandedFor = id; b.click(); }
    }
  };

  // ---- hover overlay (quick download) + preview card ----
  let ov = null, pv = null, pvTimer = null, pvId = null, pvPage = 0, pvPages = null;
  const getOv = () => {
    if (ov) return ov;
    ov = document.createElement('button');
    ov.id = 'arona-px-qdl'; ov.type = 'button'; ov.title = 'Download'; ov.textContent = '⬇';
    ov.style.cssText = 'position:fixed;display:none;z-index:2147483646;width:26px;height:26px;border:0;border-radius:50%;background:rgba(0,150,250,.92);color:#fff;font:700 14px system-ui,sans-serif;line-height:26px;padding:0;cursor:pointer;box-shadow:0 1px 6px rgba(0,0,0,.4)';
    ov.addEventListener('click', (e) => { e.preventDefault(); e.stopPropagation(); download(ov.dataset.id, null); });
    document.documentElement.appendChild(ov);
    return ov;
  };
  const getPv = () => {
    if (pv) return pv;
    pv = document.createElement('div');
    pv.id = 'arona-px-pv';
    pv.style.cssText = 'position:fixed;display:none;z-index:2147483645;pointer-events:none;background:#111;border-radius:8px;padding:4px;box-shadow:0 6px 24px rgba(0,0,0,.55)';
    pv.innerHTML = '<img style="display:block;max-width:min(480px,45vw);max-height:80vh;border-radius:6px"><div style="position:absolute;right:8px;bottom:8px;padding:1px 7px;border-radius:999px;background:rgba(0,0,0,.7);color:#fff;font:600 11px system-ui,sans-serif"></div>';
    document.documentElement.appendChild(pv);
    return pv;
  };
  const placePv = (x, y) => {
    const p = getPv(); const w = p.offsetWidth, h = p.offsetHeight;
    let l = x + 20, t = y - h / 2;
    if (l + w > innerWidth - 8) l = x - w - 20;
    l = Math.max(8, Math.min(l, innerWidth - w - 8));
    t = Math.max(8, Math.min(t, innerHeight - h - 8));
    p.style.left = l + 'px'; p.style.top = t + 'px';
  };
  let lastX = 0, lastY = 0;
  const showPv = async (id) => {
    try {
      const m = await fetchMeta(id);
      if (pvId !== id) return;
      pvPages = null; pvPage = 0;
      const p = getPv(); const img = p.firstChild;
      img.onload = () => placePv(lastX, lastY);
      img.src = m.urls && m.urls.regular || '';
      p.lastChild.textContent = m.pageCount > 1 ? '1/' + m.pageCount : '';
      p.style.display = 'block'; placePv(lastX, lastY);
    } catch (e) {}
  };
  const hidePv = () => { clearTimeout(pvTimer); pvId = null; if (pv) pv.style.display = 'none'; };
  document.addEventListener('mouseover', (e) => {
    const t = e.target;
    lastX = e.clientX; lastY = e.clientY;
    if (ov && ov.contains(t)) return;
    const a = t.closest ? t.closest('a[href*="/artworks/"]') : null;
    const ok = a && a.querySelector('img') && !a.closest('#arona-px-pv');
    if (ok && on('grid_download_button')) {
      const o = getOv(), r = a.getBoundingClientRect();
      o.dataset.id = thumbId(a); o.style.left = Math.max(0, r.left + 4) + 'px'; o.style.top = Math.max(0, r.top + 4) + 'px'; o.style.display = 'block';
    } else if (ov) ov.style.display = 'none';
    if (ok && on('hover_preview')) {
      const id = thumbId(a);
      if (id !== pvId) { hidePv(); pvId = id; pvTimer = setTimeout(() => showPv(id), 250); }
    } else hidePv();
  }, true);
  document.addEventListener('mousemove', (e) => { lastX = e.clientX; lastY = e.clientY; if (pv && pv.style.display === 'block') placePv(lastX, lastY); }, true);
  document.addEventListener('wheel', async (e) => {
    if (!pv || pv.style.display !== 'block' || !pvId || !on('hover_preview')) return;
    const m = metaDone.get(pvId); if (!m || !(m.pageCount > 1)) return;
    e.preventDefault();
    try {
      pvPages = pvPages || await fetchPages(pvId);
      pvPage = (pvPage + (e.deltaY > 0 ? 1 : -1) + pvPages.length) % pvPages.length;
      pv.firstChild.src = pvPages[pvPage].urls.regular;
      pv.lastChild.textContent = (pvPage + 1) + '/' + pvPages.length;
    } catch (err) {}
  }, { passive: false, capture: true });

  // ---- keyboard shortcuts ----
  document.addEventListener('keydown', (e) => {
    if (!on('keyboard_shortcuts') || !idOf() || e.ctrlKey || e.altKey || e.metaKey) return;
    const t = e.target, tag = t && t.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || (t && t.isContentEditable)) return;
    const k = e.key;
    if (k === 'd' || k === 'D') { e.preventDefault(); download(idOf(), null); }
    else if (k === 'b' || k === 'B') {
      const b = document.querySelector('button[aria-label*="ookmark" i],button[aria-label*="ブックマーク"],button[data-gtm-action*="ookmark" i]');
      if (b) { e.preventDefault(); b.click(); } else toast('Bookmark button not found.');
    } else if (k === 'ArrowLeft' || k === 'ArrowRight') {
      const l = originals(); if (l.length < 2) return;
      e.preventDefault();
      const i = Math.max(0, Math.min(l.length - 1, pageInView() + (k === 'ArrowRight' ? 1 : -1)));
      l[i].scrollIntoView({ block: 'center', behavior: 'smooth' });
    } else if (k === 'f' || k === 'F') { e.preventDefault(); document.documentElement.classList.toggle('arona-px-fit'); }
  }, true);

  const teardown = () => {
    clearGrid(); hidePv();
    document.querySelectorAll('[data-arona-px-sect]').forEach((n) => n.removeAttribute('data-arona-px-sect'));
    ['arona-px-dl', 'arona-px-qdl', 'arona-px-pv', 'arona-px-style'].forEach((i) => { const n = document.getElementById(i); if (n) n.remove(); });
    ov = null; pv = null;
    document.documentElement.classList.remove('arona-px-fit');
    unwrapLinks();
  };
  window.__aronaPxApply = () => {
    try {
      const c = cfg();
      if (!c.enabled) { teardown(); return; }
      let st = document.getElementById('arona-px-style');
      if (!st) { st = document.createElement('style'); st.id = 'arona-px-style'; (document.head || document.documentElement).appendChild(st); }
      const text = css(); if (st.textContent !== text) st.textContent = text;
      if (!on('grid_download_button') && ov) ov.style.display = 'none';
      if (!on('hover_preview')) hidePv();
      artworkPage(); applyGrid(); markSections(); unwrapLinks();
    } catch (e) { console.warn('[arona] pixiv tweaks', e); }
  };
  // Pixiv is a single-page app: re-check on a slow timer instead of hooking its router.
  // Hidden tabs skip the full scan; the next tick after the tab shows catches up.
  setInterval(() => { if (!document.hidden) window.__aronaPxApply(); }, 800);
  window.__aronaPxApply();
})();
"##;

/// Compiles the Pixiv download-button script (returns `None` on other hosts).
pub fn compile_pixiv_control_panel_js(cfg: &PixivControlPanelSettings, host: &str) -> Option<String> {
    if !is_pixiv_host(host) {
        return None;
    }
    let cfg_json = serde_json::to_string(cfg).unwrap_or_else(|_| "{}".into());
    Some(format!("window.__aronaCpPxCfg = {cfg_json};
{PIXIV_RUNTIME}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixiv_settings_defaults_and_serde_compat() {
        let d = PixivControlPanelSettings::default();
        assert!(d.enabled && d.download_button && d.grid_download_button && d.bookmark_badges);
        assert!(!d.hover_preview && !d.hide_ai_works && !d.blur_nsfw && !d.hide_comments);
        assert_eq!(serde_json::from_str::<PixivControlPanelSettings>("{}").unwrap(), d);
        let old: PixivControlPanelSettings =
            serde_json::from_str(r#"{"enabled":true,"download_button":false}"#).unwrap();
        assert!(!old.download_button && old.keyboard_shortcuts);
    }

    #[test]
    fn pixiv_js_contains_feature_flags() {
        let js = compile_pixiv_control_panel_js(&PixivControlPanelSettings::default(), "www.pixiv.net").unwrap();
        for k in ["grid_download_button", "auto_expand_manga", "hover_preview", "keyboard_shortcuts", "bookmark_badges",
            "hide_ai_works", "blur_nsfw", "unwrap_jump_links", "hide_premium_upsells", "hide_promos",
            "hide_related_works", "hide_comments"] {
            assert!(js.contains(k), "{k}");
        }
        assert!(js.contains("http:") && js.contains("https:"));
    }

    #[test]
    fn pixiv_compiler_matches_only_pixiv_hosts() {
        let cfg = PixivControlPanelSettings::default();
        assert!(compile_pixiv_control_panel_js(&cfg, "www.pixiv.net").unwrap().contains("arona-px-dl"));
        assert!(compile_pixiv_control_panel_js(&cfg, "example.com").is_none());
    }

    #[test]
    fn host_matching_only_targets_x_and_youtube() {
        assert!(is_x_host("x.com"));
        assert!(is_x_host("mobile.twitter.com"));
        assert!(!is_x_host("example.com"));

        assert!(is_youtube_host("www.youtube.com"));
        assert!(is_youtube_host("m.youtube.com"));
        assert!(!is_youtube_host("notyoutube.com"));
    }

    #[test]
    fn x_and_youtube_compilers_emit_only_on_matching_hosts() {
        let mut x = XControlPanelSettings::default();
        assert!(compile_x_control_panel_js(&x, "example.com").is_none());
        let disabled_js = compile_x_control_panel_js(&x, "x.com").unwrap();
        assert!(disabled_js.contains("__arona_cp_x"));
        x.enabled = true;
        x.full_width_content = true;
        let enabled_js = compile_x_control_panel_js(&x, "x.com").unwrap();
        assert!(enabled_js.contains("hide_grok"));
        assert!(enabled_js.contains("/i/grok"));
        assert!(enabled_js.contains("header[role='banner']"));
        assert!(enabled_js.contains("main[role='main']"));
        assert!(enabled_js.contains("max-width: none !important;"));
        assert!(enabled_js.contains("arona-x-dl"));

        let mut yt = YouTubeControlPanelSettings::default();
        assert!(compile_youtube_control_panel_js(&yt, "example.com").is_none());
        yt.enabled = true;
        let yt_js = compile_youtube_control_panel_js(&yt, "www.youtube.com").unwrap();
        assert!(yt_js.contains("ytd-reel-shelf-renderer"));
        assert!(yt_js.contains("ytp-autonav-toggle-button"));
        assert!(!yt_js.contains("--yt-spec-base-background"));
        yt.oled_mode = true;
        let oled = compile_youtube_control_panel_js(&yt, "www.youtube.com").unwrap();
        assert!(oled.contains("--yt-spec-base-background: #000"));
    }

    #[test]
    fn youtube_panel_extra_tweaks_compile() {
        let mut yt = YouTubeControlPanelSettings::default();
        assert!(yt.clean_share_links, "share-link cleaning is on by default");
        yt.enabled = true;
        yt.hide_watermark = true;
        yt.loop_video = true;
        yt.hide_playlist_panel = true;
        let js = compile_youtube_control_panel_js(&yt, "www.youtube.com").unwrap();
        assert!(js.contains(".ytp-watermark"));
        assert!(js.contains("ytd-playlist-panel-renderer"));
        assert!(js.contains("video.html5-main-video"));
        assert!(js.contains("dataset.aronaLoop"));
        assert!(js.contains("youtu\\.be"), "clipboard hook cleans youtu.be links");
        // Turning the panel off releases the forced loop (only on videos we flagged) and
        // drops the CSS rules again.
        yt.enabled = false;
        let off = compile_youtube_control_panel_js(&yt, "www.youtube.com").unwrap();
        assert!(off.contains("video[data-arona-loop]"));
        assert!(!off.contains(".ytp-watermark"));
        assert!(!off.contains("ytd-playlist-panel-renderer"));
    }

    #[test]
    fn reddit_panel_only_runs_on_reddit() {
        for host in ["reddit.com", "www.reddit.com", "old.reddit.com"] {
            assert!(is_reddit_host(host), "{host}");
        }
        for host in ["notreddit.com", "reddit.com.evil.com", "example.com"] {
            assert!(!is_reddit_host(host), "{host}");
        }
        let mut cfg = RedditControlPanelSettings::default();
        assert!(compile_reddit_control_panel_js(&cfg, "example.com").is_none());
        let off = compile_reddit_control_panel_js(&cfg, "www.reddit.com").unwrap();
        assert!(off.contains("__aronaCpRdCfg = null"));
        assert!(!off.contains("shreddit-ad-post"));
        cfg.enabled = true;
        let on = compile_reddit_control_panel_js(&cfg, "www.reddit.com").unwrap();
        assert!(on.contains("shreddit-ad-post"));
        assert!(!on.contains("#right-sidebar-container"));
        cfg.hide_right_sidebar = true;
        let on = compile_reddit_control_panel_js(&cfg, "old.reddit.com").unwrap();
        assert!(on.contains("#right-sidebar-container"));
    }

    #[test]
    fn youtube_adblock_compiler_targets_youtube_only() {
        assert!(compile_youtube_adblock_js(true, "example.com").is_none());
        let js = compile_youtube_adblock_js(true, "www.youtube.com").unwrap();
        assert!(js.contains("ytd-ad-slot-renderer"));
        assert!(js.contains("ytp-skip-ad-button"));
        assert!(!js.contains("document.hidden"), "ads play in hidden tabs, too");
        assert!(js.contains("startTimer()"));
        assert!(js.contains("stopTimer()"));
    }
}
