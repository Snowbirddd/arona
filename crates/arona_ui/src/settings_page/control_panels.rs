use super::*;
use arona_core::site_controls::{XControlPanelSettings, YouTubeControlPanelSettings};

/// One On/Off row for a YouTube option. `set` flips the field it controls.
fn yt_toggle(
    id: &'static str,
    label: &'static str,
    desc: &'static str,
    on: bool,
    set: fn(&mut YouTubeControlPanelSettings),
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> Div {
    toggle_row(
        id,
        label,
        desc,
        on,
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
    set: fn(&mut XControlPanelSettings),
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> Div {
    toggle_row(
        id,
        label,
        desc,
        on,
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
                |s| s.enabled = !s.enabled,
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
                    |s| s.hide_shorts = !s.hide_shorts,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-home",
                    "Hide the home feed",
                    "Hides the recommended videos on the YouTube home page.",
                    cfg.hide_home_feed,
                    |s| s.hide_home_feed = !s.hide_home_feed,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-related",
                    "Hide suggested videos next to a video",
                    "Hides the \"Up next\" list on the right of the watch page.",
                    cfg.hide_related_videos,
                    |s| s.hide_related_videos = !s.hide_related_videos,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-mixes",
                    "Hide Mixes and radio playlists",
                    "Removes the playlists YouTube makes for you from feeds and the sidebar.",
                    cfg.hide_mixes,
                    |s| s.hide_mixes = !s.hide_mixes,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-playables",
                    "Hide Playables",
                    "Hides the mini-game cards in feeds.",
                    cfg.hide_playables,
                    |s| s.hide_playables = !s.hide_playables,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-merch",
                    "Hide merch, tickets and paid promotions",
                    "Hides merch and ticket shelves, members-only cards and paid promotion labels.",
                    cfg.hide_merch_and_promotions,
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
                    |s| s.disable_autoplay = !s.disable_autoplay,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-theater",
                    "Open videos in theater mode",
                    "Switches the player to the wide layout when you open a video.",
                    cfg.theater_mode_default,
                    |s| s.theater_mode_default = !s.theater_mode_default,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-endcards",
                    "Hide end screens and info cards",
                    "Removes the video suggestions at the end and the small cards in the corner.",
                    cfg.hide_end_cards,
                    |s| s.hide_end_cards = !s.hide_end_cards,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-comments",
                    "Hide comments",
                    "Hides the comments under videos.",
                    cfg.hide_comments,
                    |s| s.hide_comments = !s.hide_comments,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-chat",
                    "Hide live chat",
                    "Hides the chat next to live streams and premieres.",
                    cfg.hide_live_chat,
                    |s| s.hide_live_chat = !s.hide_live_chat,
                    theme,
                    cx,
                ))
                .child(yt_toggle(
                    "cpyt-ai",
                    "Hide AI summaries and the Ask button",
                    "Removes the AI-written summaries and the Ask button.",
                    cfg.hide_ai_summaries,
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
                    |s| s.default_to_following = !s.default_to_following,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-foryou",
                    "Hide the \"For you\" tab",
                    "Removes the recommended timeline from the top of the home page.",
                    cfg.hide_for_you_timeline,
                    |s| s.hide_for_you_timeline = !s.hide_for_you_timeline,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-promoted",
                    "Hide ads",
                    "Hides promoted posts in timelines and replies.",
                    cfg.hide_promoted_tweets,
                    |s| s.hide_promoted_tweets = !s.hide_promoted_tweets,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-wtf",
                    "Hide \"Who to follow\"",
                    "Hides the suggested accounts in timelines and the sidebar.",
                    cfg.hide_who_to_follow,
                    |s| s.hide_who_to_follow = !s.hide_who_to_follow,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-grok",
                    "Hide Grok",
                    "Hides the Grok link, its panel and the AI buttons in posts.",
                    cfg.hide_grok,
                    |s| s.hide_grok = !s.hide_grok,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-premium",
                    "Hide Premium offers",
                    "Hides \"Subscribe to Premium\" cards and the Verified Orgs and Jobs links.",
                    cfg.hide_premium_upsells,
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
                    |s| s.hide_sidebar_content = !s.hide_sidebar_content,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-explore",
                    "Hide the Explore link",
                    "Removes Explore from the menu on the left.",
                    cfg.hide_explore_nav,
                    |s| s.hide_explore_nav = !s.hide_explore_nav,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-communities",
                    "Hide the Communities link",
                    "Removes Communities from the menu on the left.",
                    cfg.hide_communities_nav,
                    |s| s.hide_communities_nav = !s.hide_communities_nav,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-chat",
                    "Hide the Messages box",
                    "Hides the small messages panel in the bottom-right corner.",
                    cfg.hide_chat_drawer,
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
                    |s| s.hide_views = !s.hide_views,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-metrics",
                    "Hide all counters",
                    "Hides the reply, repost, like and bookmark counts on posts.",
                    cfg.hide_metrics,
                    |s| s.hide_metrics = !s.hide_metrics,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-loop",
                    "Stop videos from looping",
                    "Videos play once instead of repeating.",
                    cfg.disable_video_looping,
                    |s| s.disable_video_looping = !s.disable_video_looping,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-fullwidth",
                    "Wide timeline",
                    "Hides the right column and gives the timeline the extra space.",
                    cfg.full_width_content,
                    |s| s.full_width_content = !s.full_width_content,
                    theme,
                    cx,
                ))
                .child(x_toggle(
                    "cpx-cleanlinks",
                    "Clean copied post links",
                    "Removes the tracking part (?s=… and &t=…) when you copy a link to a post.",
                    cfg.clean_tweet_links,
                    |s| s.clean_tweet_links = !s.clean_tweet_links,
                    theme,
                    cx,
                )),
        )
}
