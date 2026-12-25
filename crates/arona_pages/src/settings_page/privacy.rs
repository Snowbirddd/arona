use crate::theme_util::spx;
use super::*;

pub(super) fn render_history_privacy_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let inputs = win
        .settings_inputs
        .as_ref()
        .expect("settings_inputs initialized");
    let history_search_tf = inputs.history_search.clone();

    let (total_hist, confirm_clear, filtered_hist) = {
        let query = history_search_tf.read(cx).text().trim();
        let query_is_empty = query.is_empty();
        let ctrl = win.controller.read(cx);
        let filtered: Vec<_> = ctrl
            .data
            .history
            .iter()
            .rev()
            .filter(|h| {
                query_is_empty
                    || crate::history_page::contains_ascii_ci(&h.title, query)
                    || crate::history_page::contains_ascii_ci(&h.url, query)
            })
            .take(200)
            .cloned()
            .collect();
        (ctrl.data.history.len(), ctrl.confirm_clear_history, filtered)
    };
    let hover_bg = subtle_white(0.08);

    let hist_rows: Vec<_> = if filtered_hist.is_empty() {
        vec![
            div()
                .px(px(12.))
                .py(px(12.))
                .rounded_lg()
                .bg(hex_rgba(theme.frame_bg, 0.65))
                .text_xs()
                .text_color(hex_rgba(theme.text_muted, 0.9))
                .child(if total_hist == 0 {
                    "Nothing here yet. Pages you visit will show up here."
                } else {
                    "No pages match your search."
                })
                .into_any_element(),
        ]
    } else {
        filtered_hist
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                let open_url = item.url.clone();
                let del_url = item.url.clone();
                let title = if item.title.trim().is_empty() {
                    display_host(&item.url)
                } else {
                    item.title.clone()
                };
                let meta = format!(
                    "{} · {} · last visit {}",
                    display_host(&item.url),
                    if item.visit_count == 1 {
                        "1 visit".to_owned()
                    } else {
                        format!("{} visits", item.visit_count)
                    },
                    item.visited_at.with_timezone(&Local).format("%Y-%m-%d %H:%M")
                );

                div()
                    .id(SharedString::from(format!("hp-hist-{i}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded_lg()
                    .bg(hex_rgba(theme.frame_bg, 0.72))
                    .border_1()
                    .border_color(hex_rgba(theme.border, 0.4))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.open_url_in_new_tab(open_url.clone(), true, cx);
                        });
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(hex_rgba(theme.text_primary, 0.96))
                                    .truncate()
                                    .child(SharedString::from(title)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(hex_rgba(theme.text_muted, 0.85))
                                    .truncate()
                                    .child(SharedString::from(meta)),
                            ),
                    )
                    .child(
                        icon_btn(
                            SharedString::from(format!("hp-hist-del-{i}")),
                            ctrl_svg(Icon::Close, 12., hex_rgba(theme.text_muted, 0.9)),
                            hover_bg,
                        )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.controller.update(cx, |c, cx| {
                                    c.delete_history_entry(del_url.clone(), cx);
                                });
                            })),
                    )
                    .into_any_element()
            })
            .collect()
    };

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(section_heading(
            "History & Privacy",
            "See, search and remove the pages you've visited.",
            theme,
        ))
        // Most used: the history list itself.
        .child(
            section_card(theme)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(card_title(
                                    &match total_hist {
                                        1 => "Browsing history (1 page)".to_owned(),
                                        n => format!("Browsing history ({n} pages)"),
                                    },
                                    theme,
                                ))
                                .child(card_note(
                                    "Click a page to open it again. Click X to remove just that page.",
                                    theme,
                                )),
                        )
                        .child(
                            pill_btn("hp-go-import", "Import from another browser", false, theme)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        c.open_settings_page(Some(SettingsSection::Import), cx);
                                    });
                                })),
                        ),
                )
                .child(history_search_tf)
                .child(div().flex().flex_col().gap(px(6.)).children(hist_rows)),
        )
        .child(
            section_card(theme).child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(card_title("Ads and trackers", theme))
                            .child(card_note(
                                "Blocking ads and tracking now has its own page.",
                                theme,
                            )),
                    )
                    .child(
                        pill_btn("hp-go-adblock", "Open Ad Blocker", true, theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| {
                                    c.open_settings_page(Some(SettingsSection::Adblock), cx);
                                });
                            }),
                        ),
                    ),
            ),
        )
        // Destructive actions live apart from everything else, in a red-bordered card.
        .child(
            danger_card(theme)
                .child(card_title("Danger zone: clear data", theme))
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
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(hex_rgba(theme.text_primary, 0.96))
                                        .child("Delete all browsing history"),
                                )
                                .child(card_note(
                                    if confirm_clear {
                                        "Are you sure? Every page in your history will be deleted. This can't be undone.".to_owned()
                                    } else {
                                        format!("Removes every page from your history on {}. You'll be asked to confirm.", crate::THIS_DEVICE)
                                    },
                                    theme,
                                )),
                        )
                        .child(
                            pill_btn(
                                "hp-clear-hist",
                                if confirm_clear {
                                    "Yes, delete everything"
                                } else {
                                    "Clear history"
                                },
                                confirm_clear,
                                theme,
                            )
                            .text_color(hex_rgba(DANGER_RED, 1.0))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller
                                    .update(cx, |c, cx| c.clear_all_history(cx));
                            })),
                        ),
                ),
        )
        .into_any_element()
}

