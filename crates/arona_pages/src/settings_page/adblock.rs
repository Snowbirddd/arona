use crate::theme_util::spx;
use crate::theme_util::ink;
use super::*;

// Request Logger column widths, shared by the header row and each log row.
const LOG_COL_TIME: f32 = 56.;
const LOG_COL_RESULT: f32 = 76.;
const LOG_COL_TYPE: f32 = 64.;

pub(super) fn render_adblock_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Div {
    let (adblock_enabled, extra, subs, allowlist, rules, active_blocked, total_rules) = {
        let ctrl = win.controller.read(cx);
        let active_blocked: usize = ctrl.tab_blocked_counts.values().copied().sum();
        let total_rules: usize = ctrl
            .data
            .filter_subscriptions
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.rule_count)
            .sum::<usize>()
            + ctrl.data.adblock_rules.len();
        (
            ctrl.data.active_profile().adblock_enabled,
            ctrl.data.adblock_extra.clone(),
            ctrl.data.filter_subscriptions.clone(),
            ctrl.data.adblock_allowlist.clone(),
            ctrl.data.adblock_rules.clone(),
            active_blocked,
            total_rules,
        )
    };

    let preset_rows: Vec<_> = arona_core::filter_lists::PRESET_FILTER_LISTS
        .iter()
        .enumerate()
        .map(|(idx, (name, url, desc))| {
            let sub = subs.iter().find(|s| s.url == *url);
            let enabled = sub.is_some_and(|s| s.enabled);
            let count = sub.map(|s| s.rule_count).unwrap_or(0);
            let name_owned = (*name).to_owned();
            let url_owned = (*url).to_owned();
            let subtitle = if count > 0 {
                format!("{desc} · {count} rules")
            } else {
                (*desc).to_owned()
            };
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .py(px(6.))
                .border_b_1()
                .border_color(subtle_white(0.05))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .min_w_0()
                        .child(
                            div()
                                .text_xs()
                                .text_color(hex_rgba(ink(0xF5F6FA, false), 0.94))
                                .child(*name),
                        )
                        .child(
                            div()
                                .text_size(spx(11.))
                                .text_color(hex_rgba(ink(0x8A8F9E, true), 0.9))
                                .child(subtitle),
                        ),
                )
                .child(
                    pill_btn(
                        SharedString::from(format!("adblock-preset-{idx}")),
                        if enabled { "On" } else { "Off" },
                        enabled,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.toggle_preset_filter_list(&name_owned, &url_owned, cx);
                        });
                    })),
                )
        })
        .collect();

    let rule_rows: Vec<_> = rules
        .iter()
        .enumerate()
        .map(|(i, rule)| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .px(px(10.))
                .py(px(5.))
                .rounded_md()
                .bg(hex_rgba(linear_ctrl(), 0.6))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(hex_rgba(ink(0xE8ECF4, false), 0.92))
                        .child(rule.clone()),
                )
                .child(
                    pill_btn(
                        SharedString::from(format!("ab-rule-rm-{i}")),
                        "Remove",
                        false,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            if i < c.data.adblock_rules.len() {
                                c.data.adblock_rules.remove(i);
                                c.sync_adblock_to_engine();
                                c.apply_boost_live_to_active_tab();
                                c.save_now();
                                cx.notify();
                            }
                        });
                    })),
                )
        })
        .collect();

    let allow_rows: Vec<_> = allowlist
        .iter()
        .enumerate()
        .map(|(i, host)| {
            let h_clone = host.clone();
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .px(px(10.))
                .py(px(5.))
                .rounded_md()
                .bg(hex_rgba(linear_ctrl(), 0.6))
                .child(
                    div()
                        .text_xs()
                        .text_color(hex_rgba(ink(0xE8ECF4, false), 0.92))
                        .child(host.clone()),
                )
                .child(
                    pill_btn(
                        SharedString::from(format!("ab-allow-rm-{i}")),
                        "Resume blocking",
                        false,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.data.adblock_allowlist.retain(|h| h != &h_clone);
                            c.sync_adblock_to_engine();
                            c.apply_boost_live_to_active_tab();
                            c.apply_site_controls_to_open_tabs();
                            c.save_now();
                            cx.notify();
                        });
                    })),
                )
        })
        .collect();

    let rule_input = win.settings_inputs.as_ref().map(|s| s.adblock_rule.clone());

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section_heading(
            "Ad Blocker",
            "Stops ads, trackers and harmful sites from loading while you browse.",
            theme,
        ))
        .child(
            section_card(theme)
                .child(toggle_row(
                    "ab-master",
                    if adblock_enabled { "Ad Blocker: On" } else { "Ad Blocker: Off" },
                    if adblock_enabled {
                        "Ads and trackers are being blocked for this profile."
                    } else {
                        "Ads and trackers are not being blocked. Turn on to block them for this profile."
                    },
                    adblock_enabled,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            let pid = c.data.active_profile().id;
                            if let Some(p) = c.data.profile_mut(pid) {
                                p.adblock_enabled = !p.adblock_enabled;
                            }
                            c.sync_adblock_to_engine();
                            c.apply_site_controls_to_open_tabs();
                            c.mark_dirty(cx);
                            cx.notify();
                        });
                    },
                    cx,
                ))
                .child(card_note(
                    format!(
                        "{total_rules} rules active · {active_blocked} blocked in open tabs"
                    ),
                    theme,
                )),
        )
        .child(
            section_card(theme)
                .child(card_title("What to block", theme))
                .child(toggle_row(
                    "ab-cosmetic",
                    "Hide ad elements",
                    "Removes leftover empty boxes, sponsored posts and cookie banners where ads used to be",
                    extra.cosmetic_filtering,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_adblock_extra(
                                |e| e.cosmetic_filtering = !e.cosmetic_filtering,
                                cx,
                            );
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "ab-popups",
                    "Block ad pop-ups",
                    "Stops ads from opening new windows or sending you to other pages. Sign-in and payment windows still work",
                    extra.block_popups,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_adblock_extra(|e| e.block_popups = !e.block_popups, cx);
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "ab-youtube",
                    "YouTube ad blocking",
                    "Hides ads on YouTube and skips video ads automatically",
                    extra.youtube_ad_blocking,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.update_adblock_extra(
                                |e| e.youtube_ad_blocking = !e.youtube_ad_blocking,
                                cx,
                            );
                        });
                    },
                    cx,
                )),
        )
        .child(
            section_card(theme)
                .child(card_title("Sites where blocking is paused", theme))
                .when(allow_rows.is_empty(), |d| {
                    d.child(card_note(
                        "None yet. To pause blocking on a site that breaks, click the shield icon in the top bar while on that site.",
                        theme,
                    ))
                })
                .when(!allow_rows.is_empty(), |d| {
                    d.child(card_note(
                        "Ads are shown on these sites. Click \"Resume blocking\" to block them again.",
                        theme,
                    ))
                    .child(div().flex().flex_col().gap(px(4.)).children(allow_rows))
                }),
        )
        .child(
            section_card(theme)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(card_title("Filter lists", theme))
                        .child(
                            pill_btn("ab-update-all", "Update all lists", false, theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        c.refresh_filter_lists(None, true, cx);
                                    });
                                }),
                            ),
                        ),
                )
                .child(card_note(
                    "Ready-made lists of ads and trackers to block. Turn on the ones you want; they are downloaded and kept on this computer.",
                    theme,
                ))
                .children(preset_rows),
        )
        .child(privacy::render_filter_lists_card(win, theme, cx))
        .child(
            section_card(theme)
                .child(card_title("Your own rules", theme))
                .child(card_note(
                    "Block something the lists miss: type a rule and click Add rule. For example:",
                    theme,
                ))
                .child(card_note("ads.example.com  —  blocks everything from that site", theme))
                .child(card_note("example.com##.banner  —  hides the element named \"banner\" on example.com", theme))
                .child(card_note("Advanced: Adblock Plus / AdGuard rules also work.", theme))
                .when_some(rule_input, |d, input| {
                    let input_add = input.clone();
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_1().child(input))
                            .child(
                                pill_btn("ab-add-rule", "Add rule", true, theme).on_click(
                                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        let rule = input_add.read(cx).text().trim().to_owned();
                                        if !rule.is_empty() {
                                            input_add.update(cx, |t, cx| t.set_text("", window, cx));
                                            this.controller.update(cx, |c, cx| {
                                                c.add_adblock_rule(rule, cx);
                                            });
                                        }
                                    }),
                                ),
                            ),
                    )
                })
                .when(!rule_rows.is_empty(), |d| {
                    d.child(div().flex().flex_col().gap(px(4.)).children(rule_rows))
                }),
        )
}

