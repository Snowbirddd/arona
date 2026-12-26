use crate::theme_util::spx;
use crate::theme_util::ink;
use super::*;
use arona_core::site_controls::BlockLevel;

pub(super) fn render_adblock_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Div {
    let (
        adblock_enabled,
        extra,
        allowlist,
        rules,
        log_entries,
        active_blocked,
        total_rules,
        tester_result,
    ) = {
        let test_url_raw = win
            .settings_inputs
            .as_ref()
            .map(|s| s.adblock_test_url.read(cx).text().trim().to_owned())
            .unwrap_or_default();
        let test_host_raw = win
            .settings_inputs
            .as_ref()
            .map(|s| s.adblock_test_host.read(cx).text().trim().to_owned())
            .unwrap_or_default();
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
        let log_entries: Vec<arona_core::adblock::AdblockLogEntry> =
            ctrl.adblock_log.iter().take(40).cloned().collect();
        let tester_result = evaluate_rule_tester(&ctrl.adblock.read(), &test_url_raw, &test_host_raw);
        (
            ctrl.data.active_profile().adblock_enabled,
            ctrl.data.adblock_extra.clone(),
            ctrl.data.adblock_allowlist.clone(),
            ctrl.data.adblock_rules.clone(),
            log_entries,
            active_blocked,
            total_rules,
            tester_result,
        )
    };

    let level_pills = BlockLevel::ALL.map(|level| {
        pill_btn(level.label(), level.label(), level == extra.level, theme).on_click(cx.listener(
            move |this, _: &ClickEvent, _, cx| {
                this.controller
                    .update(cx, |c, cx| c.update_adblock_extra(|e| e.level = level, cx));
            },
        ))
    });
    let site_level_rows: Vec<_> = extra
        .site_levels
        .iter()
        .enumerate()
        .map(|(i, (host, level))| {
            let h_clone = host.clone();
            let row = div()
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
                        .child(format!("{host} · {}", level.label())),
                )
                .child(
                    pill_btn(SharedString::from(format!("ab-level-rm-{i}")), "Reset", false, theme)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.update_adblock_extra(|e| _ = e.site_levels.remove(&h_clone), cx);
                            });
                        })),
                );
            glide(host.clone(), row)
        })
        .collect();

    let rule_rows: Vec<_> = rules
        .iter()
        .enumerate()
        .map(|(i, rule)| {
            let row = div()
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
                                c.rebuild_adblock_overlay(cx);
                                c.apply_boost_live_to_active_tab();
                                c.save_now();
                                cx.notify();
                            }
                        });
                    })),
                );
            glide(rule.clone(), row)
        })
        .collect();

    let allow_rows: Vec<_> = allowlist
        .iter()
        .enumerate()
        .map(|(i, host)| {
            let h_clone = host.clone();
            let row = div()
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
                            c.rebuild_adblock_overlay(cx);
                            c.apply_boost_live_to_active_tab();
                            c.apply_site_controls_to_open_tabs();
                            c.save_now();
                            cx.notify();
                        });
                    })),
                );
            glide(host.clone(), row)
        })
        .collect();

    let mut twins = std::collections::HashMap::new();
    let log_rows: Vec<_> = log_entries
        .iter()
        .enumerate()
        .map(|(i, entry)| {
            let (action_label, action_color) = match entry.action {
                arona_core::adblock::AdblockLogAction::Blocked => ("Blocked", 0xEF4444),
                arona_core::adblock::AdblockLogAction::Redirected => ("Redirected", 0xF59E0B),
                arona_core::adblock::AdblockLogAction::Rewritten => ("Rewritten", 0x38BDF8),
                arona_core::adblock::AdblockLogAction::Allowed => ("Allowed", 0x22C55E),
            };
            let req_host = arona_core::url_util::extract_host(&entry.url)
                .map(|h| clean_host(&h))
                .unwrap_or_default();
            let site_host = {
                let s = clean_host(&entry.source_host);
                if s.is_empty() {
                    req_host.clone()
                } else {
                    s
                }
            };
            let already_allowed =
                !site_host.is_empty() && allowlist.iter().any(|h| clean_host(h) == site_host);
            let block_rule = if req_host.is_empty() {
                String::new()
            } else {
                format!("||{req_host}^")
            };
            let already_blocked =
                !block_rule.is_empty() && rules.iter().any(|r| r == &block_rule);
            let meta = match (site_host.is_empty(), entry.rule.as_deref()) {
                (false, Some(r)) if !r.is_empty() => format!("on {site_host} · {r}"),
                (false, _) => format!("on {site_host}"),
                (true, Some(r)) if !r.is_empty() => r.to_owned(),
                (true, _) => req_host.clone(),
            };
            let allow_target = site_host.clone();
            let block_target = req_host.clone();
            let row = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .px(px(10.))
                .py(px(6.))
                .rounded_md()
                .bg(hex_rgba(linear_ctrl(), 0.6))
                .child(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .py(px(2.))
                        .rounded_sm()
                        .bg(hex_rgba(action_color, 0.16))
                        .border_1()
                        .border_color(hex_rgba(action_color, 0.4))
                        .text_size(spx(10.))
                        .text_color(hex_rgba(ink(0xF5F6FA, false), 0.96))
                        .child(action_label),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_xs()
                                .truncate()
                                .text_color(hex_rgba(ink(0xE8ECF4, false), 0.94))
                                .child(entry.url.clone()),
                        )
                        .when(!meta.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(spx(11.))
                                    .truncate()
                                    .text_color(hex_rgba(ink(0x8A8F9E, true), 0.9))
                                    .child(meta),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .when(!allow_target.is_empty(), |d| {
                            d.child(
                                pill_btn(
                                    SharedString::from(format!("ab-log-allow-{i}")),
                                    if already_allowed { "Allowed" } else { "Allow" },
                                    already_allowed,
                                    theme,
                                )
                                .on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.controller.update(cx, |c, cx| {
                                            c.allow_adblock_host(&allow_target, cx);
                                        });
                                    },
                                )),
                            )
                        })
                        .when(!block_target.is_empty(), |d| {
                            d.child(
                                pill_btn(
                                    SharedString::from(format!("ab-log-block-{i}")),
                                    if already_blocked { "Blocked" } else { "Block host" },
                                    already_blocked,
                                    theme,
                                )
                                .on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.controller.update(cx, |c, cx| {
                                            c.block_adblock_domain(&block_target, cx);
                                        });
                                    },
                                )),
                            )
                        }),
                );
            // The same request can be logged twice within a millisecond.
            let key = (entry.timestamp_ms, entry.url.clone());
            let twin = twins.entry(key).and_modify(|n| *n += 1).or_insert(0usize);
            glide(format!("{}-{twin}-{}", entry.timestamp_ms, entry.url), row)
        })
        .collect();

    let (rule_input, test_url_input, test_host_input) = win
        .settings_inputs
        .as_ref()
        .map(|s| {
            (
                Some(s.adblock_rule.clone()),
                Some(s.adblock_test_url.clone()),
                Some(s.adblock_test_host.clone()),
            )
        })
        .unwrap_or((None, None, None));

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
                            c.rebuild_adblock_overlay(cx);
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
                .child(card_title("Blocking level", theme))
                .child(div().flex().gap(px(6.)).children(level_pills))
                .child(card_note(extra.level.description(), theme))
                .child(card_note(
                    "To use another level on one site, click the shield icon in the top bar while on that site.",
                    theme,
                ))
                .child(glide_scope(
                    "ab-levels",
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(chrome().card_gap))
                        .when(site_level_rows.is_empty(), |d| d.hidden())
                        .children(site_level_rows),
                )),
        )
        .child(glide(
            "ab-what",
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
        ))
        .child(glide(
            "ab-paused-card",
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
                })
                .child(glide_scope(
                    "ab-paused",
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .when(allow_rows.is_empty(), |d| d.hidden())
                        .children(allow_rows),
                )),
        ))
        .child(glide("ab-lists", privacy::render_filter_lists_card(win, theme, cx)))
        .child(glide(
            "ab-own",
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
                .child(glide_scope(
                    "ab-rules",
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .when(rule_rows.is_empty(), |d| d.hidden())
                        .children(rule_rows),
                )),
        ))
        .child(glide(
            "ab-tester",
            section_card(theme)
                .child(card_title("Live rule tester", theme))
                .child(card_note(
                    "Paste any request URL (and optional page host) to inspect how active lists and custom rules classify it.",
                    theme,
                ))
                .when_some(test_url_input.zip(test_host_input), |d, (url_tf, host_tf)| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(url_tf)
                            .child(host_tf),
                    )
                })
                .when_some(tester_result, |d, (label, badge_color, detail)| {
                    d.child(arrive(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(10.))
                            .py(px(8.))
                            .rounded_md()
                            .bg(hex_rgba(linear_ctrl(), 0.72))
                            .border_1()
                            .border_color(subtle_white(0.06))
                            .child(
                                div()
                                    .id("badge")
                                    .flex_none()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded_sm()
                                    .bg(hex_rgba(badge_color, 0.18))
                                    .border_1()
                                    .border_color(hex_rgba(badge_color, 0.45))
                                    .text_size(spx(11.))
                                    .text_color(hex_rgba(ink(0xF5F6FA, false), 0.98))
                                    .eased()
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .truncate()
                                    .text_color(hex_rgba(ink(0xE2E6F0, false), 0.94))
                                    .child(detail),
                            ),
                        "ab-tester-result",
                        Tween::Enter,
                        6.,
                    ))
                }),
        ))
        .child(glide(
            "ab-log-card",
            section_card(theme)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(card_title("Live request log", theme))
                        .child(
                            pill_btn("ab-log-clear", "Clear", false, theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        c.clear_adblock_log(cx);
                                    });
                                }),
                            ),
                        ),
                )
                .child(card_note(
                    if log_rows.is_empty() {
                        "No blocked or redirected requests recorded yet in this session.".to_owned()
                    } else {
                        format!("Showing {} most recent intercepted requests.", log_rows.len())
                    },
                    theme,
                ))
                .child(glide_scope(
                    "ab-log",
                    div()
                        .id("ab-live-log-list")
                        .max_h(px(340.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .when(log_rows.is_empty(), |d| d.hidden())
                        .children(log_rows),
                )),
        ))
}

