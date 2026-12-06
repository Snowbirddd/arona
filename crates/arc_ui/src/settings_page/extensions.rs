use super::*;

pub(super) fn render_profiles_section(
    win: &BrowserWindow,
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (
        profiles,
        active_profile_id,
        spaces,
        active_space_id,
        air_traffic_rules,
        live_folders,
    ) = {
        let ctrl = win.controller.read(cx);
        (
            ctrl.data.profiles.clone(),
            ctrl.data.active_profile().id,
            ctrl.data.spaces.clone(),
            ctrl.data.active_space_id,
            ctrl.data.air_traffic_rules.clone(),
            ctrl.data.live_folders.clone(),
        )
    };
    let hover_bg = subtle_white(0.08);
    let incognito_new = win.new_profile_incognito;
    let inputs = win
        .settings_inputs
        .as_ref()
        .expect("settings_inputs initialized");
    let new_profile_name_tf = inputs.new_profile_name.clone();
    let new_profile_name_create = new_profile_name_tf.clone();
    let air_traffic_pattern_tf = inputs.air_traffic_pattern.clone();
    let air_traffic_pattern_add = air_traffic_pattern_tf.clone();
    let live_folder_url_tf = inputs.live_folder_url.clone();
    let live_folder_url_attach = live_folder_url_tf.clone();
    let selected_atc_space = inputs
        .selected_air_traffic_space
        .unwrap_or(active_space_id);
    let selected_live_folder = inputs.selected_live_folder;
    let mut active_folders: Vec<(FolderId, String)> = Vec::new();
    if let Some(active_sp) = spaces.iter().find(|s| s.id == active_space_id) {
        collect_folders_in_nodes(&active_sp.pinned, &mut active_folders);
    }

    let profile_rows: Vec<_> = profiles
        .iter()
        .enumerate()
        .map(|(i, prof)| {
            let pid = prof.id;
            let is_cur = pid == active_profile_id;
            div()
                .id(SharedString::from(format!("set-pr-row-{i}")))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .rounded_lg()
                .cursor_pointer()
                .when(is_cur, |d| {
                    d.bg(hex_rgba(theme.accent, 0.22))
                        .border_1()
                        .border_color(hex_rgba(theme.accent, 0.8))
                })
                .when(!is_cur, |d| {
                    d.bg(hex_rgba(theme.frame_bg, 0.72))
                        .border_1()
                        .border_color(hex_rgba(theme.border, 0.4))
                        .hover(move |s| s.bg(hover_bg))
                })
                .text_xs()
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .truncate()
                        .text_color(hex_rgba(theme.text_primary, 0.96))
                        .child(SharedString::from(prof.name.clone())),
                )
                .child(
                    div()
                        .flex_none()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded_md()
                        .bg(hex_rgba(theme.surface_bg, 0.9))
                        .text_color(hex_rgba(theme.text_muted, 0.95))
                        .child(if prof.incognito { "Private" } else { "Isolated" }),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        if let Some(sp) = c.data.active_space_mut() {
                            sp.profile_id = pid;
                        }
                        c.sync_adblock_to_engine();
                        c.save_now();
                        cx.notify();
                    });
                }))
        })
        .collect();

    let can_delete_spaces = spaces.len() > 1;
    let space_rows: Vec<_> = spaces
        .iter()
        .enumerate()
        .map(|(i, sp)| {
            let sid = sp.id;
            let is_cur = sid == active_space_id;
            let tab_count = sp.pinned.len() + sp.today.len();
            div()
                .id(SharedString::from(format!("set-sp-row-{i}")))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .rounded_lg()
                .cursor_pointer()
                .when(is_cur, |d| {
                    d.bg(hex_rgba(theme.accent, 0.2))
                        .border_1()
                        .border_color(hex_rgba(theme.accent, 0.7))
                })
                .when(!is_cur, |d| {
                    d.bg(hex_rgba(theme.frame_bg, 0.72))
                        .border_1()
                        .border_color(hex_rgba(theme.border, 0.4))
                        .hover(move |s| s.bg(hover_bg))
                })
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .overflow_hidden()
                        .child(SharedString::from(sp.icon.clone()))
                        .child(div().truncate().child(SharedString::from(sp.name.clone()))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_none()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_color(hex_rgba(theme.text_muted, 0.9))
                                .child(if is_cur {
                                    format!("Active · {tab_count} item(s)")
                                } else {
                                    format!("{tab_count} item(s) · Switch")
                                }),
                        )
                        .when(can_delete_spaces, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("set-sp-del-{i}")))
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded_md()
                                    .bg(hex_rgba(0xef4444, 0.16))
                                    .border_1()
                                    .border_color(hex_rgba(0xef4444, 0.45))
                                    .text_xs()
                                    .text_color(hex_rgba(0xfca5a5, 1.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hex_rgba(0xef4444, 0.28)))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.controller
                                            .update(cx, |c, cx| c.delete_space(sid, cx));
                                    }))
                                    .child("Remove"),
                            )
                        }),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| c.switch_space(sid, cx));
                }))
        })
        .collect();

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(section_heading(
            "Profiles & Spaces",
            "Assign isolated cookie profiles to Spaces or create new workspaces.",
            theme,
        ))
        .child(
            section_card(theme)
                .child(
                    div()
                        .text_sm()
                        .text_color(hex_rgba(theme.text_primary, 1.0))
                        .child("Profile for Active Space"),
                )
                .child(div().flex().flex_col().gap(px(6.)).children(profile_rows))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pt(px(4.))
                        .child(div().flex_1().child(new_profile_name_tf))
                        .child(
                            pill_btn(
                                "set-prof-incognito",
                                if incognito_new { "Private" } else { "Isolated" },
                                incognito_new,
                                theme,
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.new_profile_incognito = !this.new_profile_incognito;
                                cx.notify();
                            })),
                        )
                        .child(
                            pill_btn("set-prof-create", "+ Create Profile", true, theme).on_click(
                                cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    let name = new_profile_name_create
                                        .read(cx)
                                        .text()
                                        .trim()
                                        .to_owned();
                                    let priv_mode = this.new_profile_incognito;
                                    if !name.is_empty() {
                                        new_profile_name_create
                                            .update(cx, |tf, cx| tf.set_text("", window, cx));
                                        this.controller.update(cx, |c, cx| {
                                            let pid = c.data.create_profile(name, priv_mode);
                                            if let Some(sp) = c.data.active_space_mut() {
                                                sp.profile_id = pid;
                                            }
                                            c.sync_adblock_to_engine();
                                            c.save_now();
                                            cx.notify();
                                        });
                                    }
                                }),
                            ),
                        ),
                ),
        )
        .child(
            section_card(theme)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .text_color(hex_rgba(theme.text_primary, 1.0))
                                .child("Spaces"),
                        )
                        .child(
                            pill_btn("set-sp-create", "+ New Space", true, theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        c.execute_action(arc_core::BrowserAction::NewSpace, cx);
                                    });
                                }),
                            ),
                        ),
                )
                .child(div().flex().flex_col().gap(px(6.)).children(space_rows)),
        )
        .child({
            let atc_space_pills: Vec<_> = spaces
                .iter()
                .enumerate()
                .map(|(i, sp)| {
                    let sid = sp.id;
                    let is_sel = selected_atc_space == sid;
                    pill_btn(
                        SharedString::from(format!("set-atc-sp-{i}")),
                        &format!("{} {}", sp.icon, sp.name),
                        is_sel,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(inputs) = &mut this.settings_inputs {
                            inputs.selected_air_traffic_space = Some(sid);
                        }
                        cx.notify();
                    }))
                })
                .collect();

            let atc_rows: Vec<AnyElement> = if air_traffic_rules.is_empty() {
                vec![
                    div()
                        .px(px(12.))
                        .py(px(10.))
                        .rounded_lg()
                        .bg(hex_rgba(theme.frame_bg, 0.65))
                        .text_xs()
                        .text_color(hex_rgba(theme.text_muted, 0.9))
                        .child("No Air Traffic Control rules yet. Add a host or pattern above to auto-route matching links into a Space.")
                        .into_any_element(),
                ]
            } else {
                air_traffic_rules
                    .iter()
                    .enumerate()
                    .map(|(i, rule)| {
                        let rule_id = rule.id;
                        let target_label = spaces
                            .iter()
                            .find(|s| s.id == rule.target_space_id)
                            .map(|s| format!("{} {}", s.icon, s.name))
                            .unwrap_or_else(|| "Unknown Space".to_owned());
                        div()
                            .id(SharedString::from(format!("set-atc-row-{i}")))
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
                            .text_xs()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(hex_rgba(theme.text_primary, 0.96))
                                            .child(SharedString::from(rule.pattern.clone())),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(hex_rgba(theme.text_muted, 0.8))
                                            .child("→"),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded_md()
                                            .bg(hex_rgba(theme.surface_bg, 0.92))
                                            .text_color(hex_rgba(theme.text_primary, 0.9))
                                            .child(SharedString::from(target_label)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_none()
                                    .gap(px(6.))
                                    .child(
                                        pill_btn(
                                            SharedString::from(format!("set-atc-tog-{i}")),
                                            if rule.enabled { "Active" } else { "Paused" },
                                            rule.enabled,
                                            theme,
                                        )
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            this.controller.update(cx, |c, cx| {
                                                c.toggle_air_traffic_rule(rule_id, cx);
                                            });
                                        })),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("set-atc-del-{i}")))
                                            .px(px(8.))
                                            .py(px(4.))
                                            .rounded_md()
                                            .bg(hex_rgba(0xef4444, 0.16))
                                            .border_1()
                                            .border_color(hex_rgba(0xef4444, 0.45))
                                            .text_xs()
                                            .text_color(hex_rgba(0xfca5a5, 1.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(hex_rgba(0xef4444, 0.28)))
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                this.controller.update(cx, |c, cx| {
                                                    c.remove_air_traffic_rule(rule_id, cx);
                                                });
                                            }))
                                            .child("✕"),
                                    ),
                            )
                            .into_any_element()
                    })
                    .collect()
            };

            section_card(theme)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_sm()
                                .text_color(hex_rgba(theme.text_primary, 1.0))
                                .child("Air Traffic Control (Auto-Route Links to Spaces)"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(hex_rgba(theme.text_muted, 0.88))
                                .child("Automatically open new links matching a domain or path pattern in the target Space."),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_xs()
                                .text_color(hex_rgba(theme.text_muted, 0.9))
                                .child("Target Space:"),
                        )
                        .children(atc_space_pills),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(air_traffic_pattern_tf))
                        .child(
                            pill_btn("set-atc-add", "Add Rule", true, theme).on_click(cx.listener(
                                move |this, _: &ClickEvent, window, cx| {
                                    let pattern = air_traffic_pattern_add
                                        .read(cx)
                                        .text()
                                        .trim()
                                        .to_owned();
                                    let target_space = this
                                        .settings_inputs
                                        .as_ref()
                                        .and_then(|s| s.selected_air_traffic_space)
                                        .unwrap_or(active_space_id);
                                    if !pattern.is_empty() {
                                        air_traffic_pattern_add
                                            .update(cx, |tf, cx| tf.set_text("", window, cx));
                                        this.controller.update(cx, |c, cx| {
                                            c.add_air_traffic_rule(pattern, target_space, cx);
                                        });
                                    }
                                },
                            )),
                        ),
                )
                .child(div().flex().flex_col().gap(px(6.)).children(atc_rows))
        })
        .child({
            let folder_pills: Vec<_> = active_folders
                .iter()
                .enumerate()
                .map(|(i, (fid, fname))| {
                    let fid = *fid;
                    let is_sel = selected_live_folder == Some(fid);
                    pill_btn(
                        SharedString::from(format!("set-lf-fld-{i}")),
                        &format!("📁 {fname}"),
                        is_sel,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(inputs) = &mut this.settings_inputs {
                            inputs.selected_live_folder = Some(fid);
                        }
                        cx.notify();
                    }))
                })
                .collect();

            let lf_rows: Vec<AnyElement> = if live_folders.is_empty() {
                vec![
                    div()
                        .px(px(12.))
                        .py(px(10.))
                        .rounded_lg()
                        .bg(hex_rgba(theme.frame_bg, 0.65))
                        .text_xs()
                        .text_color(hex_rgba(theme.text_muted, 0.9))
                        .child("No Live Folders configured yet. Select a folder above and attach an RSS, Atom, or GitHub JSON feed URL.")
                        .into_any_element(),
                ]
            } else {
                live_folders
                    .iter()
                    .enumerate()
                    .map(|(i, lf)| {
                        let fid = lf.folder_id;
                        let folder_label = folder_name_across_spaces(&spaces, fid);
                        let sync_status = match (&lf.last_error, lf.last_synced_at) {
                            (Some(err), _) => format!("Error: {err}"),
                            (None, Some(dt)) => {
                                format!("Synced {} · every {}m", format_sync_timestamp(dt), lf.refresh_minutes)
                            }
                            (None, None) => format!("Not synced yet · every {}m", lf.refresh_minutes),
                        };
                        let has_err = lf.last_error.is_some();

                        div()
                            .id(SharedString::from(format!("set-lf-row-{i}")))
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.))
                            .px(px(12.))
                            .py(px(9.))
                            .rounded_lg()
                            .bg(hex_rgba(theme.frame_bg, 0.72))
                            .border_1()
                            .border_color(hex_rgba(theme.border, 0.4))
                            .text_xs()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w(px(220.))
                                    .overflow_hidden()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded_full()
                                                    .bg(hex_rgba(0x10b981, 0.18))
                                                    .border_1()
                                                    .border_color(hex_rgba(0x34d399, 0.45))
                                                    .text_size(px(9.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(hex_rgba(0x34d399, 0.98))
                                                    .child("LIVE"),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(hex_rgba(theme.text_primary, 0.96))
                                                    .child(SharedString::from(folder_label)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(hex_rgba(theme.text_muted, 0.92))
                                            .child(SharedString::from(lf.feed_url.clone())),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(if has_err {
                                                hex_rgba(0xfbbf24, 0.95)
                                            } else {
                                                hex_rgba(theme.text_muted, 0.78)
                                            })
                                            .child(SharedString::from(sync_status)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_none()
                                    .gap(px(6.))
                                    .child(
                                        pill_btn(
                                            SharedString::from(format!("set-lf-sync-{i}")),
                                            "Sync Now",
                                            false,
                                            theme,
                                        )
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            this.controller.update(cx, |c, cx| {
                                                c.refresh_live_folder(fid, cx);
                                            });
                                        })),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("set-lf-det-{i}")))
                                            .px(px(9.))
                                            .py(px(4.))
                                            .rounded_md()
                                            .bg(hex_rgba(0xef4444, 0.16))
                                            .border_1()
                                            .border_color(hex_rgba(0xef4444, 0.45))
                                            .text_xs()
                                            .text_color(hex_rgba(0xfca5a5, 1.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(hex_rgba(0xef4444, 0.28)))
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                this.controller.update(cx, |c, cx| {
                                                    c.remove_live_folder_feed(fid, cx);
                                                });
                                            }))
                                            .child("Detach"),
                                    ),
                            )
                            .into_any_element()
                    })
                    .collect()
            };

            section_card(theme)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_sm()
                                .text_color(hex_rgba(theme.text_primary, 1.0))
                                .child("Live Folders (RSS / Atom / GitHub JSON)"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(hex_rgba(theme.text_muted, 0.88))
                                .child("Subscribe any pinned folder in the active Space to an RSS/Atom feed or GitHub API JSON endpoint."),
                        ),
                )
                .when(active_folders.is_empty(), |d| {
                    d.child(
                        div()
                            .px(px(12.))
                            .py(px(8.))
                            .rounded_lg()
                            .bg(hex_rgba(theme.frame_bg, 0.6))
                            .text_xs()
                            .text_color(hex_rgba(theme.text_muted, 0.9))
                            .child("Create a pinned folder in the active Space sidebar first to attach a live feed."),
                    )
                })
                .when(!active_folders.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(hex_rgba(theme.text_muted, 0.9))
                                    .child("Folder:"),
                            )
                            .children(folder_pills),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_1().child(live_folder_url_tf))
                            .child(
                                pill_btn("set-lf-attach", "Attach Live Feed", true, theme).on_click(
                                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        let url = live_folder_url_attach
                                            .read(cx)
                                            .text()
                                            .trim()
                                            .to_owned();
                                        if !url.is_empty()
                                            && let Some(fid) = this
                                                .settings_inputs
                                                .as_ref()
                                                .and_then(|s| s.selected_live_folder)
                                        {
                                            live_folder_url_attach
                                                .update(cx, |tf, cx| tf.set_text("", window, cx));
                                            this.controller.update(cx, |c, cx| {
                                                c.set_live_folder_feed(fid, url, 30, cx);
                                            });
                                        }
                                    }),
                                ),
                            ),
                    )
                })
                .child(div().flex().flex_col().gap(px(6.)).children(lf_rows))
        })
        .into_any_element()
}

