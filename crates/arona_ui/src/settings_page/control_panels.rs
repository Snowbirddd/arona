use super::*;
use arona_core::site_controls::{
    RedditControlPanelSettings, XControlPanelSettings, YouTubeControlPanelSettings,
};

fn control_toggle_row(
    id: &'static str,
    label: &'static str,
    desc: &'static str,
    on: bool,
    enabled: bool,
    theme: &SpaceTheme,
    on_toggle: impl Fn(&mut BrowserWindow, &ClickEvent, &mut Window, &mut Context<BrowserWindow>) + 'static,
    cx: &mut Context<BrowserWindow>,
) -> Div {
    if enabled {
        return toggle_row(id, label, desc, on, theme, on_toggle, cx);
    }

    // Disabled rows bypass `toggle_row` / `pill_btn` so they omit `on_click`,
    // avoid hover highlights, and keep the default cursor instead of `cursor_pointer()`.
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .py(px(10.))
        .border_b_1()
        .border_color(subtle_white(0.05))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .text_color(hex_rgba(0xF5F6FA, 0.96))
                        .child(label),
                )
                .when(!desc.is_empty(), |d| {
                    d.child(
                        div()
                            .text_xs()
                            .line_height(px(17.))
                            .text_color(hex_rgba(0xA4A9B6, 0.95))
                            .child(desc),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .flex_none()
                .min_w(px(48.))
                .h(px(28.))
                .px(px(12.))
                .rounded_md()
                .text_xs()
                .cursor_default()
                .when(on, |d| {
                    d.bg(hex_rgba(theme.accent, 0.18))
                        .border_1()
                        .border_color(hex_rgba(theme.accent, 0.55))
                        .text_color(hex_rgba(0xF5F6FA, 1.0))
                })
                .when(!on, |d| {
                    d.bg(hex_rgba(LINEAR_CTRL, 0.9))
                        .border_1()
                        .border_color(subtle_white(0.08))
                        .text_color(hex_rgba(0xC8CDD8, 0.92))
                })
                .child(if on { "On" } else { "Off" }),
        )
}

/// One On/Off row for a YouTube option. `set` flips the field it controls.
fn yt_toggle(
    id: &'static str,
    label: &'static str,
    desc: &'static str,
    on: bool,
    enabled: bool,
    set: fn(&mut YouTubeControlPanelSettings),
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> Div {
    control_toggle_row(
        id,
        label,
        desc,
        on,
        enabled,
        theme,
        move |this, _, _, cx| {
            this.controller
                .update(cx, |c, cx| c.update_youtube_control_panel(set, cx));
        },
        cx,
    )
}

/// One On/Off row for an X option. `set` flips the field it controls.
fn x_toggle(
    id: &'static str,
    label: &'static str,
    desc: &'static str,
    on: bool,
    enabled: bool,
    set: fn(&mut XControlPanelSettings),
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> Div {
    control_toggle_row(
        id,
        label,
        desc,
        on,
        enabled,
        theme,
        move |this, _, _, cx| {
            this.controller
                .update(cx, |c, cx| c.update_x_control_panel(set, cx));
        },
        cx,
    )
}

pub(super) fn render_youtube_control_panel_section(
    win: &BrowserWindow,
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> Div {
    let cfg = win.controller.read(cx).data.youtube_control_panel.clone();
    let on = cfg.enabled;

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section_heading(
            "YouTube Tweaks",
            "Clean up YouTube and change how it plays. Changes apply to open YouTube tabs right away. No extension needed.",
            theme,
        ))
        .child(
            section_card(theme).child(yt_toggle(
                "cpyt-enabled",
                if on { "YouTube Tweaks: On" } else { "YouTube Tweaks: Off" },
                if on {
                    "The options below are applied on YouTube."
                } else {
                    "Nothing below is applied on YouTube. Turn this on to use the options."
                },
                on,
                true,
                |s| s.enabled = !s.enabled,
                theme,
                cx,
            )),
        )
        .child(
            section_card(theme)
                .when(!on, |d| d.opacity(0.55))
                .child(card_title("Appearance", theme))
                .child(yt_toggle(
                    "cpyt-oled",
                    "OLED mode",
                    "Makes YouTube's background pure black. Switches YouTube to its dark theme.",
                    cfg.oled_mode,
                    on,
                    |s| s.oled_mode = !s.oled_mode,
                    theme,
                    cx,
                )),
        )
        .child(
            section_card(theme)
                .when(!on, |d| d.opacity(0.55))
                .child(card_title("Home and recommendations", theme))
                .child(yt_toggle(
                    "cpyt-shorts",
                    "Hide Shorts",
                    "Removes Shorts from feeds and search results, and the Shorts link in the sidebar.",
                    cfg.hide_shorts,
                    on,
                    |s| s.hide_shorts = !s.hide_shorts,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-home",
                    "Hide the home feed",
                    "Hides the recommended videos on the YouTube home page.",
                    cfg.hide_home_feed,
                    on,
                    |s| s.hide_home_feed = !s.hide_home_feed,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-related",
                    "Hide suggested videos next to a video",
                    "Hides the \"Up next\" list on the right of the watch page.",
                    cfg.hide_related_videos,
                    on,
                    |s| s.hide_related_videos = !s.hide_related_videos,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-mixes",
                    "Hide Mixes and radio playlists",
                    "Removes the playlists YouTube makes for you from feeds and the sidebar.",
                    cfg.hide_mixes,
                    on,
                    |s| s.hide_mixes = !s.hide_mixes,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-playables",
                    "Hide Playables",
                    "Hides the mini-game cards in feeds.",
                    cfg.hide_playables,
                    on,
                    |s| s.hide_playables = !s.hide_playables,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-merch",
                    "Hide merch, tickets and paid promotions",
                    "Hides merch and ticket shelves, members-only cards and paid promotion labels.",
                    cfg.hide_merch_and_promotions,
                    on,
                    |s| s.hide_merch_and_promotions = !s.hide_merch_and_promotions,
                    theme,
                    cx,
                )),
        )
        .child(
            section_card(theme)
                .when(!on, |d| d.opacity(0.55))
                .child(card_title("Watching a video", theme))
                .child(yt_toggle(
                    "cpyt-autoplay",
                    "Turn off autoplay",
                    "Stops YouTube from starting the next video by itself.",
                    cfg.disable_autoplay,
                    on,
                    |s| s.disable_autoplay = !s.disable_autoplay,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-theater",
                    "Open videos in theater mode",
                    "Switches the player to the wide layout when you open a video.",
                    cfg.theater_mode_default,
                    on,
                    |s| s.theater_mode_default = !s.theater_mode_default,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-endcards",
                    "Hide end screens and info cards",
                    "Removes the video suggestions at the end and the small cards in the corner.",
                    cfg.hide_end_cards,
                    on,
                    |s| s.hide_end_cards = !s.hide_end_cards,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-comments",
                    "Hide comments",
                    "Hides the comments under videos.",
                    cfg.hide_comments,
                    on,
                    |s| s.hide_comments = !s.hide_comments,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-chat",
                    "Hide live chat",
                    "Hides the chat next to live streams and premieres.",
                    cfg.hide_live_chat,
                    on,
                    |s| s.hide_live_chat = !s.hide_live_chat,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-ai",
                    "Hide AI summaries and the Ask button",
                    "Removes the AI-written summaries and the Ask button.",
                    cfg.hide_ai_summaries,
                    on,
                    |s| s.hide_ai_summaries = !s.hide_ai_summaries,
                    theme,
                    cx,
                )),
        )
}

pub(super) fn render_x_control_panel_section(
    win: &BrowserWindow,
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> Div {
    let cfg = win.controller.read(cx).data.x_control_panel.clone();
    let on = cfg.enabled;

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section_heading(
            "X (Twitter) Tweaks",
            "Make X quieter and easier to read. Changes apply to open X tabs right away. No extension needed.",
            theme,
        ))
        .child(
            section_card(theme).child(x_toggle(
                "cpx-enabled",
                if on { "X Tweaks: On" } else { "X Tweaks: Off" },
                if on {
                    "The options below are applied on X."
                } else {
                    "Nothing below is applied on X. Turn this on to use the options."
                },
                on,
                true,
                |s| s.enabled = !s.enabled,
                theme,
                cx,
            )),
        )
        .child(
            section_card(theme)
                .when(!on, |d| d.opacity(0.55))
                .child(card_title("Timeline", theme))
                .child(x_toggle(
                    "cpx-following",
                    "Open the Following timeline",
                    "Shows posts from people you follow, newest first, instead of \"For you\".",
                    cfg.default_to_following,
                    on,
                    |s| s.default_to_following = !s.default_to_following,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-foryou",
                    "Hide the \"For you\" tab",
                    "Removes the recommended timeline from the top of the home page.",
                    cfg.hide_for_you_timeline,
                    on,
                    |s| s.hide_for_you_timeline = !s.hide_for_you_timeline,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-promoted",
                    "Hide ads",
                    "Hides promoted posts in timelines and replies.",
                    cfg.hide_promoted_tweets,
                    on,
                    |s| s.hide_promoted_tweets = !s.hide_promoted_tweets,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-wtf",
                    "Hide \"Who to follow\"",
                    "Hides the suggested accounts in timelines and the sidebar.",
                    cfg.hide_who_to_follow,
                    on,
                    |s| s.hide_who_to_follow = !s.hide_who_to_follow,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-grok",
                    "Hide Grok",
                    "Hides the Grok link, its panel and the AI buttons in posts.",
                    cfg.hide_grok,
                    on,
                    |s| s.hide_grok = !s.hide_grok,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-premium",
                    "Hide Premium offers",
                    "Hides \"Subscribe to Premium\" cards and the Verified Orgs and Jobs links.",
                    cfg.hide_premium_upsells,
                    on,
                    |s| s.hide_premium_upsells = !s.hide_premium_upsells,
                    theme,
                    cx,
                )),
        )
        .child(
            section_card(theme)
                .when(!on, |d| d.opacity(0.55))
                .child(card_title("Sidebars and menus", theme))
                .child(x_toggle(
                    "cpx-sidebar",
                    "Hide trends on the right",
                    "Hides \"What's happening\", news and trending topics.",
                    cfg.hide_sidebar_content,
                    on,
                    |s| s.hide_sidebar_content = !s.hide_sidebar_content,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-explore",
                    "Hide the Explore link",
                    "Removes Explore from the menu on the left.",
                    cfg.hide_explore_nav,
                    on,
                    |s| s.hide_explore_nav = !s.hide_explore_nav,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-communities",
                    "Hide the Communities link",
                    "Removes Communities from the menu on the left.",
                    cfg.hide_communities_nav,
                    on,
                    |s| s.hide_communities_nav = !s.hide_communities_nav,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-chat",
                    "Hide the Messages box",
                    "Hides the small messages panel in the bottom-right corner.",
                    cfg.hide_chat_drawer,
                    on,
                    |s| s.hide_chat_drawer = !s.hide_chat_drawer,
                    theme,
                    cx,
                )),
        )
        .child(
            section_card(theme)
                .when(!on, |d| d.opacity(0.55))
                .child(card_title("Posts and videos", theme))
                .child(x_toggle(
                    "cpx-views",
                    "Hide view counts",
                    "Removes the view counter under posts.",
                    cfg.hide_views,
                    on,
                    |s| s.hide_views = !s.hide_views,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-metrics",
                    "Hide all counters",
                    "Hides the reply, repost, like and bookmark counts on posts.",
                    cfg.hide_metrics,
                    on,
                    |s| s.hide_metrics = !s.hide_metrics,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-loop",
                    "Stop videos from looping",
                    "Videos play once instead of repeating.",
                    cfg.disable_video_looping,
                    on,
                    |s| s.disable_video_looping = !s.disable_video_looping,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-fullwidth",
                    "Wide timeline",
                    "Hides the right column and gives the timeline the extra space.",
                    cfg.full_width_content,
                    on,
                    |s| s.full_width_content = !s.full_width_content,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-cleanlinks",
                    "Clean copied post links",
                    "Removes the tracking part (?s=… and &t=…) when you copy a link to a post.",
                    cfg.clean_tweet_links,
                    on,
                    |s| s.clean_tweet_links = !s.clean_tweet_links,
                    theme,
                    cx,
                )),
        )
}

/// One On/Off row for a Reddit option. `set` flips the field it controls.
fn reddit_toggle(
    id: &'static str,
    label: &'static str,
    desc: &'static str,
    on: bool,
    enabled: bool,
    set: fn(&mut RedditControlPanelSettings),
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> Div {
    control_toggle_row(
        id,
        label,
        desc,
        on,
        enabled,
        theme,
        move |this, _, _, cx| {
            this.controller
                .update(cx, |c, cx| c.update_reddit_control_panel(set, cx));
        },
        cx,
    )
}

pub(super) fn render_reddit_control_panel_section(
    win: &BrowserWindow,
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> Div {
    let cfg = win.controller.read(cx).data.reddit_control_panel.clone();
    let on = cfg.enabled;

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section_heading(
            "Reddit Tweaks",
            "Make Reddit calmer. Changes apply to open Reddit tabs. Reload a tab if something stays visible. No extension needed.",
            theme,
        ))
        .child(
            section_card(theme).child(reddit_toggle(
                "cprd-enabled",
                if on { "Reddit Tweaks: On" } else { "Reddit Tweaks: Off" },
                if on {
                    "The options below are applied on Reddit."
                } else {
                    "Nothing below is applied on Reddit. Turn this on to use the options."
                },
                on,
                true,
                |s| s.enabled = !s.enabled,
                theme,
                cx,
            )),
        )
        .child(
            section_card(theme)
                .when(!on, |d| d.opacity(0.55))
                .child(card_title("Feed", theme))
                .child(reddit_toggle(
                    "cprd-ads",
                    "Hide ads",
                    "Hides promoted posts and ads in feeds and comments.",
                    cfg.hide_ads,
                    on,
                    |s| s.hide_ads = !s.hide_ads,
                    theme,
                    cx,
                ))
                .child(reddit_toggle(
                    "cprd-recs",
                    "Hide recommendations",
                    "Hides suggested posts and communities.",
                    cfg.hide_recommendations,
                    on,
                    |s| s.hide_recommendations = !s.hide_recommendations,
                    theme,
                    cx,
                ))
                .child(reddit_toggle(
                    "cprd-trending",
                    "Hide trending",
                    "Hides the popular carousel and trending searches.",
                    cfg.hide_trending,
                    on,
                    |s| s.hide_trending = !s.hide_trending,
                    theme,
                    cx,
                ))
                .child(reddit_toggle(
                    "cprd-ai",
                    "Hide AI Answers",
                    "Hides the links to Reddit Answers.",
                    cfg.hide_ai_answers,
                    on,
                    |s| s.hide_ai_answers = !s.hide_ai_answers,
                    theme,
                    cx,
                )),
        )
        .child(
            section_card(theme)
                .when(!on, |d| d.opacity(0.55))
                .child(card_title("Layout", theme))
                .child(reddit_toggle(
                    "cprd-rightbar",
                    "Hide the right sidebar",
                    "Hides community info and recent posts.",
                    cfg.hide_right_sidebar,
                    on,
                    |s| s.hide_right_sidebar = !s.hide_right_sidebar,
                    theme,
                    cx,
                ))
                .child(reddit_toggle(
                    "cprd-leftbar",
                    "Hide the left sidebar",
                    "Hides the menu of feeds and communities.",
                    cfg.hide_left_sidebar,
                    on,
                    |s| s.hide_left_sidebar = !s.hide_left_sidebar,
                    theme,
                    cx,
                ))
                .child(reddit_toggle(
                    "cprd-wide",
                    "Wide feed",
                    "Lets posts use more of the window.",
                    cfg.wide_feed,
                    on,
                    |s| s.wide_feed = !s.wide_feed,
                    theme,
                    cx,
                ))
                .child(reddit_toggle(
                    "cprd-chat",
                    "Hide chat",
                    "Hides the chat button and chat window.",
                    cfg.hide_chat,
                    on,
                    |s| s.hide_chat = !s.hide_chat,
                    theme,
                    cx,
                ))
                .child(reddit_toggle(
                    "cprd-promos",
                    "Hide Premium, games and achievements",
                    "Hides the links and banners for these.",
                    cfg.hide_promos,
                    on,
                    |s| s.hide_promos = !s.hide_promos,
                    theme,
                    cx,
                )),
        )
        .child(
            section_card(theme)
                .when(!on, |d| d.opacity(0.55))
                .child(card_title("Browsing", theme))
                .child(reddit_toggle(
                    "cprd-popups",
                    "Hide \"open in app\" popups",
                    "Hides prompts to switch to the Reddit app.",
                    cfg.dismiss_app_popups,
                    on,
                    |s| s.dismiss_app_popups = !s.dismiss_app_popups,
                    theme,
                    cx,
                ))
                .child(reddit_toggle(
                    "cprd-autoplay",
                    "Stop videos from playing by themselves",
                    "Videos start when you press play.",
                    cfg.disable_autoplay,
                    on,
                    |s| s.disable_autoplay = !s.disable_autoplay,
                    theme,
                    cx,
                ))
                .child(reddit_toggle(
                    "cprd-counts",
                    "Hide vote and comment counts",
                    "Hides the numbers on posts and comments.",
                    cfg.hide_counts,
                    on,
                    |s| s.hide_counts = !s.hide_counts,
                    theme,
                    cx,
                ))
                .child(reddit_toggle(
                    "cprd-links",
                    "Clean copied links",
                    "Removes tracking parts from Reddit links you copy.",
                    cfg.clean_links,
                    on,
                    |s| s.clean_links = !s.clean_links,
                    theme,
                    cx,
                ))
                .child(reddit_toggle(
                    "cprd-old",
                    "Always use old.reddit.com",
                    "Opens the classic layout. Most switches above are made for the new one.",
                    cfg.use_old_reddit,
                    on,
                    |s| s.use_old_reddit = !s.use_old_reddit,
                    theme,
                    cx,
                )),
        )
}