const DANGER_RED: u32 = 0xF87171;

/// A `section_card` with a red border, used only for "Clear data" / danger-zone actions.
fn danger_card(theme: &SpaceTheme) -> Div {
    section_card(theme)
        .bg(hex_rgba(DANGER_RED, 0.05))
        .border_color(hex_rgba(DANGER_RED, 0.45))
}

/// Adds (or re-enables) a filter list by URL or local path and downloads it in the background.
fn add_filter_list(c: &mut crate::state::BrowserController, src: String, cx: &mut Context<crate::state::BrowserController>) {
    if let Some(s) = c.data.filter_subscriptions.iter_mut().find(|s| s.url == src) {
        s.enabled = true;
    } else {
        let name = src
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&src)
            .to_owned();
        c.data
            .filter_subscriptions
            .push(arona_core::filter_lists::FilterSubscription::new(&name, &src, true));
    }
    c.save_now();
    c.refresh_filter_lists(Some(src), true, cx);
}

pub(super) fn render_filter_lists_card(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let url_tf = win
        .settings_inputs
        .as_ref()
        .expect("settings_inputs initialized")
        .filter_list_url
        .clone();
    let url_add = url_tf.clone();
    let subs = win.controller.read(cx).data.filter_subscriptions.clone();
    let (hover_bg, fg) = (subtle_white(0.08), hex_rgba(theme.text_primary, 0.85));

    let builtin = subs.iter().filter(|s| arona_core::filter_lists::is_builtin(&s.url));
    let builtin_rules: usize = builtin.clone().map(|s| s.rule_count).sum();
    let builtin_updated = builtin.clone().filter_map(|s| s.last_updated).max().map_or_else(
        || "downloading".to_owned(),
        |t| format!("checked {}", t.with_timezone(&Local).format("%Y-%m-%d %H:%M")),
    );
    let builtin_note = format!("Arona Filters (built in) · {builtin_rules} rules · {builtin_updated}");

    let rows: Vec<_> = subs
        .into_iter()
        .filter(|s| !arona_core::filter_lists::is_builtin(&s.url))
        .enumerate()
        .map(|(i, sub)| {
            let updated = sub.last_updated.map_or_else(
                || "never updated".to_owned(),
                |t| format!("updated {}", t.with_timezone(&Local).format("%Y-%m-%d %H:%M")),
            );
            let meta = format!("{} rules · {updated}", sub.rule_count);
            let (u_toggle, u_refresh, u_del) = (sub.url.clone(), sub.url.clone(), sub.url.clone());
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .px(px(10.))
                .py(px(6.))
                .rounded_lg()
                .bg(hex_rgba(theme.frame_bg, 0.72))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_xs().truncate().child(SharedString::from(sub.name.clone())))
                        .child(
                            div()
                                .text_xs()
                                .truncate()
                                .text_color(hex_rgba(theme.text_muted, 0.85))
                                .child(SharedString::from(meta)),
                        ),
                )
                .child(
                    pill_btn(
                        SharedString::from(format!("fl-toggle-{i}")),
                        if sub.enabled { "On" } else { "Off" },
                        sub.enabled,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            let Some(s) = c.data.filter_subscriptions.iter_mut().find(|s| s.url == u_toggle) else {
                                return;
                            };
                            s.enabled = !s.enabled;
                            let needs_fetch = s.enabled && s.load_cached().is_none();
                            if needs_fetch {
                                c.refresh_filter_lists(Some(u_toggle.clone()), true, cx);
                            } else {
                                c.sync_adblock_to_engine(cx);
                                c.apply_boost_live_to_active_tab();
                            }
                            c.save_now();
                            cx.notify();
                        });
                    })),
                )
                .child(
                    icon_btn(SharedString::from(format!("fl-refresh-{i}")), ctrl_svg(Icon::Reload, 12., fg), hover_bg).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.refresh_filter_lists(Some(u_refresh.clone()), true, cx);
                            });
                        }),
                    ),
                )
                .child(
                    icon_btn(SharedString::from(format!("fl-del-{i}")), ctrl_svg(Icon::Close, 12., fg), hover_bg).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                if let Some(s) = c.data.filter_subscriptions.iter().find(|s| s.url == u_del) {
                                    let _ = std::fs::remove_file(s.cache_path());
                                }
                                c.data.filter_subscriptions.retain(|s| s.url != u_del);
                                c.sync_adblock_to_engine(cx);
                                c.apply_boost_live_to_active_tab();
                                c.save_now();
                                cx.notify();
                            });
                        }),
                    ),
                )
                .into_any_element()
        })
        .collect();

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
                        .gap(px(2.))
                        .child(card_title("Filter lists", theme))
                        .child(card_note(
                            "Ad and tracker lists are built in and update when Arona starts. Add your own by web address or from a file.",
                            theme,
                        ))
                        .child(card_note(builtin_note, theme)),
                )
                .child(
                    pill_btn("fl-update-all", "Update all lists", false, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.refresh_filter_lists(None, true, cx));
                        },
                    )),
                ),
        )
        .child(div().flex().flex_col().gap(px(4.)).children(rows))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().child(url_tf))
                .child(
                    pill_btn("fl-add", "+ Add list", true, theme).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            let src = url_add.read(cx).text().trim().to_owned();
                            if src.is_empty() {
                                return;
                            }
                            url_add.update(cx, |tf, cx| tf.set_text("", window, cx));
                            this.controller.update(cx, |c, cx| add_filter_list(c, src, cx));
                        },
                    )),
                )
                .child(
                    pill_btn("fl-import", "Import file…", false, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            let ctrl = this.controller.clone();
                            let rx = super::pick_file(cx, "Filter lists", &["txt"]);
                            cx.spawn(async move |_this, cx| {
                                if let Ok(Some(path)) = rx.recv_async().await {
                                    let src = path.display().to_string();
                                    let _ = cx.update(|cx| {
                                        ctrl.update(cx, |c, cx| add_filter_list(c, src, cx));
                                    });
                                }
                            })
                            .detach();
                        },
                    )),
                ),
        )
        .into_any_element()
}

