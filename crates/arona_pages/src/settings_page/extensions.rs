use crate::theme_util::spx;
use super::*;

type Ctrl = crate::state::BrowserController;

/// Card heading with a one-line explanation under it.
fn card_header(title: &str, desc: impl Into<SharedString>, theme: &SpaceTheme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(card_title(title, theme))
        .child(card_note(desc, theme))
}

/// Card heading with a button on the right.
fn card_header_with(
    title: &str,
    desc: impl Into<SharedString>,
    action: gpui::Stateful<Div>,
    theme: &SpaceTheme,
) -> Div {
    div()
        .flex()
        .items_start()
        .justify_between()
        .gap(px(12.))
        .child(card_header(title, desc, theme).flex_1().min_w_0())
        .child(action.flex_none())
}

/// Grey placeholder shown in place of an empty list.
fn empty_note(text: impl Into<SharedString>, theme: &SpaceTheme) -> AnyElement {
    let note = div()
        .px(px(12.))
        .py(px(10.))
        .rounded_lg()
        .bg(hex_rgba(linear_ctrl(), 0.6))
        .child(card_note(text, theme));
    glide("empty", note).into_any_element()
}

/// One row in a list (profile, Space, rule, feed, extension). `selected` highlights it.
fn item_row(id: impl Into<ElementId>, selected: bool, theme: &SpaceTheme) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.))
        .px(px(12.))
        .py(px(8.))
        .rounded_lg()
        .text_xs()
        .border_1()
        .when(selected, |d| {
            d.bg(hex_rgba(theme.accent, 0.18))
                .border_color(hex_rgba(theme.accent, 0.55))
        })
        .when(!selected, |d| {
            d.bg(hex_rgba(linear_ctrl(), 0.6))
                .border_color(subtle_white(0.06))
        })
        .eased()
}

/// Small grey tag, e.g. "Private" or a version number.
fn badge(text: impl Into<SharedString>, theme: &SpaceTheme) -> Div {
    div()
        .flex_none()
        .px(px(7.))
        .py(px(2.))
        .rounded_md()
        .bg(hex_rgba(theme.surface_bg, 0.9))
        .text_xs()
        .text_color(hex_rgba(theme.text_muted, 0.95))
        .child(text.into())
}

/// Red button for removing or deleting something. The caller adds the click handler.
fn danger_btn(id: impl Into<ElementId>, label: &str) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(spx(28.))
        .px(px(12.))
        .rounded_md()
        .bg(hex_rgba(0xef4444, 0.16))
        .border_1()
        .border_color(hex_rgba(0xef4444, 0.45))
        .text_xs()
        .text_color(hex_rgba(0xfca5a5, 1.0))
        .hover(|s| s.bg(hex_rgba(0xef4444, 0.28)))
        .tactile()
        .child(label.to_owned())
}

/// Small grey label in front of a row of choice buttons, e.g. "Open in:".
fn field_label(text: &'static str, theme: &SpaceTheme) -> Div {
    div()
        .text_xs()
        .text_color(hex_rgba(theme.text_muted, 0.9))
        .child(text)
}

