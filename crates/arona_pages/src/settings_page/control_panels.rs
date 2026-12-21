use crate::theme_util::spx;
use crate::theme_util::ink;
use super::*;
use arona_core::site_controls::{
    PixivControlPanelSettings, RedditControlPanelSettings, XControlPanelSettings, YouTubeControlPanelSettings,
};

struct PanelToggle<T: 'static> {
    id: &'static str,
    label: &'static str,
    desc: &'static str,
    get: fn(&T) -> bool,
    toggle: fn(&mut T),
}

fn control_toggle_row(
    id: &'static str,
    label: &'static str,
    desc: &'static str,
    on: bool,
    enabled: bool,
    theme: &SpaceTheme,
    on_toggle: impl Fn(&mut PagesView, &ClickEvent, &mut Window, &mut Context<PagesView>) + 'static,
    cx: &mut Context<PagesView>,
) -> Div {
    if enabled {
        return toggle_row(id, label, desc, on, theme, on_toggle, cx);
    }

    // Disabled rows omit `on_click`, hover highlights, and `cursor_pointer()`.
    super::focus_match(
        label,
        theme,
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .py(px(10.))
            .border_b_1()
            .border_color(chrome().line(0.05))
            .child(row_text(label.into(), desc.into()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_none()
                    .min_w(px(48.))
                    .h(spx(chrome().pill_h))
                    .px(px(12.))
                    .rounded(px(chrome().pill_r))
                    .text_xs()
                    .cursor_default()
                    .when(on, |d| {
                        d.bg(hex_rgba(theme.accent, 0.18))
                            .border_1()
                            .border_color(hex_rgba(theme.accent, 0.55))
                            .text_color(hex_rgba(ink(0xF5F6FA, false), 1.0))
                    })
                    .when(!on, |d| {
                        d.bg(hex_rgba(linear_ctrl(), 0.9))
                            .border_1()
                            .border_color(subtle_white(0.08))
                            .text_color(hex_rgba(ink(0xC8CDD8, true), 0.92))
                    })
                    .child(if on { "On" } else { "Off" }),
            ),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_panel_section<T: 'static>(
    title: &'static str,
    subtitle: &'static str,
    master_id: &'static str,
    master_on_label: &'static str,
    master_off_label: &'static str,
    master_on_desc: &'static str,
    master_off_desc: &'static str,
    cfg: &T,
    is_enabled: fn(&T) -> bool,
    toggle_enabled: fn(&mut T),
    groups: &[(&'static str, &[PanelToggle<T>])],
    update: fn(&mut BrowserController, fn(&mut T), &mut Context<BrowserController>),
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Div {
    let on = is_enabled(cfg);
    let mut root = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section_heading(title, subtitle, theme))
        .child(
            section_card(theme).child(control_toggle_row(
                master_id,
                if on { master_on_label } else { master_off_label },
                if on { master_on_desc } else { master_off_desc },
                on,
                true,
                theme,
                move |this, _, _, cx| {
                    this.controller
                        .update(cx, |c, cx| update(c, toggle_enabled, cx));
                },
                cx,
            )),
        );

    for (group_title, items) in groups {
        let mut card = section_card(theme)
            .when(!on, |d| d.opacity(0.55))
            .child(card_title(group_title, theme));
        for item in *items {
            let toggle = item.toggle;
            card = card.child(control_toggle_row(
                item.id,
                item.label,
                item.desc,
                (item.get)(cfg),
                on,
                theme,
                move |this, _, _, cx| {
                    this.controller.update(cx, |c, cx| update(c, toggle, cx));
                },
                cx,
            ));
        }
        root = root.child(card);
    }
    root
}

const YT_APPEARANCE: &[PanelToggle<YouTubeControlPanelSettings>] = &[PanelToggle {
    id: "cpyt-oled",
    label: "OLED mode",
    desc: "Makes YouTube's background pure black. Switches YouTube to its dark theme.",
    get: |s| s.oled_mode,
    toggle: |s| s.oled_mode = !s.oled_mode,
}];

const YT_HOME: &[PanelToggle<YouTubeControlPanelSettings>] = &[
    PanelToggle { id: "cpyt-shorts", label: "Hide Shorts", desc: "Removes Shorts from feeds and search results, and the Shorts link in the sidebar.", get: |s| s.hide_shorts, toggle: |s| s.hide_shorts = !s.hide_shorts },
    PanelToggle { id: "cpyt-home", label: "Hide the home feed", desc: "Hides the recommended videos on the YouTube home page.", get: |s| s.hide_home_feed, toggle: |s| s.hide_home_feed = !s.hide_home_feed },
    PanelToggle { id: "cpyt-related", label: "Hide suggested videos next to a video", desc: "Hides the \"Up next\" list on the right of the watch page.", get: |s| s.hide_related_videos, toggle: |s| s.hide_related_videos = !s.hide_related_videos },
    PanelToggle { id: "cpyt-mixes", label: "Hide Mixes and radio playlists", desc: "Removes the playlists YouTube makes for you from feeds and the sidebar.", get: |s| s.hide_mixes, toggle: |s| s.hide_mixes = !s.hide_mixes },
    PanelToggle { id: "cpyt-playables", label: "Hide Playables", desc: "Hides the mini-game cards in feeds.", get: |s| s.hide_playables, toggle: |s| s.hide_playables = !s.hide_playables },
    PanelToggle { id: "cpyt-merch", label: "Hide merch, tickets and paid promotions", desc: "Hides merch and ticket shelves, members-only cards and paid promotion labels.", get: |s| s.hide_merch_and_promotions, toggle: |s| s.hide_merch_and_promotions = !s.hide_merch_and_promotions },
];

const YT_WATCH: &[PanelToggle<YouTubeControlPanelSettings>] = &[
    PanelToggle { id: "cpyt-autoplay", label: "Turn off autoplay", desc: "Stops YouTube from starting the next video by itself.", get: |s| s.disable_autoplay, toggle: |s| s.disable_autoplay = !s.disable_autoplay },
    PanelToggle { id: "cpyt-theater", label: "Open videos in theater mode", desc: "Switches the player to the wide layout when you open a video.", get: |s| s.theater_mode_default, toggle: |s| s.theater_mode_default = !s.theater_mode_default },
    PanelToggle { id: "cpyt-loop", label: "Loop the current video", desc: "Restarts the video when it ends, instead of moving on to the next one.", get: |s| s.loop_video, toggle: |s| s.loop_video = !s.loop_video },
    PanelToggle { id: "cpyt-endcards", label: "Hide end screens and info cards", desc: "Removes the video suggestions at the end and the small cards in the corner.", get: |s| s.hide_end_cards, toggle: |s| s.hide_end_cards = !s.hide_end_cards },
    PanelToggle { id: "cpyt-playlistpanel", label: "Hide the playlist panel", desc: "Hides the playlist list on the right of the player when you play a playlist.", get: |s| s.hide_playlist_panel, toggle: |s| s.hide_playlist_panel = !s.hide_playlist_panel },
    PanelToggle { id: "cpyt-watermark", label: "Hide channel watermarks", desc: "Removes the small channel logo that shows in the corner of the player.", get: |s| s.hide_watermark, toggle: |s| s.hide_watermark = !s.hide_watermark },
    PanelToggle { id: "cpyt-comments", label: "Hide comments", desc: "Hides the comments under videos.", get: |s| s.hide_comments, toggle: |s| s.hide_comments = !s.hide_comments },
    PanelToggle { id: "cpyt-chat", label: "Hide live chat", desc: "Hides the chat next to live streams and premieres.", get: |s| s.hide_live_chat, toggle: |s| s.hide_live_chat = !s.hide_live_chat },
    PanelToggle { id: "cpyt-ai", label: "Hide AI summaries and the Ask button", desc: "Removes the AI-written summaries and the Ask button.", get: |s| s.hide_ai_summaries, toggle: |s| s.hide_ai_summaries = !s.hide_ai_summaries },
];

const YT_SHARE: &[PanelToggle<YouTubeControlPanelSettings>] = &[
    PanelToggle { id: "cpyt-cleanlinks", label: "Clean copied links", desc: "Removes the tracking part (?si=… and utm tags) when you copy a YouTube link.", get: |s| s.clean_share_links, toggle: |s| s.clean_share_links = !s.clean_share_links },
];

pub(super) fn render_youtube_control_panel_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Div {
    let cfg = win.controller.read(cx).data.youtube_control_panel.clone();
    render_panel_section(
        "YouTube Tweaks",
        "Clean up YouTube and change how it plays. Changes apply to open YouTube tabs right away. No extension needed.",
        "cpyt-enabled",
        "YouTube Tweaks: On",
        "YouTube Tweaks: Off",
        "The options below are applied on YouTube.",
        "Nothing below is applied on YouTube. Turn this on to use the options.",
        &cfg,
        |s| s.enabled,
        |s| s.enabled = !s.enabled,
        &[
            ("Appearance", YT_APPEARANCE),
            ("Home and recommendations", YT_HOME),
            ("Watching a video", YT_WATCH),
            ("Sharing", YT_SHARE),
        ],
        BrowserController::update_youtube_control_panel,
        theme,
        cx,
    )
}

const X_TIMELINE: &[PanelToggle<XControlPanelSettings>] = &[
    PanelToggle { id: "cpx-following", label: "Open the Following timeline", desc: "Shows posts from people you follow, newest first, instead of \"For you\".", get: |s| s.default_to_following, toggle: |s| s.default_to_following = !s.default_to_following },
    PanelToggle { id: "cpx-foryou", label: "Hide the \"For you\" tab", desc: "Removes the recommended timeline from the top of the home page.", get: |s| s.hide_for_you_timeline, toggle: |s| s.hide_for_you_timeline = !s.hide_for_you_timeline },
    PanelToggle { id: "cpx-promoted", label: "Hide ads", desc: "Hides promoted posts in timelines and replies.", get: |s| s.hide_promoted_tweets, toggle: |s| s.hide_promoted_tweets = !s.hide_promoted_tweets },
    PanelToggle { id: "cpx-wtf", label: "Hide \"Who to follow\"", desc: "Hides the suggested accounts in timelines and the sidebar.", get: |s| s.hide_who_to_follow, toggle: |s| s.hide_who_to_follow = !s.hide_who_to_follow },
    PanelToggle { id: "cpx-grok", label: "Hide Grok", desc: "Hides the Grok link, its panel and the AI buttons in posts.", get: |s| s.hide_grok, toggle: |s| s.hide_grok = !s.hide_grok },
    PanelToggle { id: "cpx-premium", label: "Hide Premium offers", desc: "Hides \"Subscribe to Premium\" cards and the Verified Orgs and Jobs links.", get: |s| s.hide_premium_upsells, toggle: |s| s.hide_premium_upsells = !s.hide_premium_upsells },
];

const X_SIDEBARS: &[PanelToggle<XControlPanelSettings>] = &[
    PanelToggle { id: "cpx-sidebar", label: "Hide trends on the right", desc: "Hides \"What's happening\", news and trending topics.", get: |s| s.hide_sidebar_content, toggle: |s| s.hide_sidebar_content = !s.hide_sidebar_content },
    PanelToggle { id: "cpx-explore", label: "Hide the Explore link", desc: "Removes Explore from the menu on the left.", get: |s| s.hide_explore_nav, toggle: |s| s.hide_explore_nav = !s.hide_explore_nav },
    PanelToggle { id: "cpx-communities", label: "Hide the Communities link", desc: "Removes Communities from the menu on the left.", get: |s| s.hide_communities_nav, toggle: |s| s.hide_communities_nav = !s.hide_communities_nav },
    PanelToggle { id: "cpx-chat", label: "Hide the Messages box", desc: "Hides the small messages panel in the bottom-right corner.", get: |s| s.hide_chat_drawer, toggle: |s| s.hide_chat_drawer = !s.hide_chat_drawer },
];

const X_POSTS: &[PanelToggle<XControlPanelSettings>] = &[
    PanelToggle { id: "cpx-views", label: "Hide view counts", desc: "Removes the view counter under posts.", get: |s| s.hide_views, toggle: |s| s.hide_views = !s.hide_views },
    PanelToggle { id: "cpx-metrics", label: "Hide all counters", desc: "Hides the reply, repost, like and bookmark counts on posts.", get: |s| s.hide_metrics, toggle: |s| s.hide_metrics = !s.hide_metrics },
    PanelToggle { id: "cpx-loop", label: "Stop videos from looping", desc: "Videos play once instead of repeating.", get: |s| s.disable_video_looping, toggle: |s| s.disable_video_looping = !s.disable_video_looping },
    PanelToggle { id: "cpx-download", label: "Download button for videos and GIFs", desc: "Adds a download button to the row of buttons under a post with a video or GIF. GIFs save as MP4.", get: |s| s.download_media, toggle: |s| s.download_media = !s.download_media },
    PanelToggle { id: "cpx-fullwidth", label: "Wide timeline", desc: "Hides the right column and gives the timeline the extra space.", get: |s| s.full_width_content, toggle: |s| s.full_width_content = !s.full_width_content },
    PanelToggle { id: "cpx-cleanlinks", label: "Clean copied post links", desc: "Removes the tracking part (?s=… and &t=…) when you copy a link to a post.", get: |s| s.clean_tweet_links, toggle: |s| s.clean_tweet_links = !s.clean_tweet_links },
];

pub(super) fn render_x_control_panel_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Div {
    let cfg = win.controller.read(cx).data.x_control_panel.clone();
    render_panel_section(
        "X (Twitter) Tweaks",
        "Make X quieter and easier to read. Changes apply to open X tabs right away. No extension needed.",
        "cpx-enabled",
        "X Tweaks: On",
        "X Tweaks: Off",
        "The options below are applied on X.",
        "Nothing below is applied on X. Turn this on to use the options.",
        &cfg,
        |s| s.enabled,
        |s| s.enabled = !s.enabled,
        &[
            ("Timeline", X_TIMELINE),
            ("Sidebars and menus", X_SIDEBARS),
            ("Posts and videos", X_POSTS),
        ],
        BrowserController::update_x_control_panel,
        theme,
        cx,
    )
}

const REDDIT_FEED: &[PanelToggle<RedditControlPanelSettings>] = &[
    PanelToggle { id: "cprd-ads", label: "Hide ads", desc: "Hides promoted posts and ads in feeds and comments.", get: |s| s.hide_ads, toggle: |s| s.hide_ads = !s.hide_ads },
    PanelToggle { id: "cprd-recs", label: "Hide recommendations", desc: "Hides suggested posts and communities.", get: |s| s.hide_recommendations, toggle: |s| s.hide_recommendations = !s.hide_recommendations },
    PanelToggle { id: "cprd-trending", label: "Hide trending", desc: "Hides the popular carousel and trending searches.", get: |s| s.hide_trending, toggle: |s| s.hide_trending = !s.hide_trending },
    PanelToggle { id: "cprd-ai", label: "Hide AI Answers", desc: "Hides the links to Reddit Answers.", get: |s| s.hide_ai_answers, toggle: |s| s.hide_ai_answers = !s.hide_ai_answers },
];

const REDDIT_LAYOUT: &[PanelToggle<RedditControlPanelSettings>] = &[
    PanelToggle { id: "cprd-rightbar", label: "Hide the right sidebar", desc: "Hides community info and recent posts.", get: |s| s.hide_right_sidebar, toggle: |s| s.hide_right_sidebar = !s.hide_right_sidebar },
    PanelToggle { id: "cprd-leftbar", label: "Hide the left sidebar", desc: "Hides the menu of feeds and communities.", get: |s| s.hide_left_sidebar, toggle: |s| s.hide_left_sidebar = !s.hide_left_sidebar },
    PanelToggle { id: "cprd-wide", label: "Wide feed", desc: "Lets posts use more of the window.", get: |s| s.wide_feed, toggle: |s| s.wide_feed = !s.wide_feed },
    PanelToggle { id: "cprd-chat", label: "Hide chat", desc: "Hides the chat button and chat window.", get: |s| s.hide_chat, toggle: |s| s.hide_chat = !s.hide_chat },
    PanelToggle { id: "cprd-promos", label: "Hide Premium, games and achievements", desc: "Hides the links and banners for these.", get: |s| s.hide_promos, toggle: |s| s.hide_promos = !s.hide_promos },
];

const REDDIT_BROWSING: &[PanelToggle<RedditControlPanelSettings>] = &[
    PanelToggle { id: "cprd-popups", label: "Hide \"open in app\" popups", desc: "Hides prompts to switch to the Reddit app.", get: |s| s.dismiss_app_popups, toggle: |s| s.dismiss_app_popups = !s.dismiss_app_popups },
    PanelToggle { id: "cprd-autoplay", label: "Stop videos from playing by themselves", desc: "Videos start when you press play.", get: |s| s.disable_autoplay, toggle: |s| s.disable_autoplay = !s.disable_autoplay },
    PanelToggle { id: "cprd-counts", label: "Hide vote and comment counts", desc: "Hides the numbers on posts and comments.", get: |s| s.hide_counts, toggle: |s| s.hide_counts = !s.hide_counts },
    PanelToggle { id: "cprd-links", label: "Clean copied links", desc: "Removes tracking parts from Reddit links you copy.", get: |s| s.clean_links, toggle: |s| s.clean_links = !s.clean_links },
    PanelToggle { id: "cprd-old", label: "Always use old.reddit.com", desc: "Opens the classic layout. Most switches above are made for the new one.", get: |s| s.use_old_reddit, toggle: |s| s.use_old_reddit = !s.use_old_reddit },
];

const PIXIV_ART: &[PanelToggle<PixivControlPanelSettings>] = &[
    PanelToggle { id: "cppx-download", label: "Download button on artworks", desc: "Adds a Download button on artwork pages. Shift+click on a multi-page work saves only the page in view. Animations save as a zip of frames.", get: |s| s.download_button, toggle: |s| s.download_button = !s.download_button },
    PanelToggle { id: "cppx-griddl", label: "Quick download on thumbnails", desc: "Shows a small download icon when you hover a thumbnail on Home, Search, Bookmarks and artist pages.", get: |s| s.grid_download_button, toggle: |s| s.grid_download_button = !s.grid_download_button },
    PanelToggle { id: "cppx-expand", label: "Expand multi-page works", desc: "Clicks \"See all\" for you on artwork pages.", get: |s| s.auto_expand_manga, toggle: |s| s.auto_expand_manga = !s.auto_expand_manga },
    PanelToggle { id: "cppx-preview", label: "Hover preview", desc: "Shows a larger preview when you hover a thumbnail. Scroll the mouse wheel to flip pages. Off by default.", get: |s| s.hover_preview, toggle: |s| s.hover_preview = !s.hover_preview },
    PanelToggle { id: "cppx-keys", label: "Keyboard shortcuts", desc: "On artwork pages: D download, B bookmark, Left/Right previous or next page, F fit to width.", get: |s| s.keyboard_shortcuts, toggle: |s| s.keyboard_shortcuts = !s.keyboard_shortcuts },
];

const PIXIV_BROWSE: &[PanelToggle<PixivControlPanelSettings>] = &[
    PanelToggle { id: "cppx-badges", label: "Bookmark counts on thumbnails", desc: "Shows a star with the bookmark count. Loaded slowly in the background to avoid Pixiv limits.", get: |s| s.bookmark_badges, toggle: |s| s.bookmark_badges = !s.bookmark_badges },
    PanelToggle { id: "cppx-noai", label: "Hide AI-generated works", desc: "Hides thumbnails marked as AI-generated.", get: |s| s.hide_ai_works, toggle: |s| s.hide_ai_works = !s.hide_ai_works },
    PanelToggle { id: "cppx-nsfw", label: "Blur R-18 thumbnails", desc: "Blurs R-18 and R-18G thumbnails until you hover them.", get: |s| s.blur_nsfw, toggle: |s| s.blur_nsfw = !s.blur_nsfw },
    PanelToggle { id: "cppx-jump", label: "Open external links directly", desc: "Skips Pixiv's link warning page (http and https links only).", get: |s| s.unwrap_jump_links, toggle: |s| s.unwrap_jump_links = !s.unwrap_jump_links },
];

const PIXIV_DECLUTTER: &[PanelToggle<PixivControlPanelSettings>] = &[
    PanelToggle { id: "cppx-premium", label: "Hide Premium promos", desc: "Hides Pixiv Premium banners and links.", get: |s| s.hide_premium_upsells, toggle: |s| s.hide_premium_upsells = !s.hide_premium_upsells },
    PanelToggle { id: "cppx-promos", label: "Hide ads and shop promos", desc: "Hides ads and BOOTH, FANBOX and Request promos.", get: |s| s.hide_promos, toggle: |s| s.hide_promos = !s.hide_promos },
    PanelToggle { id: "cppx-related", label: "Hide Related Works", desc: "Hides the Related Works section on artwork pages.", get: |s| s.hide_related_works, toggle: |s| s.hide_related_works = !s.hide_related_works },
    PanelToggle { id: "cppx-comments", label: "Hide comments", desc: "Hides the comments section on artwork pages.", get: |s| s.hide_comments, toggle: |s| s.hide_comments = !s.hide_comments },
];

/// `(section, label, desc)` for every site tweak toggle, for the Settings search.
pub(super) fn search_index() -> Vec<(SettingsSection, &'static str, &'static str)> {
    fn rows<T>(sec: SettingsSection, groups: &[&[PanelToggle<T>]]) -> Vec<(SettingsSection, &'static str, &'static str)> {
        groups.iter().flat_map(|g| g.iter()).map(|t| (sec, t.label, t.desc)).collect()
    }
    let mut v = rows(SettingsSection::ControlPanelYouTube, &[YT_APPEARANCE, YT_HOME, YT_WATCH, YT_SHARE]);
    v.extend(rows(SettingsSection::ControlPanelX, &[X_TIMELINE, X_SIDEBARS, X_POSTS]));
    v.extend(rows(SettingsSection::ControlPanelReddit, &[REDDIT_FEED, REDDIT_LAYOUT, REDDIT_BROWSING]));
    v.extend(rows(SettingsSection::ControlPanelPixiv, &[PIXIV_ART, PIXIV_BROWSE, PIXIV_DECLUTTER]));
    v
}

pub(super) fn render_pixiv_control_panel_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Div {
    let cfg = win.controller.read(cx).data.pixiv_control_panel.clone();
    render_panel_section(
        "Pixiv Tweaks",
        "Download artworks, browse faster and declutter Pixiv. Reload open Pixiv tabs after changing. No extension needed.",
        "cppx-enabled",
        "Pixiv Tweaks: On",
        "Pixiv Tweaks: Off",
        "The options below are applied on Pixiv.",
        "Nothing below is applied on Pixiv. Turn this on to use the options.",
        &cfg,
        |s| s.enabled,
        |s| s.enabled = !s.enabled,
        &[
            ("Artworks & Downloads", PIXIV_ART),
            ("Browsing & Filtering", PIXIV_BROWSE),
            ("Declutter", PIXIV_DECLUTTER),
        ],
        BrowserController::update_pixiv_control_panel,
        theme,
        cx,
    )
}

pub(super) fn render_reddit_control_panel_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Div {
    let cfg = win.controller.read(cx).data.reddit_control_panel.clone();
    render_panel_section(
        "Reddit Tweaks",
        "Make Reddit calmer. Changes apply to open Reddit tabs. Reload a tab if something stays visible. No extension needed.",
        "cprd-enabled",
        "Reddit Tweaks: On",
        "Reddit Tweaks: Off",
        "The options below are applied on Reddit.",
        "Nothing below is applied on Reddit. Turn this on to use the options.",
        &cfg,
        |s| s.enabled,
        |s| s.enabled = !s.enabled,
        &[
            ("Feed", REDDIT_FEED),
            ("Layout", REDDIT_LAYOUT),
            ("Browsing", REDDIT_BROWSING),
        ],
        BrowserController::update_reddit_control_panel,
        theme,
        cx,
    )
}