pub(super) fn render_import_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let inputs = win
        .settings_inputs
        .as_ref()
        .expect("settings_inputs initialized");
    let gecko_primary_pw_tf = inputs.gecko_primary_pw.clone();
    let import_csv_path_tf = inputs.import_csv_path.clone();
    let import_csv_path_browse = import_csv_path_tf.clone();
    let import_csv_path_run = import_csv_path_tf.clone();
    let import_folder_path_tf = inputs.import_folder_path.clone();
    let import_folder_path_browse = import_folder_path_tf.clone();
    let import_folder_path_hist = import_folder_path_tf.clone();
    let import_folder_path_zen = import_folder_path_tf.clone();

    let (profiles, summary) = {
        let ctrl = win.controller.read(cx);
        (ctrl.browser_profiles.clone(), ctrl.last_import_summary.clone())
    };

    let browser_cards: Vec<_> = if profiles.is_empty() {
        vec![
            div()
                .px(px(12.))
                .py(px(10.))
                .rounded_lg()
                .bg(hex_rgba(theme.frame_bg, 0.7))
                .text_xs()
                .text_color(hex_rgba(theme.text_muted, 0.9))
                .child("No other browsers were found on this computer. You can still import from a file or folder below.")
                .into_any_element(),
        ]
    } else {
        profiles
            .into_iter()
            .enumerate()
            .map(|(i, p)| {
                let mut caps = Vec::new();
                if p.has_history {
                    caps.push("History");
                }
                if p.has_passwords {
                    caps.push("Passwords");
                }
                let has_bookmarks = p.has_bookmarks();
                if has_bookmarks {
                    caps.push("Bookmarks");
                }
                if p.has_zen_workspace {
                    caps.push("Zen workspaces");
                }
                let caps_text = if caps.is_empty() {
                    "Nothing to import found in this profile".to_owned()
                } else {
                    format!("Found: {}", caps.join(", "))
                };
                let dir_clone = p.profile_dir.clone();
                let gecko_pw_for_pw = gecko_primary_pw_tf.clone();
                let gecko_pw_for_all = gecko_primary_pw_tf.clone();

                div()
                    .id(SharedString::from(format!("imp-prof-{i}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(10.))
                    .rounded_lg()
                    .bg(hex_rgba(theme.frame_bg, 0.72))
                    .border_1()
                    .border_color(hex_rgba(theme.border, 0.45))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(200.))
                            .overflow_hidden()
                            .gap(px(3.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded_md()
                                            .bg(hex_rgba(theme.accent, 0.18))
                                            .text_xs()
                                            .text_color(hex_rgba(theme.accent, 1.0))
                                            .child(p.browser.label()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(hex_rgba(theme.text_primary, 0.98))
                                            .truncate()
                                            .child(SharedString::from(p.profile_name.clone())),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(hex_rgba(theme.text_muted, 0.85))
                                    .truncate()
                                    .child(SharedString::from(caps_text)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(6.))
                            .when(p.has_history, |d| {
                                d.child(
                                    pill_btn(
                                        SharedString::from(format!("imp-hist-{i}")),
                                        "History",
                                        false,
                                        theme,
                                    )
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.controller
                                            .update(cx, |c, cx| c.import_browser_history(i, cx));
                                    })),
                                )
                            })
                            .when(has_bookmarks, |d| {
                                d.child(
                                    pill_btn(
                                        SharedString::from(format!("imp-bm-{i}")),
                                        "Bookmarks",
                                        false,
                                        theme,
                                    )
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.controller
                                            .update(cx, |c, cx| c.import_browser_bookmarks(i, cx));
                                    })),
                                )
                            })
                            .when(p.has_passwords, |d| {
                                d.child(
                                    pill_btn(
                                        SharedString::from(format!("imp-pw-{i}")),
                                        "Passwords",
                                        false,
                                        theme,
                                    )
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        let pw = gecko_pw_for_pw.read(cx).text().to_owned();
                                        this.controller.update(cx, |c, cx| {
                                            c.import_browser_passwords(i, &pw, cx);
                                        });
                                    })),
                                )
                            })
                            .when(p.has_zen_workspace, |d| {
                                d.child(
                                    pill_btn(
                                        SharedString::from(format!("imp-zen-{i}")),
                                        "Workspaces",
                                        false,
                                        theme,
                                    )
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.controller.update(cx, |c, cx| {
                                            c.import_zen_profile(dir_clone.clone(), cx);
                                        });
                                    })),
                                )
                            })
                            .child(
                                pill_btn(
                                    SharedString::from(format!("imp-all-{i}")),
                                    "Import everything",
                                    true,
                                    theme,
                                )
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let pw = gecko_pw_for_all.read(cx).text().to_owned();
                                    this.controller
                                        .update(cx, |c, cx| c.import_browser_all(i, &pw, cx));
                                })),
                            ),
                    )
                    .into_any_element()
            })
            .collect()
    };

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(section_heading(
            "Import Browser Data",
            if cfg!(target_os = "android") {
                "Import saved passwords from a file exported by another browser or password manager."
            } else {
                "Copy bookmarks, history and passwords from another browser. Nothing is changed in the other browser."
            },
            theme,
        ))
        .when_some(summary, |d, msg| {
            d.child(
                div()
                    .p(px(12.))
                    .rounded_xl()
                    .bg(hex_rgba(theme.accent, 0.14))
                    .border_1()
                    .border_color(hex_rgba(theme.accent, 0.6))
                    .text_xs()
                    .text_color(hex_rgba(theme.text_primary, 0.98))
                    .child(SharedString::from(msg)),
            )
        })
        .child(
            section_card(theme)
                .when(cfg!(target_os = "android"), |d| d.hidden())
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
                                .gap(px(2.))
                                .child(card_title("Browsers on this computer", theme))
                                .child(card_note(
                                    "Choose what to copy from each browser, or click \"Import everything\".",
                                    theme,
                                )),
                        )
                        .child(
                            pill_btn("imp-refresh", "Look again", false, theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller
                                        .update(cx, |c, cx| c.refresh_browser_profiles(cx));
                                }),
                            ),
                        ),
                )
                .child(div().flex().flex_col().gap(px(8.)).children(browser_cards))
                .child(hairline(theme.border))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_xs()
                                .text_color(hex_rgba(theme.text_primary, 0.96))
                                .child("Firefox or Zen primary password (optional)"),
                        )
                        .child(card_note(
                            "Only needed to copy passwords from a Firefox or Zen profile that you locked with a primary password.",
                            theme,
                        ))
                        .child(gecko_primary_pw_tf),
                ),
        )
        .child(
            section_card(theme)
                .child(card_title("Import passwords from a file", theme))
                .child(card_note(
                    "Use a password export file (CSV or JSON) from Chrome, Edge, Brave, Firefox, Zen, Bitwarden, 1Password or KeePassXC. Try this if passwords from Chrome, Edge or Brave don't come through above.",
                    theme,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(import_csv_path_tf))
                        .child(
                            pill_btn("imp-csv-browse", "Choose file…", false, theme).on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let ctrl = this.controller.clone();
                                    let path_input = import_csv_path_browse.clone();
                                    let rx = super::pick_file(
                                        cx,
                                        "Password Exports (CSV / JSON)",
                                        &["csv", "json"],
                                    );
                                    cx.spawn(async move |_this, cx| {
                                        if let Ok(Some(path)) = rx.recv_async().await {
                                            let path_str = path.display().to_string();
                                            let _ = cx.update(|cx| {
                                                let main_h = ctrl.read(cx).main_window_handle;
                                                if let Some(h) = main_h {
                                                    let _ = h.update(cx, |_, window, cx| {
                                                        path_input.update(cx, |tf, cx| {
                                                            tf.set_text(path_str, window, cx);
                                                        });
                                                    });
                                                }
                                                ctrl.update(cx, |c, cx| {
                                                    c.import_passwords_file(path, cx);
                                                });
                                            });
                                        }
                                    })
                                    .detach();
                                }),
                            ),
                        )
                        .child(
                            pill_btn("imp-csv-run", "Import passwords", true, theme).on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let raw = import_csv_path_run
                                        .read(cx)
                                        .text()
                                        .trim()
                                        .to_owned();
                                    if !raw.is_empty() {
                                        this.controller.update(cx, |c, cx| {
                                            c.import_passwords_file(PathBuf::from(raw), cx);
                                        });
                                    }
                                }),
                            ),
                        ),
                ),
        )
        .child(
            section_card(theme)
                .when(cfg!(target_os = "android"), |d| d.hidden())
                .child(card_title("Import from a folder", theme))
                .child(card_note(
                    "For a browser that wasn't found above. Choose its profile folder (or its history file), then pick what to import.",
                    theme,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(import_folder_path_tf))
                        .child(
                            pill_btn("imp-dir-browse", "Choose folder…", false, theme).on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let ctrl = this.controller.clone();
                                    let dir_input = import_folder_path_browse.clone();
                                    cx.spawn(async move |_this, cx| {
                                        let (tx, rx) = flume::bounded(1);
                                        std::thread::spawn(move || {
                                            let picked = crate::file_dialog::FileDialog::new().pick_folder();
                                            let _ = tx.send(picked);
                                        });
                                        if let Ok(Some(folder)) = rx.recv_async().await {
                                            let path_str = folder.display().to_string();
                                            let _ = cx.update(|cx| {
                                                let main_h = ctrl.read(cx).main_window_handle;
                                                if let Some(h) = main_h {
                                                    let _ = h.update(cx, |_, window, cx| {
                                                        dir_input.update(cx, |tf, cx| {
                                                            tf.set_text(path_str, window, cx);
                                                        });
                                                    });
                                                }
                                            });
                                        }
                                    })
                                    .detach();
                                }),
                            ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            pill_btn("imp-dir-hist", "Import history", false, theme).on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let raw = import_folder_path_hist
                                        .read(cx)
                                        .text()
                                        .trim()
                                        .to_owned();
                                    if !raw.is_empty() {
                                        this.controller.update(cx, |c, cx| {
                                            c.import_browser_history_path(PathBuf::from(raw), cx);
                                        });
                                    }
                                }),
                            ),
                        )
                        .child(
                            pill_btn("imp-dir-zen", "Import Zen workspaces", false, theme).on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let raw = import_folder_path_zen
                                        .read(cx)
                                        .text()
                                        .trim()
                                        .to_owned();
                                    if !raw.is_empty() {
                                        this.controller.update(cx, |c, cx| {
                                            c.import_zen_profile(PathBuf::from(raw), cx);
                                        });
                                    }
                                }),
                            ),
                        ),
                ),
        )
        .into_any_element()
}