/// "1 item" / "3 items".
fn count_label(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

pub(super) fn render_profiles_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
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

    let can_delete_profiles = profiles.len() > 1;
    let profile_rows: Vec<_> = profiles
        .iter()
        .enumerate()
        .map(|(i, prof)| {
            let pid = prof.id;
            let is_cur = pid == active_profile_id;
            let row = item_row(SharedString::from(format!("set-pr-row-{i}")), is_cur, theme)
                .when(!is_cur, |d| d.hover(|s| s.bg(subtle_white(0.08))))
                .child(
                    div()
                        .id(SharedString::from(format!("set-pr-switch-{i}")))
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .truncate()
                                .text_color(hex_rgba(theme.text_primary, 0.96))
                                .child(SharedString::from(prof.name.clone())),
                        )
                        .child(badge(
                            if prof.incognito { "Private" } else { "Standard" },
                            theme,
                        ))
                        .tactile()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                if let Some(sp) = c.data.active_space_mut() {
                                    sp.profile_id = pid;
                                }
                                c.sync_adblock_to_engine(cx);
                                c.save_now();
                                cx.notify();
                            });
                        })),
                )
                .when(can_delete_profiles, |d| {
                    d.child(arrive(
                        danger_btn(SharedString::from(format!("set-pr-del-{i}")), "Remove")
                            .flex_none()
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.controller
                                    .update(cx, |c, cx| c.delete_profile(pid, cx));
                            })),
                        "remove",
                        Tween::Enter,
                        0.,
                    ))
                });
            glide(pid.0, row)
        })
        .collect();

    let can_delete_spaces = spaces.len() > 1;
    let space_rows: Vec<_> = spaces
        .iter()
        .enumerate()
        .map(|(i, sp)| {
            let sid = sp.id;
            let is_cur = sid == active_space_id;
            let items = count_label(sp.pinned.len() + sp.today.len(), "item");
            let row = item_row(SharedString::from(format!("set-sp-row-{i}")), is_cur, theme)
                .when(!is_cur, |d| d.hover(|s| s.bg(subtle_white(0.08))))
                .child(
                    div()
                        .id(SharedString::from(format!("set-sp-switch-{i}")))
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .overflow_hidden()
                                .text_color(hex_rgba(theme.text_primary, 0.96))
                                .child(SharedString::from(sp.icon.clone()))
                                .child(div().truncate().child(SharedString::from(sp.name.clone()))),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(hex_rgba(theme.text_muted, 0.9))
                                .child(if is_cur { format!("Current · {items}") } else { items }),
                        )
                        .tactile()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.switch_space(sid, cx));
                        })),
                )
                .when(can_delete_spaces, |d| {
                    d.child(arrive(
                        danger_btn(SharedString::from(format!("set-sp-del-{i}")), "Remove")
                            .flex_none()
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.controller
                                    .update(cx, |c, cx| c.delete_space(sid, cx));
                            })),
                        "remove",
                        Tween::Enter,
                        0.,
                    ))
                });
            glide(sid.0, row)
        })
        .collect();

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section_heading(
            "Profiles & Spaces",
            "Spaces group your tabs. Each Space uses a profile, which keeps its own cookies, sign-ins and extensions.",
            theme,
        ))
        .child(
            section_card(theme)
                .child(card_header(
                    "Profile for this Space",
                    "Click a profile to use it in the current Space, or remove profiles you no longer need. At least one profile must remain.",
                    theme,
                ))
                .child(glide_scope("pr-rows", div().flex().flex_col().gap(px(6.)).children(profile_rows)))
                .child(card_note("New profile", theme))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(new_profile_name_tf))
                        .child(
                            pill_btn(
                                "set-prof-incognito",
                                if incognito_new { "Type: Private" } else { "Type: Standard" },
                                incognito_new,
                                theme,
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.new_profile_incognito = !this.new_profile_incognito;
                                cx.notify();
                            })),
                        )
                        .child(
                            pill_btn("set-prof-create", "Create and use", true, theme).on_click(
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
                                            c.sync_adblock_to_engine(cx);
                                            c.save_now();
                                            cx.notify();
                                        });
                                    }
                                }),
                            ),
                        ),
                ),
        )
        .child(glide(
            "pr-spaces",
            section_card(theme)
                .child(card_header_with(
                    "Spaces",
                    "Click a Space to switch to it, or remove Spaces you no longer need. At least one Space must remain.",
                    pill_btn("set-sp-create", "New Space", true, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.execute_action(arona_core::BrowserAction::NewSpace, cx);
                            });
                        },
                    )),
                    theme,
                ))
                .child(glide_scope("sp-rows", div().flex().flex_col().gap(px(6.)).children(space_rows))),
        ))
        .child(glide("pr-sites", {
            let atc_space_pills: Vec<_> = spaces
                .iter()
                .enumerate()
                .map(|(i, sp)| {
                    let sid = sp.id;
                    let pill = pill_btn(
                        SharedString::from(format!("set-atc-sp-{i}")),
                        &format!("{} {}", sp.icon, sp.name),
                        selected_atc_space == sid,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(inputs) = &mut this.settings_inputs {
                            inputs.selected_air_traffic_space = Some(sid);
                        }
                        cx.notify();
                    }));
                    glide(sid.0, pill)
                })
                .collect();

            let atc_rows: Vec<AnyElement> = if air_traffic_rules.is_empty() {
                vec![empty_note(
                    "No rules yet. Pick a Space, type a site and click Add rule.",
                    theme,
                )]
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
                            .unwrap_or_else(|| "Deleted Space".to_owned());
                        let row = item_row(SharedString::from(format!("set-atc-row-{i}")), false, theme)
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
                                            .child("opens in"),
                                    )
                                    .child(badge(target_label, theme)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_none()
                                    .gap(px(6.))
                                    .child(
                                        crate::theme_util::switch(SharedString::from(format!("set-atc-tog-{i}")), rule.enabled, theme)
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            this.controller.update(cx, |c, cx| {
                                                c.toggle_air_traffic_rule(rule_id, cx);
                                            });
                                        })),
                                    )
                                    .child(
                                        danger_btn(
                                            SharedString::from(format!("set-atc-del-{i}")),
                                            "Remove",
                                        )
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            this.controller.update(cx, |c, cx| {
                                                c.remove_air_traffic_rule(rule_id, cx);
                                            });
                                        })),
                                    ),
                            );
                        glide(rule_id, row).into_any_element()
                    })
                    .collect()
            };

            section_card(theme)
                .child(card_header(
                    "Open sites in a chosen Space",
                    "New links to a matching site open in the Space you pick. Type a site like github.com, or a site and path like github.com/my-team.",
                    theme,
                ))
                .child(glide_scope(
                    "atc-spaces",
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(field_label("Open in:", theme))
                        .children(atc_space_pills),
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(air_traffic_pattern_tf))
                        .child(
                            pill_btn("set-atc-add", "Add rule", true, theme).on_click(cx.listener(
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
                .child(glide_scope("atc-rows", div().flex().flex_col().gap(px(6.)).children(atc_rows)))
        }))
        .child(glide("pr-live", {
            let folder_pills: Vec<_> = active_folders
                .iter()
                .enumerate()
                .map(|(i, (fid, fname))| {
                    let fid = *fid;
                    pill_btn(
                        SharedString::from(format!("set-lf-fld-{i}")),
                        fname,
                        selected_live_folder == Some(fid),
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
                vec![empty_note(
                    "No live folders yet. Pick a folder, paste a feed address and click Add feed.",
                    theme,
                )]
            } else {
                live_folders
                    .iter()
                    .enumerate()
                    .map(|(i, lf)| {
                        let fid = lf.folder_id;
                        let folder_label = folder_name_across_spaces(&spaces, fid);
                        let sync_status = match (&lf.last_error, lf.last_synced_at) {
                            (Some(err), _) => format!("Couldn't update: {err}"),
                            (None, Some(dt)) => format!(
                                "Updated {} · checks every {} min",
                                format_sync_timestamp(dt),
                                lf.refresh_minutes
                            ),
                            (None, None) => {
                                format!("Not updated yet · checks every {} min", lf.refresh_minutes)
                            }
                        };
                        let has_err = lf.last_error.is_some();

                        let row = item_row(SharedString::from(format!("set-lf-row-{i}")), false, theme)
                            .flex_wrap()
                            .py(px(9.))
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
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(hex_rgba(theme.text_primary, 0.96))
                                            .child(SharedString::from(folder_label)),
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
                                            "Update now",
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
                                        danger_btn(
                                            SharedString::from(format!("set-lf-det-{i}")),
                                            "Remove feed",
                                        )
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            this.controller.update(cx, |c, cx| {
                                                c.remove_live_folder_feed(fid, cx);
                                            });
                                        })),
                                    ),
                            );
                        glide(fid.0, row).into_any_element()
                    })
                    .collect()
            };

            section_card(theme)
                .child(card_header(
                    "Live folders",
                    "Fill a pinned folder with the newest links from a news feed (RSS or Atom) or a GitHub API address. The folder updates by itself.",
                    theme,
                ))
                .when(active_folders.is_empty(), |d| {
                    let note = card_note(
                        "This Space has no pinned folders yet. Create one in the sidebar first.",
                        theme,
                    );
                    d.child(arrive(note, "lf-no-folders", Tween::Enter, 6.))
                })
                .when(!active_folders.is_empty(), |d| {
                    d.child(arrive(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .child(field_label("Folder:", theme))
                            .children(folder_pills),
                        // Another Space has other folders.
                        format!("lf-folders-{}", active_space_id.0),
                        Tween::Enter,
                        6.,
                    ))
                    .child(arrive(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_1().child(live_folder_url_tf))
                            .child(
                                pill_btn("set-lf-attach", "Add feed", true, theme).on_click(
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
                        "lf-add",
                        Tween::Enter,
                        6.,
                    ))
                })
                .child(glide_scope("lf-rows", div().flex().flex_col().gap(px(6.)).children(lf_rows)))
        }))
        .into_any_element()
}

