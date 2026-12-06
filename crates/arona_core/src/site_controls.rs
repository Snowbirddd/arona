//! Native built-in Control Panels for X (Twitter), YouTube, and Adblock/YouTube Ad-Blocking.
//!
//! Replaces third-party MV3 extensions (`Control Panel for Twitter`, `Control Panel for YouTube`,
//! and AdGuard's YouTube/cosmetic helpers) with persisted, zero-overhead CSS + lightweight DOM
//! observers injected only on matching hosts.

use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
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
            disabled_external_adblockers_profiles: Vec::new(),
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
        }
    }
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
    const tick = () => {
      if (!window.__aronaYtAdOn) return;
      try {
        const player = document.querySelector('.html5-video-player');
        const skip = document.querySelector('.ytp-skip-ad-button, .ytp-ad-skip-button, .ytp-ad-skip-button-modern');
        if (skip) skip.click();
        if (player && player.classList.contains('ad-showing')) {
          const v = player.querySelector('video');
          if (v && Number.isFinite(v.duration) && v.duration > 0) {
            v.muted = true;
            v.currentTime = v.duration;
          }
        }
      } catch (_) {}
    };
    tick();
    new MutationObserver(tick).observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ['class'] });
    setInterval(tick, 750);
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
            "{}\n(() => {{ window.__aronaCpXCfg = null; }})();",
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
      }} catch (_) {{}}
    }};
    if (!window.__aronaCpXInit) {{
      window.__aronaCpXInit = true;
      new MutationObserver(apply).observe(document.documentElement, {{ childList: true, subtree: true }});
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
    Some(format!("{style_js}\n{runtime}"))
}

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
            "{}\n(() => {{ window.__aronaCpYtCfg = null; }})();",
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
      }} catch (_) {{}}
    }};
    if (!window.__aronaCpYtInit) {{
      window.__aronaCpYtInit = true;
      window.addEventListener('yt-navigate-finish', () => setTimeout(apply, 350));
      setTimeout(apply, 800);
    }}
    apply();
  }} catch (_) {{}}
}})();"#
    );
    Some(format!("{style_js}\n{runtime}"))
}

#[cfg(test)]
mod tests {
    use super::*;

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

        let mut yt = YouTubeControlPanelSettings::default();
        assert!(compile_youtube_control_panel_js(&yt, "example.com").is_none());
        yt.enabled = true;
        let yt_js = compile_youtube_control_panel_js(&yt, "www.youtube.com").unwrap();
        assert!(yt_js.contains("ytd-reel-shelf-renderer"));
        assert!(yt_js.contains("ytp-autonav-toggle-button"));
    }

    #[test]
    fn youtube_adblock_compiler_targets_youtube_only() {
        assert!(compile_youtube_adblock_js(true, "example.com").is_none());
        let js = compile_youtube_adblock_js(true, "www.youtube.com").unwrap();
        assert!(js.contains("ytd-ad-slot-renderer"));
        assert!(js.contains("ytp-skip-ad-button"));
    }
}