fn extension_source_label(source: &ExtensionSource) -> String {
    match source {
        ExtensionSource::ChromeWebStore => "Chrome Web Store".to_owned(),
        ExtensionSource::EdgeAddons => "Edge Add-ons".to_owned(),
        ExtensionSource::CrxOrZip => "CRX / ZIP".to_owned(),
        ExtensionSource::Unpacked => "Unpacked".to_owned(),
        ExtensionSource::ImportedBrowser(label) => format!("Imported ({label})"),
    }
}

pub(super) fn render_extensions_section(
    win: &BrowserWindow,
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let extension_store_input_tf = win
        .settings_inputs
        .as_ref()
        .expect("settings_inputs initialized")
        .extension_store_input
        .clone();
    let extension_store_input_install = extension_store_input_tf.clone();

    let (active_profile, installed, icons, discovered, status_msg, busy) = {
        let ctrl = win.controller.read(cx);
        let prof = ctrl.data.active_profile().clone();
        let installed: Vec<InstalledExtension> = ctrl
            .data
            .extensions_for_profile(prof.id)
            .into_iter()
            .cloned()
            .collect();
        let icons: Vec<Option<Arc<Image>>> = installed
            .iter()
            .map(|e| ctrl.extension_icons.get(&e.runtime_id).cloned())
            .collect();
        (
            prof,
            installed,
            icons,
            ctrl.discovered_browser_extensions.clone(),
            ctrl.extension_status_msg.clone(),
            ctrl.extension_install_busy,
        )
    };

    let banner_text = if busy {
        status_msg.or_else(|| Some("Installing extension...".to_owned()))
    } else {
        status_msg
    };

    let installed_rows: Vec<_> = if installed.is_empty() {
        vec![
            div()
                .px(px(12.))
                .py(px(12.))
                .rounded_lg()
                .bg(hex_rgba(theme.frame_bg, 0.7))
                .text_xs()
                .text_color(hex_rgba(theme.text_muted, 0.9))
                .child("No extensions installed for this profile yet. Install from Store URL/ID, .crx/.zip, unpacked folder, or import from a local Chromium browser below.")
                .into_any_element(),
        ]
    } else {
        installed
            .into_iter()
            .zip(icons)
            .enumerate()
            .map(|(i, (ext, icon_opt))| {
                let id_toggle = ext.runtime_id.clone();
                let id_pin = ext.runtime_id.clone();
                let id_popup = ext.runtime_id.clone();
                let id_opts = ext.runtime_id.clone();
                let id_rm = ext.runtime_id.clone();
                let has_popup = ext.default_popup.is_some();
                let has_options = ext.options_page.is_some();
                let source_text = extension_source_label(&ext.source);

                let icon_el = match icon_opt {
                    Some(img_arc) => img(img_arc)
                        .w(px(28.))
                        .h(px(28.))
                        .rounded_md()
                        .object_fit(ObjectFit::Contain)
                        .flex_none()
                        .into_any_element(),
                    None => div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(28.))
                        .h(px(28.))
                        .flex_none()
                        .rounded_md()
                        .bg(hex_rgba(theme.surface_bg, 0.95))
                        .border_1()
                        .border_color(hex_rgba(theme.border, 0.6))
                        .text_xs()
                        .child("🧩")
                        .into_any_element(),
                };

                div()
                    .id(SharedString::from(format!("ext-inst-{i}")))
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
                            .items_center()
                            .gap(px(10.))
                            .flex_1()
                            .min_w(px(220.))
                            .overflow_hidden()
                            .child(icon_el)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(hex_rgba(theme.text_primary, 0.98))
                                                    .truncate()
                                                    .child(SharedString::from(ext.name)),
                                            )
                                            .when(!ext.version.trim().is_empty(), |d| {
                                                d.child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded_sm()
                                                        .bg(hex_rgba(theme.surface_bg, 0.9))
                                                        .text_xs()
                                                        .text_color(hex_rgba(theme.text_muted, 0.92))
                                                        .child(SharedString::from(format!(
                                                            "v{}",
                                                            ext.version
                                                        ))),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(1.))
                                                    .rounded_sm()
                                                    .bg(hex_rgba(theme.accent, 0.16))
                                                    .text_xs()
                                                    .text_color(hex_rgba(theme.accent, 0.95))
                                                    .child(SharedString::from(source_text)),
                                            ),
                                    )
                                    .when(!ext.description.trim().is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(hex_rgba(theme.text_muted, 0.88))
                                                .truncate()
                                                .child(SharedString::from(ext.description)),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(
                                pill_btn(
                                    SharedString::from(format!("ext-tog-{i}")),
                                    if ext.enabled { "Enabled" } else { "Disabled" },
                                    ext.enabled,
                                    theme,
                                )
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let id = id_toggle.clone();
                                    this.controller
                                        .update(cx, |c, cx| c.toggle_extension_enabled(id, cx));
                                })),
                            )
                            .child(
                                pill_btn(
                                    SharedString::from(format!("ext-pin-{i}")),
                                    if ext.pinned_to_toolbar {
                                        "Pinned"
                                    } else {
                                        "Pin Top Bar"
                                    },
                                    ext.pinned_to_toolbar,
                                    theme,
                                )
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let id = id_pin.clone();
                                    this.controller
                                        .update(cx, |c, cx| c.toggle_extension_pin(id, cx));
                                })),
                            )
                            .when(has_popup, |d| {
                                d.child(
                                    pill_btn(
                                        SharedString::from(format!("ext-pop-{i}")),
                                        "Popup",
                                        false,
                                        theme,
                                    )
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        let id = id_popup.clone();
                                        this.controller
                                            .update(cx, |c, cx| c.open_extension_popup(id, cx));
                                    })),
                                )
                            })
                            .when(has_options, |d| {
                                d.child(
                                    pill_btn(
                                        SharedString::from(format!("ext-opt-{i}")),
                                        "Options",
                                        false,
                                        theme,
                                    )
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        let id = id_opts.clone();
                                        this.controller
                                            .update(cx, |c, cx| c.open_extension_options(id, cx));
                                    })),
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("ext-del-{i}")))
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded_lg()
                                    .bg(hex_rgba(0xef4444, 0.16))
                                    .border_1()
                                    .border_color(hex_rgba(0xef4444, 0.45))
                                    .text_xs()
                                    .text_color(hex_rgba(0xfca5a5, 1.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hex_rgba(0xef4444, 0.28)))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        let id = id_rm.clone();
                                        this.controller
                                            .update(cx, |c, cx| c.remove_extension(id, cx));
                                    }))
                                    .child("Remove"),
                            ),
                    )
                    .into_any_element()
            })
            .collect()
    };

    let discovered_rows: Vec<_> = if discovered.is_empty() {
        vec![
            div()
                .px(px(12.))
                .py(px(10.))
                .rounded_lg()
                .bg(hex_rgba(theme.frame_bg, 0.7))
                .text_xs()
                .text_color(hex_rgba(theme.text_muted, 0.9))
                .child("No extensions discovered in local Chrome, Edge, Brave, Vivaldi, or Opera profiles.")
                .into_any_element(),
        ]
    } else {
        discovered
            .into_iter()
            .enumerate()
            .map(|(i, ext)| {
                let meta = if ext.version.trim().is_empty() {
                    ext.store_id.clone()
                } else {
                    format!("v{} · {}", ext.version, ext.store_id)
                };
                div()
                    .id(SharedString::from(format!("ext-disc-{i}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(9.))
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
                                            .child(SharedString::from(ext.browser_label)),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded_md()
                                            .bg(hex_rgba(theme.surface_bg, 0.9))
                                            .text_xs()
                                            .text_color(hex_rgba(theme.text_muted, 0.92))
                                            .child(SharedString::from(ext.profile_name)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(hex_rgba(theme.text_primary, 0.98))
                                            .truncate()
                                            .child(SharedString::from(ext.name)),
                                    ),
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
                        pill_btn(
                            SharedString::from(format!("ext-imp-{i}")),
                            "Import",
                            true,
                            theme,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.import_discovered_browser_extension(i, cx);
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
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(10.))
                .child(section_heading(
                    "Chrome Extensions",
                    "Install MV3/MV2 extensions from Chrome Web Store, Edge Add-ons, .crx/.zip archives, unpacked folders, or local browsers.",
                    theme,
                ))
                .child(
                    div()
                        .px(px(10.))
                        .py(px(4.))
                        .rounded_full()
                        .bg(hex_rgba(theme.surface_bg, 0.92))
                        .border_1()
                        .border_color(hex_rgba(theme.border, 0.65))
                        .text_xs()
                        .text_color(hex_rgba(theme.text_primary, 0.95))
                        .child(SharedString::from(format!(
                            "Profile: {}",
                            active_profile.name
                        ))),
                ),
        )
        .when(active_profile.incognito, |d| {
            d.child(
                div()
                    .p(px(12.))
                    .rounded_xl()
                    .bg(hex_rgba(0xf59e0b, 0.14))
                    .border_1()
                    .border_color(hex_rgba(0xf59e0b, 0.55))
                    .text_xs()
                    .text_color(hex_rgba(0xfef3c7, 0.98))
                    .child("Active Space uses a Private/Incognito profile. Switch to a standard profile in Profiles & Spaces to install or run extensions."),
            )
        })
        .when_some(banner_text, |d, msg| {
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
                .child(
                    div()
                        .text_sm()
                        .text_color(hex_rgba(theme.text_primary, 1.0))
                        .child("Install Extension"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(extension_store_input_tf))
                        .child(
                            pill_btn("ext-store-install", "Install from Store", true, theme)
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    let raw = extension_store_input_install
                                        .read(cx)
                                        .text()
                                        .trim()
                                        .to_owned();
                                    if !raw.is_empty() {
                                        extension_store_input_install
                                            .update(cx, |tf, cx| tf.set_text("", window, cx));
                                        this.controller.update(cx, |c, cx| {
                                            c.install_extension_from_store_input(raw, cx);
                                        });
                                    }
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(
                            pill_btn("ext-crx-pick", "Install .crx / .zip...", false, theme)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    let ctrl = this.controller.clone();
                                    cx.spawn(async move |_this, cx| {
                                        let (tx, rx) = flume::bounded(1);
                                        std::thread::spawn(move || {
                                            let picked = rfd::FileDialog::new()
                                                .add_filter("Chrome Extension", &["crx", "zip"])
                                                .pick_file();
                                            let _ = tx.send(picked);
                                        });
                                        if let Ok(Some(path)) = rx.recv_async().await {
                                            let _ = cx.update(|cx| {
                                                ctrl.update(cx, |c, cx| {
                                                    c.install_extension_from_archive(path, cx);
                                                });
                                            });
                                        }
                                    })
                                    .detach();
                                })),
                        )
                        .child(
                            pill_btn("ext-unpacked-pick", "Load Unpacked Folder...", false, theme)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    let ctrl = this.controller.clone();
                                    cx.spawn(async move |_this, cx| {
                                        let (tx, rx) = flume::bounded(1);
                                        std::thread::spawn(move || {
                                            let picked = rfd::FileDialog::new().pick_folder();
                                            let _ = tx.send(picked);
                                        });
                                        if let Ok(Some(dir)) = rx.recv_async().await {
                                            let _ = cx.update(|cx| {
                                                ctrl.update(cx, |c, cx| {
                                                    c.install_extension_from_unpacked_folder(
                                                        dir, false, cx,
                                                    );
                                                });
                                            });
                                        }
                                    })
                                    .detach();
                                })),
                        ),
                ),
        )
        .child(
            section_card(theme)
                .child(
                    div()
                        .text_sm()
                        .text_color(hex_rgba(theme.text_primary, 1.0))
                        .child("Installed Extensions"),
                )
                .child(div().flex().flex_col().gap(px(8.)).children(installed_rows)),
        )
        .child(
            section_card(theme)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .text_color(hex_rgba(theme.text_primary, 1.0))
                                .child("Import from Local Chromium Browsers"),
                        )
                        .child(
                            pill_btn("ext-disc-refresh", "Refresh", false, theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        c.refresh_browser_profiles(cx);
                                        c.refresh_extensions_discovery(cx);
                                    });
                                }),
                            ),
                        ),
                )
                .child(div().flex().flex_col().gap(px(8.)).children(discovered_rows)),
        )
        .into_any_element()
}