fn extension_source_label(source: &ExtensionSource) -> String {
    match source {
        ExtensionSource::ChromeWebStore => "Chrome Web Store".to_owned(),
        ExtensionSource::EdgeAddons => "Edge Add-ons".to_owned(),
        ExtensionSource::CrxOrZip => "From file".to_owned(),
        ExtensionSource::Unpacked => "Unpacked folder".to_owned(),
        ExtensionSource::ImportedBrowser(label) => format!("Copied from {label}"),
    }
}

/// Adds a click handler that runs `action` on the extension with `runtime_id`.
fn on_ext_click(
    el: gpui::Stateful<Div>,
    runtime_id: &str,
    action: fn(&mut Ctrl, String, &mut Context<Ctrl>),
    cx: &mut Context<PagesView>,
) -> gpui::Stateful<Div> {
    let runtime_id = runtime_id.to_owned();
    el.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
        let id = runtime_id.clone();
        this.controller.update(cx, |c, cx| action(c, id, cx));
    }))
}

/// Opens a native file/folder picker on a background thread, then hands the result to
/// `install` on the UI thread. Does nothing if the user cancels.
fn pick_and_install(
    this: &mut PagesView,
    pick: fn() -> Option<PathBuf>,
    install: fn(&mut Ctrl, PathBuf, &mut Context<Ctrl>),
    cx: &mut Context<PagesView>,
) {
    let ctrl = this.controller.clone();
    cx.spawn(async move |_this, cx| {
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(pick());
        });
        if let Ok(Some(path)) = rx.recv_async().await {
            let _ = cx.update(|cx| {
                ctrl.update(cx, |c, cx| install(c, path, cx));
            });
        }
    })
    .detach();
}