fn clean_host(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    lower.strip_prefix("www.").unwrap_or(&lower).to_owned()
}

fn evaluate_rule_tester(
    engine: &arona_core::AdblockEngine,
    raw_url: &str,
    raw_host: &str,
) -> Option<(&'static str, u32, String)> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized_url = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    };
    let host = clean_host(raw_host);
    let (decision, rule) = engine.check_network_with_rule(
        &normalized_url,
        &host,
        arona_core::adblock::RequestKind::Script,
    );
    let (label, color, fallback) = match decision {
        arona_core::adblock::NetworkDecision::Block => ("Blocked", 0xEF4444, "Matched network filter rule"),
        arona_core::adblock::NetworkDecision::Redirect(_) => ("Redirected", 0xF59E0B, "Replaced with neutered surrogate"),
        arona_core::adblock::NetworkDecision::RewriteUrl(_) => ("Rewritten", 0x38BDF8, "Tracking parameters stripped"),
        arona_core::adblock::NetworkDecision::Allow => ("Allowed", 0x22C55E, "No blocking rule matched"),
    };
    let detail = rule.filter(|r| !r.is_empty()).unwrap_or_else(|| fallback.to_owned());
    Some((label, color, detail))
}

#[cfg(test)]
mod rule_tester_tests {
    use super::evaluate_rule_tester;
    use arona_core::AdblockEngine;

    #[test]
    fn rule_tester_formats_blocked_and_allowed_decisions() {
        let engine = AdblockEngine::new(true, &["||tracker.example^".to_owned()], &[]);
        let (label, _, rule) =
            evaluate_rule_tester(&engine, "tracker.example/pixel.js", "news.example").unwrap();
        assert_eq!(label, "Blocked");
        assert!(rule.contains("tracker.example"));

        let (allow_label, _, _) =
            evaluate_rule_tester(&engine, "https://docs.rs/arona", "docs.rs").unwrap();
        assert_eq!(allow_label, "Allowed");
        assert!(evaluate_rule_tester(&engine, "   ", "").is_none());
    }
}