pub(super) fn render_adblock_logger_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Div {
    use arona_core::url_util::extract_host;
    use arona_engine::AdblockLogAction;

    let (target_tab_id, tab_label, entries) = {
        let ctrl = win.controller.read(cx);
        let tid = ctrl.logger_tab_id.or_else(|| ctrl.data.active_tab_id());
        let label = tid
            .and_then(|id| ctrl.data.tabs.get(&id))
            .map(|t| {
                let host = extract_host(&t.url).unwrap_or_else(|| t.url.clone());
                if host.is_empty() { t.title.clone() } else { host }
            })
            .unwrap_or_else(|| "Active tab".to_owned());
        let rows = tid
            .and_then(|id| ctrl.tab_network_logs.get(&id))
            .map(|q| q.iter().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        (tid, label, rows)
    };

    let mut n_blocked = 0usize;
    let mut n_redir = 0usize;
    let mut n_strip = 0usize;
    let mut n_allow = 0usize;
    for e in &entries {
        match e.action {
            AdblockLogAction::Blocked => n_blocked += 1,
            AdblockLogAction::Redirected => n_redir += 1,
            AdblockLogAction::Stripped => n_strip += 1,
            AdblockLogAction::Allowed => n_allow += 1,
        }
    }

    let summary = format!(
        "Showing: {tab_label} · {n_blocked} blocked · {n_redir} redirected · {n_strip} cleaned up · {n_allow} allowed"
    );

    let log_rows: Vec<_> = entries
        .into_iter()
        .take(120)
        .enumerate()
        .map(|(idx, entry)| {
            let (badge, badge_rgb) = match entry.action {
                AdblockLogAction::Blocked => ("Blocked", 0xF87171u32),
                AdblockLogAction::Redirected => ("Redirected", 0xFBBF24u32),
                AdblockLogAction::Stripped => ("Cleaned", 0x38BDF8u32),
                AdblockLogAction::Allowed => ("Allowed", ink(0x9CA3AF, true)),
            };
            let req_host = extract_host(&entry.url)
                .map(|h| h.strip_prefix("www.").unwrap_or(&h).to_owned())
                .unwrap_or_default();
            let block_rule = if req_host.is_empty() {
                String::new()
            } else {
                format!("||{req_host}^")
            };
            let allow_rule = if req_host.is_empty() {
                String::new()
            } else {
                format!("@@||{req_host}^")
            };
            let rule_note = entry
                .matched_rule
                .as_deref()
                .map_or_else(|| "No rule matched".to_owned(), |r| format!("Matched rule: {r}"));
            let can_act = !req_host.is_empty();

            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .py(px(5.))
                .px(px(6.))
                .rounded_md()
                .border_b_1()
                .border_color(subtle_white(0.05))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .w(px(LOG_COL_TIME))
                                .flex_none()
                                .text_size(spx(10.))
                                .text_color(hex_rgba(ink(0x6B7080, true), 0.9))
                                .child(SharedString::from(entry.timestamp)),
                        )
                        .child(
                            div().flex().w(px(LOG_COL_RESULT)).flex_none().child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(hex_rgba(badge_rgb, 0.16))
                                    .text_size(spx(10.))
                                    .text_color(hex_rgba(badge_rgb, 1.0))
                                    .child(badge),
                            ),
                        )
                        .child(
                            div()
                                .w(px(LOG_COL_TYPE))
                                .flex_none()
                                .text_size(spx(10.))
                                .text_color(hex_rgba(ink(0x8A8F9E, true), 0.9))
                                .truncate()
                                .child(SharedString::from(entry.kind)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(hex_rgba(ink(0xF5F6FA, false), 0.92))
                                        .truncate()
                                        .child(SharedString::from(entry.url)),
                                )
                                .child(
                                    div()
                                        .text_size(spx(10.))
                                        .text_color(hex_rgba(ink(0x8A8F9E, true), 0.85))
                                        .truncate()
                                        .child(SharedString::from(rule_note)),
                                ),
                        ),
                )
                .when(can_act, |d| {
                    let br = block_rule.clone();
                    let ar = allow_rule.clone();
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                pill_btn(
                                    SharedString::from(format!("log-blk-{idx}")),
                                    "Block site",
                                    false,
                                    theme,
                                )
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let r = br.clone();
                                    this.controller.update(cx, |c, cx| {
                                        c.add_adblock_rule(r.clone(), cx);
                                        c.show_toast(format!("Added {r}"), cx);
                                    });
                                })),
                            )
                            .child(
                                pill_btn(
                                    SharedString::from(format!("log-alw-{idx}")),
                                    "Allow site",
                                    false,
                                    theme,
                                )
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let r = ar.clone();
                                    this.controller.update(cx, |c, cx| {
                                        c.add_adblock_rule(r.clone(), cx);
                                        c.show_toast(format!("Added {r}"), cx);
                                    });
                                })),
                            ),
                    )
                })
        })
        .collect();

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section_heading(
            "Request Log",
            "See what each tab loaded and what was blocked. For troubleshooting.",
            theme,
        ))
        .child(
            section_card(theme)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .min_w_0()
                                .child(card_title("Recent requests", theme))
                                .child(card_note(summary, theme)),
                        )
                        .child(
                            pill_btn("logger-clear", "Clear list", false, theme).on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        c.clear_adblock_logger(target_tab_id, cx);
                                    });
                                }),
                            ),
                        ),
                )
                .when(log_rows.is_empty(), |d| {
                    d.child(card_note(
                        "Nothing recorded yet. Load or reload a page in this tab to see its requests here.",
                        theme,
                    ))
                })
                .when(!log_rows.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(6.))
                            .pb(px(4.))
                            .border_b_1()
                            .border_color(subtle_white(0.08))
                            .text_size(spx(10.))
                            .text_color(hex_rgba(ink(0x8A8F9E, true), 0.9))
                            .child(div().w(px(LOG_COL_TIME)).flex_none().child("Time"))
                            .child(div().w(px(LOG_COL_RESULT)).flex_none().child("Result"))
                            .child(div().w(px(LOG_COL_TYPE)).flex_none().child("Type"))
                            .child(div().flex_1().child("Address")),
                    )
                    .child(div().flex().flex_col().gap(px(2.)).children(log_rows))
                }),
        )
}