pub(super) fn render_extensions_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    if cfg!(target_os = "android") {
        return div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(section_heading(
                "Extensions",
                "Chrome extensions are available on Arona Desktop.",
                theme,
            ))
            .child(
                section_card(theme)
                    .child(card_title("Desktop only", theme))
                    .child(card_note(
                        "Chrome (CRX) extensions run on Arona Desktop only. Your synced extension list is kept untouched, so your extensions are still there on your computer.",
                        theme,
                    )),
            )
            .into_any_element();
    }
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
        status_msg.or_else(|| Some("Installing extension…".to_owned()))
    } else {
        status_msg
    };

    let installed_rows: Vec<_> = if installed.is_empty() {
        vec![empty_note(
            "No extensions for this profile yet. Add one above, or copy one from another browser below.",
            theme,
        )]
    } else {
        installed
            .into_iter()
            .zip(icons)
            .enumerate()
            .map(|(i, (ext, icon_opt))| {
                let rid = ext.runtime_id.clone();
                let has_popup = ext.default_popup.is_some();
                let has_options = ext.options_page.is_some();
                let has_user_scripts = ext.has_user_scripts;
                let user_scripts_allowed = ext.user_scripts_allowed;
                let source_text = extension_source_label(&ext.source);

                let icon_el = match icon_opt {
                    Some(img_arc) => img(img_arc)
                        .w(px(28.))
                        .h(spx(28.))
                        .rounded_md()
                        .object_fit(ObjectFit::Contain)
                        .flex_none()
                        .into_any_element(),
                    None => div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(28.))
                        .h(spx(28.))
                        .flex_none()
                        .rounded_md()
                        .bg(hex_rgba(theme.surface_bg, 0.95))
                        .border_1()
                        .border_color(hex_rgba(theme.border, 0.6))
                        .child(ctrl_svg(Icon::Extensions, 16., hex_rgba(theme.text_primary, 0.85)))
                        .into_any_element(),
                };

                let row = item_row(SharedString::from(format!("ext-inst-{i}")), false, theme)
                    .flex_wrap()
                    .py(px(10.))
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
                                                    .text_color(hex_rgba(theme.text_primary, 0.98))
                                                    .truncate()
                                                    .child(SharedString::from(ext.name)),
                                            )
                                            .when(!ext.version.trim().is_empty(), |d| {
                                                d.child(badge(format!("v{}", ext.version), theme))
                                            })
                                            .child(badge(source_text, theme)),
                                    )
                                    .when(!ext.description.trim().is_empty(), |d| {
                                        d.child(
                                            div()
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
                            .child(on_ext_click(
                                crate::theme_util::switch(SharedString::from(format!("ext-tog-{i}")), ext.enabled, theme),
                                &rid,
                                Ctrl::toggle_extension_enabled,
                                cx,
                            ))
                            .child(on_ext_click(
                                pill_btn(
                                    SharedString::from(format!("ext-pin-{i}")),
                                    if ext.pinned_to_toolbar {
                                        "Pinned to toolbar"
                                    } else {
                                        "Pin to toolbar"
                                    },
                                    ext.pinned_to_toolbar,
                                    theme,
                                ),
                                &rid,
                                Ctrl::toggle_extension_pin,
                                cx,
                            ))
                            .when(has_popup, |d| {
                                d.child(on_ext_click(
                                    pill_btn(
                                        SharedString::from(format!("ext-pop-{i}")),
                                        "Open popup",
                                        false,
                                        theme,
                                    ),
                                    &rid,
                                    Ctrl::open_extension_popup,
                                    cx,
                                ))
                            })
                            .when(has_options, |d| {
                                d.child(on_ext_click(
                                    pill_btn(
                                        SharedString::from(format!("ext-opt-{i}")),
                                        "Options",
                                        false,
                                        theme,
                                    ),
                                    &rid,
                                    Ctrl::open_extension_options,
                                    cx,
                                ))
                            })
                            .when(has_user_scripts, |d| {
                                d.child(on_ext_click(
                                    pill_btn(
                                        SharedString::from(format!("ext-us-{i}")),
                                        "Allow user scripts",
                                        user_scripts_allowed,
                                        theme,
                                    ),
                                    &rid,
                                    Ctrl::toggle_extension_user_scripts,
                                    cx,
                                ))
                            })
                            .child(on_ext_click(
                                danger_btn(SharedString::from(format!("ext-del-{i}")), "Remove"),
                                &rid,
                                Ctrl::remove_extension,
                                cx,
                            )),
                    );
                glide(rid, row).into_any_element()
            })
            .collect()
    };

    let discovered_rows: Vec<_> = if discovered.is_empty() {
        vec![empty_note(
            "No extensions found in Chrome, Edge, Brave, Vivaldi or Opera on this computer.",
            theme,
        )]
    } else {
        discovered
            .into_iter()
            .enumerate()
            .map(|(i, ext)| {
                let meta = if ext.version.trim().is_empty() {
                    format!("ID {}", ext.store_id)
                } else {
                    format!("v{} · ID {}", ext.version, ext.store_id)
                };
                let id = ext.folder_path.display().to_string();
                let row = item_row(SharedString::from(format!("ext-disc-{i}")), false, theme)
                    .flex_wrap()
                    .py(px(9.))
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
                                            .text_color(hex_rgba(theme.text_primary, 0.98))
                                            .truncate()
                                            .child(SharedString::from(ext.name)),
                                    )
                                    .child(badge(
                                        format!("{} · {}", ext.browser_label, ext.profile_name),
                                        theme,
                                    )),
                            )
                            .child(
                                div()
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
                    );
                glide(id, row).into_any_element()
            })
            .collect()
    };

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section_heading(
            "Extensions",
            "Add Chrome extensions from the Chrome Web Store, Edge Add-ons, a file or a folder, or copy them from another browser on this computer.",
            theme,
        ))
        .when(active_profile.incognito, |d| {
            d.child(glide(
                "ext-private",
                div()
                    .p(px(12.))
                    .rounded_lg()
                    .bg(hex_rgba(0xf59e0b, 0.14))
                    .border_1()
                    .border_color(hex_rgba(0xf59e0b, 0.55))
                    .text_xs()
                    .text_color(hex_rgba(0xfef3c7, 0.98))
                    .child("This Space uses a private profile, and extensions don't run in private profiles. Pick a standard profile under Profiles & Spaces to use extensions."),
            ))
        })
        .when_some(banner_text, |d, msg| {
            d.child(glide(
                "ext-status",
                div()
                    .p(px(12.))
                    .rounded_lg()
                    .bg(hex_rgba(theme.accent, 0.14))
                    .border_1()
                    .border_color(hex_rgba(theme.accent, 0.6))
                    .text_xs()
                    .text_color(hex_rgba(theme.text_primary, 0.98))
                    .child(SharedString::from(msg)),
            ))
        })
        .child(glide(
            "ext-updates",
            section_card(theme)
                .child(card_title("Updates", theme))
                .child(super::general::setting_row(
                    "Extension updates",
                    "Web Store and Edge Add-ons extensions are checked once after Arona starts. Disabled ones are left alone.",
                    pill_btn("ext-check-updates", "Check for updates", false, theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.check_extension_updates(true, cx));
                        }),
                    ),
                    theme,
                )),
        ))
        .child(glide(
            "ext-add",
            section_card(theme)
                .child(card_header(
                    "Add an extension",
                    "Paste a Chrome Web Store or Edge Add-ons link, or just the extension's ID.",
                    theme,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(extension_store_input_tf))
                        .child(
                            pill_btn("ext-store-install", "Install", true, theme).on_click(
                                cx.listener(move |this, _: &ClickEvent, window, cx| {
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
                                }),
                            ),
                        ),
                )
                .child(card_note(
                    "Or install from your computer: a downloaded .crx or .zip file, or an unpacked extension folder (for developers).",
                    theme,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(
                            pill_btn("ext-crx-pick", "Choose .crx or .zip file…", false, theme)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    pick_and_install(
                                        this,
                                        || {
                                            crate::file_dialog::FileDialog::new()
                                                .add_filter("Chrome Extension", &["crx", "zip"])
                                                .pick_file()
                                        },
                                        Ctrl::install_extension_from_archive,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            pill_btn("ext-unpacked-pick", "Choose unpacked folder…", false, theme)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    pick_and_install(
                                        this,
                                        || crate::file_dialog::FileDialog::new().pick_folder(),
                                        |c, dir, cx| {
                                            c.install_extension_from_unpacked_folder(dir, false, cx)
                                        },
                                        cx,
                                    );
                                })),
                        ),
                ),
        ))
        .child(glide(
            "ext-installed",
            section_card(theme)
                .child(card_header(
                    "Installed extensions",
                    format!(
                        "These belong to the profile \"{}\". Other profiles have their own extensions.",
                        active_profile.name
                    ),
                    theme,
                ))
                .child(glide_scope("ext-rows", div().flex().flex_col().gap(px(8.)).children(installed_rows))),
        ))
        .child(glide(
            "ext-copy",
            section_card(theme)
                .child(card_header_with(
                    "Copy from another browser",
                    "Extensions found in Chrome, Edge, Brave, Vivaldi or Opera on this computer. Click Import to add one here.",
                    pill_btn("ext-disc-refresh", "Scan again", false, theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                c.refresh_browser_profiles(cx);
                                c.refresh_extensions_discovery(cx);
                            });
                        }),
                    ),
                    theme,
                ))
                .child(glide_scope("disc-rows", div().flex().flex_col().gap(px(8.)).children(discovered_rows))),
        ))
        .into_any_element()
}

