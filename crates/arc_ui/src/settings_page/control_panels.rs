use super::*;

pub(super) fn render_youtube_control_panel_section(
    win: &BrowserWindow,
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> Div {
    let cfg = win.controller.read(cx).data.youtube_control_panel.clone();

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section_heading(
            "Control Panel for YouTube",
            "Built-in YouTube cleanup & playback tweaks — applies live to open YouTube tabs without an extension.",
            theme,
        ))
        .child(
            section_card(theme)
                .child(card_title("Status", theme))
                .child(toggle_row(
                    "cpyt-enabled",
                    "Enable Control Panel for YouTube",
                    "Master switch for all YouTube layout and playback tweaks below",
                    cfg.enabled,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_youtube_control_panel(|s| s.enabled = !s.enabled, cx);
                        });
                    },
                    cx,
                )),
        )
        .child(
            section_card(theme)
                .child(card_title("Feed & Discovery", theme))
                .child(toggle_row(
                    "cpyt-shorts",
                    "Hide Shorts",
                    "Hide Shorts shelves, Shorts sidebar link, and Shorts in feeds & search",
                    cfg.hide_shorts,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_youtube_control_panel(|s| s.hide_shorts = !s.hide_shorts, cx);
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpyt-home",
                    "Hide Home Feed",
                    "Hide algorithmic recommendations on the YouTube homepage",
                    cfg.hide_home_feed,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_youtube_control_panel(
                                |s| s.hide_home_feed = !s.hide_home_feed,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpyt-related",
                    "Hide Related Videos Sidebar",
                    "Hide the right-hand Up Next recommendations on watch pages",
                    cfg.hide_related_videos,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_youtube_control_panel(
                                |s| s.hide_related_videos = !s.hide_related_videos,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpyt-mixes",
                    "Hide Mixes & Radio Playlists",
                    "Remove auto-generated YouTube Mixes from feeds and sidebar",
                    cfg.hide_mixes,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_youtube_control_panel(|s| s.hide_mixes = !s.hide_mixes, cx);
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpyt-playables",
                    "Hide Playables Shelves",
                    "Hide YouTube Playables mini-game cards in feeds",
                    cfg.hide_playables,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_youtube_control_panel(
                                |s| s.hide_playables = !s.hide_playables,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpyt-merch",
                    "Hide Merch, Tickets & Paid Promotions",
                    "Hide merch/ticket shelves, members-only cards, and paid promotion overlays",
                    cfg.hide_merch_and_promotions,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_youtube_control_panel(
                                |s| s.hide_merch_and_promotions = !s.hide_merch_and_promotions,
                                cx,
                            );
                        });
                    },
                    cx,
                )),
        )
        .child(
            section_card(theme)
                .child(card_title("Watch Page & Player", theme))
                .child(toggle_row(
                    "cpyt-autoplay",
                    "Disable Autoplay",
                    "Automatically turn off Up Next autoplay on watch pages",
                    cfg.disable_autoplay,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_youtube_control_panel(
                                |s| s.disable_autoplay = !s.disable_autoplay,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpyt-theater",
                    "Default to Theater Mode",
                    "Automatically switch watch pages into Theater mode",
                    cfg.theater_mode_default,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_youtube_control_panel(
                                |s| s.theater_mode_default = !s.theater_mode_default,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpyt-endcards",
                    "Hide End Cards & Info Teasers",
                    "Remove end-screen video overlays and corner info cards",
                    cfg.hide_end_cards,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_youtube_control_panel(
                                |s| s.hide_end_cards = !s.hide_end_cards,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpyt-comments",
                    "Hide Comments",
                    "Hide the comments section below videos",
                    cfg.hide_comments,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_youtube_control_panel(
                                |s| s.hide_comments = !s.hide_comments,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpyt-chat",
                    "Hide Live Chat",
                    "Hide live chat panels on streams and premieres",
                    cfg.hide_live_chat,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_youtube_control_panel(
                                |s| s.hide_live_chat = !s.hide_live_chat,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpyt-ai",
                    "Hide AI Summaries & Ask Button",
                    "Remove AI-generated video summaries and Ask buttons",
                    cfg.hide_ai_summaries,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_youtube_control_panel(
                                |s| s.hide_ai_summaries = !s.hide_ai_summaries,
                                cx,
                            );
                        });
                    },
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

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section_heading(
            "Control Panel for X",
            "Built-in X (Twitter) timeline & UI controls — applies live to open X tabs without an extension.",
            theme,
        ))
        .child(
            section_card(theme)
                .child(card_title("Status", theme))
                .child(toggle_row(
                    "cpx-enabled",
                    "Enable Control Panel for X",
                    "Master switch for all X / Twitter timeline and clutter controls below",
                    cfg.enabled,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(|s| s.enabled = !s.enabled, cx);
                        });
                    },
                    cx,
                )),
        )
        .child(
            section_card(theme)
                .child(card_title("Timeline & Feeds", theme))
                .child(toggle_row(
                    "cpx-following",
                    "Default to Following Timeline",
                    "Automatically switch Home from algorithmic \"For you\" to chronological \"Following\"",
                    cfg.default_to_following,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(
                                |s| s.default_to_following = !s.default_to_following,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpx-foryou",
                    "Hide \"For you\" Tab",
                    "Remove the algorithmic \"For you\" tab from the home header",
                    cfg.hide_for_you_timeline,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(
                                |s| s.hide_for_you_timeline = !s.hide_for_you_timeline,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpx-promoted",
                    "Hide Promoted Posts (Ads)",
                    "Hide sponsored and promoted posts in timelines and replies",
                    cfg.hide_promoted_tweets,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(
                                |s| s.hide_promoted_tweets = !s.hide_promoted_tweets,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpx-wtf",
                    "Hide \"Who to follow\" Suggestions",
                    "Hide suggested account cards in timelines and sidebars",
                    cfg.hide_who_to_follow,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(
                                |s| s.hide_who_to_follow = !s.hide_who_to_follow,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpx-grok",
                    "Hide Grok AI",
                    "Hide Grok navigation links, drawer, and inline AI buttons",
                    cfg.hide_grok,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(|s| s.hide_grok = !s.hide_grok, cx);
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpx-premium",
                    "Hide Premium & Upsells",
                    "Hide Subscribe to Premium cards, Verified Orgs, and Jobs nav clutter",
                    cfg.hide_premium_upsells,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(
                                |s| s.hide_premium_upsells = !s.hide_premium_upsells,
                                cx,
                            );
                        });
                    },
                    cx,
                )),
        )
        .child(
            section_card(theme)
                .child(card_title("Sidebar & Navigation", theme))
                .child(toggle_row(
                    "cpx-sidebar",
                    "Hide Right Sidebar Trends",
                    "Hide What's happening, Today's news, and trending panels",
                    cfg.hide_sidebar_content,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(
                                |s| s.hide_sidebar_content = !s.hide_sidebar_content,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpx-explore",
                    "Hide Explore Nav Link",
                    "Remove Explore from the left navigation bar",
                    cfg.hide_explore_nav,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(
                                |s| s.hide_explore_nav = !s.hide_explore_nav,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpx-communities",
                    "Hide Communities Nav Link",
                    "Remove Communities from the left navigation bar",
                    cfg.hide_communities_nav,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(
                                |s| s.hide_communities_nav = !s.hide_communities_nav,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpx-chat",
                    "Hide Floating Messages Drawer",
                    "Hide the bottom-right DM drawer",
                    cfg.hide_chat_drawer,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(
                                |s| s.hide_chat_drawer = !s.hide_chat_drawer,
                                cx,
                            );
                        });
                    },
                    cx,
                )),
        )
        .child(
            section_card(theme)
                .child(card_title("Posts & Media", theme))
                .child(toggle_row(
                    "cpx-views",
                    "Hide View Counts",
                    "Remove view / analytics counters under posts",
                    cfg.hide_views,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(|s| s.hide_views = !s.hide_views, cx);
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpx-metrics",
                    "Hide All Engagement Metrics",
                    "Hide reply, repost, like, and bookmark counts on posts",
                    cfg.hide_metrics,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(|s| s.hide_metrics = !s.hide_metrics, cx);
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpx-loop",
                    "Disable Video Looping",
                    "Prevent videos from looping endlessly",
                    cfg.disable_video_looping,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(
                                |s| s.disable_video_looping = !s.disable_video_looping,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpx-fullwidth",
                    "Full-Width Timeline",
                    "Hide the right column and widen the main timeline column",
                    cfg.full_width_content,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(
                                |s| s.full_width_content = !s.full_width_content,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "cpx-cleanlinks",
                    "Clean Copied Post Links",
                    "Strip ?s=...&t=... tracking parameters when copying X links",
                    cfg.clean_tweet_links,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_x_control_panel(
                                |s| s.clean_tweet_links = !s.clean_tweet_links,
                                cx,
                            );
                        });
                    },
                    cx,
                )),
        )
}