pub(super) fn render_sync_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let inputs = win
        .settings_inputs
        .as_ref()
        .expect("settings_inputs initialized");
    let url_tf = inputs.sync_server_url.clone();
    let tok_tf = inputs.sync_auth_token.clone();
    let pass_tf = inputs.sync_passphrase.clone();

    let url_save = url_tf.clone();
    let tok_save = tok_tf.clone();
    let pass_save = pass_tf.clone();
    let pass_gen_tf = pass_tf.clone();

    let (cfg, status_msg, busy, pending_pairing) = {
        let ctrl = win.controller.read(cx);
        (
            ctrl.sync_config.clone(),
            ctrl.sync_status_msg.clone(),
            ctrl.sync_busy,
            ctrl.pending_sync_pairing
                .as_deref()
                .and_then(|raw| arona_core::sync::parse_sync_pairing_input(raw).ok()),
        )
    };
    let pending_card = pending_pairing.map(|p| {
        section_card(theme)
            .border_color(hex_rgba(theme.accent, 0.6))
            .child(card_title("Connect to this sync server?", theme))
            .child(
                div()
                    .text_sm()
                    .text_color(hex_rgba(theme.text_primary, 1.0))
                    .child(p.server_url.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(hex_rgba(theme.text_muted, 1.0))
                    .child(
                        "A link asked Arona to sync with this server. If you connect, your \
                         encrypted passwords and history are sent to it, and Boosts and \
                         userscripts from it are installed here. Only connect if you set up \
                         this server yourself.",
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(pill_btn("sync-pair-cancel", "Cancel", false, theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.cancel_sync_pairing(cx));
                        }),
                    ))
                    .child(pill_btn("sync-pair-confirm", "Connect", true, theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.confirm_sync_pairing(cx));
                        }),
                    )),
            )
    });

    let pairing_preview = if cfg.server_url.is_empty() {
        "Save a server above to create a setup link.".to_owned()
    } else {
        build_sync_pairing_uri(&SyncServerPairing {
            server_url: cfg.server_url.clone(),
            auth_token: cfg.auth_token.clone(),
            passphrase: (!cfg.passphrase.is_empty()).then(|| cfg.passphrase.clone()),
            salt_b64: Some(cfg.salt_b64.clone()),
        })
    };

    let status_text = if busy {
        status_msg.unwrap_or_else(|| "Syncing…".to_owned())
    } else if let Some(msg) = status_msg {
        msg
    } else if let Some(dt) = cfg.last_synced_at {
        format!("Last synced {}", format_sync_timestamp(dt))
    } else {
        if cfg.enabled {
            format!("Not synced yet. Your data is encrypted on {} before it is sent.", crate::THIS_DEVICE)
        } else {
            "Sync is off.".to_owned()
        }
    };

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(section_heading(
            "Sync",
            &format!("Keep your tabs, history and passwords in sync between your devices using a server you run yourself. Everything is encrypted before it leaves {}.", crate::THIS_DEVICE),
            theme,
        ))
        .children(pending_card)
        // 1. On/off + current status.
        .child(
            section_card(theme)
                .child(toggle_row(
                    "sync-enable-toggle",
                    if cfg!(target_os = "android") { "Sync this device" } else { "Sync this computer" },
                    if cfg!(target_os = "android") {
                        "When on, Arona keeps this device up to date with your sync server."
                    } else {
                        "When on, Arona keeps this computer up to date with your sync server."
                    },
                    cfg.enabled,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| c.toggle_sync_enabled(cx));
                    },
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(10.))
                                .py(px(8.))
                                .rounded_md()
                                .bg(hex_rgba(theme.frame_bg, 0.7))
                                .text_xs()
                                .text_color(hex_rgba(theme.text_muted, 0.95))
                                .child(status_text),
                        )
                        .child(
                            pill_btn("sync-now-btn", "Sync now", true, theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| c.sync_now(cx));
                                }),
                            ),
                        ),
                ),
        )
        // 2. What to sync.
        .child(
            section_card(theme)
                .child(card_title("What to sync", theme))
                .child(toggle_row(
                    "sync-col-ws",
                    "Spaces and tabs",
                    "Your spaces and the tabs in them.",
                    cfg.sync_workspace,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.toggle_sync_collection(SyncCollection::Workspace, cx);
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "sync-col-vault",
                    "Passwords",
                    "Your saved passwords.",
                    cfg.sync_vault,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.toggle_sync_collection(SyncCollection::Vault, cx);
                        });
                    },
                    cx,
                ))
                .child(toggle_row(
                    "sync-col-hist",
                    "History",
                    "The pages you've visited.",
                    cfg.sync_history,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.toggle_sync_collection(SyncCollection::History, cx);
                        });
                    },
                    cx,
                )),
        )
        // 3. Server setup.
        .child(
            section_card(theme)
                .child(card_title("Your sync server", theme))
                .child(card_note(
                    "Enter your server's address and access token. Your passphrase is the key that \
                     encrypts your data. Keep a copy somewhere safe: without it, your synced data \
                     can't be recovered.",
                    theme,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .child(labeled_field(
                            "Server address",
                            "The web address of your sync server.",
                            url_tf,
                            theme,
                        ))
                        .child(labeled_field(
                            "Access token (optional)",
                            "Only needed if your server asks for one.",
                            tok_tf,
                            theme,
                        ))
                        .child(labeled_field(
                            "Passphrase",
                            "Use the same passphrase on all your devices.",
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().flex_1().child(pass_tf))
                                .child(
                                    pill_btn("sync-gen-key", "Create a passphrase", false, theme)
                                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                            let key = this
                                                .controller
                                                .update(cx, |c, cx| c.generate_sync_recovery_key(cx));
                                            pass_gen_tf.update(cx, |tf, cx| tf.set_text(key, window, cx));
                                        })),
                                ),
                            theme,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            pill_btn("sync-save-btn", "Save server", true, theme).on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let url = url_save.read(cx).text().to_owned();
                                    let tok = tok_save.read(cx).text().to_owned();
                                    let pass = pass_save.read(cx).text().to_owned();
                                    this.controller.update(cx, |c, cx| {
                                        c.save_sync_settings(url, tok, pass, cx);
                                    });
                                }),
                            ),
                        )
                        .child(
                            pill_btn("sync-test-btn", "Check connection", false, theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| c.test_sync_connection(cx));
                                }),
                            ),
                        ),
                ),
        )
        // 4. Details for troubleshooting; kept last and small.
        .child(
            section_card(theme)
                .child(card_title("Technical details", theme))
                .child(card_note(
                    format!(
                        "This device: {} · Version numbers: tabs {}, passwords {}, history {}",
                        cfg.device_id,
                        cfg.revisions.get("workspace").copied().unwrap_or(0),
                        cfg.revisions.get("vault").copied().unwrap_or(0),
                        cfg.revisions.get("history").copied().unwrap_or(0),
                    ),
                    theme,
                ))
                .child(card_note(
                    "Other apps can also set up sync by opening an arona://sync link or by sending \
                     POST http://127.0.0.1:18484/v1/sync/server.",
                    theme,
                ))
                .child(
                    div()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded_md()
                        .bg(hex_rgba(theme.frame_bg, 0.65))
                        .text_size(spx(10.))
                        .text_color(hex_rgba(theme.text_muted, 0.78))
                        .child(format!("Setup link: {pairing_preview}")),
                ),
        )
        .into_any_element()
}

/// Label + one-line hint above a settings input (same look as the primary-password field).
fn labeled_field(
    label: &'static str,
    hint: &'static str,
    field: impl IntoElement,
    theme: &SpaceTheme,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_xs()
                .text_color(hex_rgba(theme.text_primary, 0.96))
                .child(label),
        )
        .child(card_note(hint, theme))
        .child(field)
}