pub(super) fn render_shortcuts_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let (overrides, recording) = {
        let ctrl = win.controller.read(cx);
        (ctrl.data.shortcut_overrides.clone(), ctrl.recording_shortcut)
    };
    let conflicts = arona_core::shortcuts::conflicting_ids(&overrides);

    let rows: Vec<AnyElement> = arona_core::shortcuts::BINDINGS
        .iter()
        .map(|&(id, label, _)| {
            let is_recording = recording == Some(id);
            let is_custom = overrides.contains_key(id);
            let chord = if is_recording {
                "Press keys… (Esc to cancel)".to_owned()
            } else {
                arona_core::shortcuts::binding_for(id, &overrides)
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
                            d.child(arrive(
                                div()
                                    .text_size(spx(11.))
                                    .text_color(hex_rgba(0xF87171, 1.0))
                                    .child("Same keys as another"),
                                format!("sc-conflict-{id}"),
                                Tween::Enter,
                                0.,
                            ))
                        })
                        .when(is_custom, |d| {
                            d.child(arrive(
                                pill_btn(SharedString::from(format!("sc-reset-{id}")), "Reset", false, theme)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.controller
                                            .update(cx, |c, cx| c.reset_shortcut(Some(id), cx));
                                    })),
                                format!("sc-reset-in-{id}"),
                                Tween::Enter,
                                0.,
                            ))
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
        .gap(px(14.))
        .child(section_heading(
            "Keyboard Shortcuts",
            "Change the keys for common actions.",
            theme,
        ))
        .child(
            section_card(theme)
                .child(card_header_with(
                    "Shortcuts",
                    "Click a shortcut, then press the new keys. Use Ctrl or Alt with another key, or an F-key. Escape can't be changed.",
                    pill_btn("sc-reset-all", "Reset all", false, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.reset_shortcut(None, cx));
                        },
                    )),
                    theme,
                ))
                .when(!conflicts.is_empty(), |d| {
                    let note =
                        card_note("Some shortcuts use the same keys. Change one of them so both work.", theme);
                    d.child(arrive(note, "sc-conflicts", Tween::Enter, 6.))
                })
                .child(glide("sc-rows", div().flex().flex_col().children(rows))),
        )
        .into_any_element()
}