pub(super) fn render_shortcuts_section(
    win: &BrowserWindow,
    theme: &SpaceTheme,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (overrides, recording) = {
        let ctrl = win.controller.read(cx);
        (ctrl.data.shortcut_overrides.clone(), ctrl.recording_shortcut)
    };
    let conflicts = arc_core::shortcuts::conflicting_ids(&overrides);

    let rows: Vec<AnyElement> = arc_core::shortcuts::BINDINGS
        .iter()
        .map(|&(id, label, _)| {
            let is_recording = recording == Some(id);
            let is_custom = overrides.contains_key(id);
            let chord = if is_recording {
                "Press keys… (Esc cancels)".to_owned()
            } else {
                arc_core::shortcuts::binding_for(id, &overrides)
            };
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .py(px(5.))
                .border_b_1()
                .border_color(subtle_white(0.05))
                .child(
                    div()
                        .text_xs()
                        .text_color(hex_rgba(theme.text_primary, 0.92))
                        .child(label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when(conflicts.contains(id), |d| {
                            d.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(hex_rgba(0xF87171, 1.0))
                                    .child("Conflict"),
                            )
                        })
                        .when(is_custom, |d| {
                            d.child(
                                pill_btn(SharedString::from(format!("sc-reset-{id}")), "Reset", false, theme)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.controller
                                            .update(cx, |c, cx| c.reset_shortcut(Some(id), cx));
                                    })),
                            )
                        })
                        .child(
                            pill_btn(SharedString::from(format!("sc-{id}")), &chord, is_recording, theme)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller
                                        .update(cx, |c, cx| c.start_recording_shortcut(id, cx));
                                })),
                        ),
                )
                .into_any_element()
        })
        .collect();

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(section_heading(
            "Keyboard Shortcuts",
            "Click a shortcut, then press the new key combination (needs Ctrl or Alt, or an F-key). Escape is fixed.",
            theme,
        ))
        .child(
            section_card(theme)
                .child(
                    div().flex().justify_end().child(
                        pill_btn("sc-reset-all", "Reset All", false, theme).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| c.reset_shortcut(None, cx));
                            },
                        )),
                    ),
                )
                .child(div().flex().flex_col().children(rows)),
        )
        .into_any_element()
}
