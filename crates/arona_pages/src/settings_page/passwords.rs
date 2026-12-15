use crate::theme_util::spx;
use crate::theme_util::ink;
use super::*;

/// Grey box shown in place of an empty list, telling the user what to do.
fn empty_note(text: &'static str) -> AnyElement {
    div()
        .px(px(12.))
        .py(px(12.))
        .rounded_md()
        .bg(hex_rgba(linear_ctrl(), 0.6))
        .text_xs()
        .line_height(spx(17.))
        .text_color(hex_rgba(ink(0xA4A9B6, true), 0.95))
        .child(text)
        .into_any_element()
}

/// Vertical list of rows, or the empty note when there are none.
fn row_list(rows: Vec<AnyElement>, empty: &'static str) -> Div {
    let list = div().flex().flex_col().gap(px(6.));
    if rows.is_empty() {
        list.child(empty_note(empty))
    } else {
        list.children(rows)
    }
}

/// Horizontal, wrapping row of buttons.
fn btn_row() -> Div {
    div().flex().flex_wrap().items_center().gap(px(8.))
}

pub(super) fn render_passwords_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let inputs = win
        .settings_inputs
        .as_ref()
        .expect("settings_inputs initialized");
    let password_search_tf = inputs.password_search.clone();
    let new_pw_url_tf = inputs.new_pw_url.clone();
    let new_pw_user_tf = inputs.new_pw_user.clone();
    let new_pw_pass_tf = inputs.new_pw_pass.clone();
    let new_pw_url_save = new_pw_url_tf.clone();
    let new_pw_user_save = new_pw_user_tf.clone();
    let new_pw_pass_save = new_pw_pass_tf.clone();
    let new_pw_pass_gen = new_pw_pass_tf.clone();
    let autofill_cards = render_autofill_cards(win, theme, cx);

    let (total_count, confirm_clear, filtered) = {
        let query = password_search_tf.read(cx).text().trim();
        let query_is_empty = query.is_empty();
        let ctrl = win.controller.read(cx);
        let entries = &ctrl.password_vault.entries;
        let filtered: Vec<_> = entries
            .iter()
            .filter(|e| {
                query_is_empty
                    || crate::history_page::contains_ascii_ci(&e.title, query)
                    || crate::history_page::contains_ascii_ci(&e.url, query)
                    || crate::history_page::contains_ascii_ci(&e.host, query)
                    || crate::history_page::contains_ascii_ci(&e.username, query)
            })
            .take(150)
            .map(|e| (e.clone(), ctrl.revealed_password_ids.contains(&e.id)))
            .collect();
        (entries.len(), ctrl.confirm_clear_passwords, filtered)
    };

    let hover_bg = subtle_white(0.08);
    let rows: Vec<AnyElement> = filtered
        .into_iter()
        .enumerate()
        .map(|(i, (entry, is_revealed))| {
            let eid = entry.id;
            let pw_display = if is_revealed {
                entry.password.clone()
            } else {
                "••••••••••••".to_owned()
            };
            let user_copy = entry.username.clone();
            let pass_copy = entry.password.clone();
            let open_url = entry.url.clone();
            let sub = if entry.username.is_empty() {
                "(no username)".to_owned()
            } else {
                entry.username.clone()
            };
            let host_label = if !entry.title.trim().is_empty() {
                entry.title.clone()
            } else if !entry.host.is_empty() {
                entry.host.clone()
            } else {
                entry.url.clone()
            };

            div()
                .id(SharedString::from(format!("pw-row-{i}")))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .rounded_md()
                .bg(hex_rgba(linear_ctrl(), 0.6))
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
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(hex_rgba(ink(0xF5F6FA, false), 0.96))
                                        .truncate()
                                        .child(SharedString::from(host_label)),
                                )
                                .when(!entry.source.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded_sm()
                                            .bg(hex_rgba(theme.surface_bg, 0.9))
                                            .text_xs()
                                            .text_color(hex_rgba(theme.accent, 0.95))
                                            .child(SharedString::from(entry.source)),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .text_xs()
                                .text_color(hex_rgba(ink(0xA4A9B6, true), 0.95))
                                .child(div().truncate().child(SharedString::from(sub)))
                                .child(SharedString::from("·"))
                                .child(div().truncate().child(SharedString::from(pw_display))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_none()
                        .gap(px(4.))
                        .child(
                            icon_btn(
                                SharedString::from(format!("pw-vis-{i}")),
                                if is_revealed { "Hide" } else { "Show" },
                                hover_bg,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller
                                    .update(cx, |c, cx| c.toggle_reveal_password(eid, cx));
                            })),
                        )
                        .child(
                            icon_btn(
                                SharedString::from(format!("pw-cu-{i}")),
                                "Copy username",
                                hover_bg,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| {
                                    c.copy_secret_text("username", user_copy.clone(), cx);
                                });
                            })),
                        )
                        .child(
                            icon_btn(
                                SharedString::from(format!("pw-cp-{i}")),
                                "Copy password",
                                hover_bg,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| {
                                    c.copy_secret_text("password", pass_copy.clone(), cx);
                                });
                            })),
                        )
                        .child(
                            icon_btn(
                                SharedString::from(format!("pw-open-{i}")),
                                "Open site",
                                hover_bg,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| {
                                    c.open_url_in_new_tab(open_url.clone(), true, cx);
                                });
                            })),
                        )
                        .child(
                            icon_btn(SharedString::from(format!("pw-del-{i}")), "Delete", hover_bg)
                                .text_color(hex_rgba(0xf87171, 0.95))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller
                                        .update(cx, |c, cx| c.delete_password_entry(eid, cx));
                                })),
                        ),
                )
                .into_any_element()
        })
        .collect();
    let empty_logins = if total_count == 0 {
        "No saved logins yet. Add one below, or import them from another browser."
    } else {
        "No saved logins match your search. Try a different site or username."
    };
    let count_note = match total_count {
        0 => "Nothing saved yet.".to_owned(),
        1 => "1 saved login. Copied passwords are cleared from the clipboard after 30 seconds."
            .to_owned(),
        n => format!(
            "{n} saved logins. Copied passwords are cleared from the clipboard after 30 seconds."
        ),
    };

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section_heading(
            "Passwords",
            "Logins, addresses and cards the browser can fill in for you, encrypted so only your Windows account can open them.",
            theme,
        ))
        .child(
            section_card(theme)
                .child(card_title("Saved logins", theme))
                .child(card_note(count_note, theme))
                .child(password_search_tf)
                .child(row_list(rows, empty_logins)),
        )
        .child(
            section_card(theme)
                .child(card_title("Add a login", theme))
                .child(card_note(
                    "Enter the site address and password; the username is optional. Generate password fills in a strong random one.",
                    theme,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(new_pw_url_tf))
                        .child(div().flex_1().child(new_pw_user_tf))
                        .child(div().flex_1().child(new_pw_pass_tf)),
                )
                .child(
                    btn_row()
                        .child(
                            pill_btn("pw-gen-btn", "Generate password", false, theme).on_click(
                                cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    match generate_password(PasswordGenOptions::default()) {
                                        Ok(pw) => new_pw_pass_gen
                                            .update(cx, |tf, cx| tf.set_text(pw, window, cx)),
                                        Err(err) => this
                                            .controller
                                            .update(cx, |c, cx| c.show_toast(err, cx)),
                                    }
                                }),
                            ),
                        )
                        .child(
                            pill_btn("pw-add-btn", "Save login", true, theme).on_click(
                                cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    let url = new_pw_url_save.read(cx).text().trim().to_owned();
                                    let user = new_pw_user_save.read(cx).text().to_owned();
                                    let pass = new_pw_pass_save.read(cx).text().to_owned();
                                    if url.is_empty() || pass.is_empty() {
                                        this.controller.update(cx, |c, cx| {
                                            c.show_toast("Site URL and password are required", cx);
                                        });
                                        return;
                                    }
                                    new_pw_url_save.update(cx, |tf, cx| tf.set_text("", window, cx));
                                    new_pw_user_save.update(cx, |tf, cx| tf.set_text("", window, cx));
                                    new_pw_pass_save.update(cx, |tf, cx| tf.set_text("", window, cx));
                                    this.controller.update(cx, |c, cx| {
                                        c.add_password_entry(url, user, pass, cx);
                                    });
                                }),
                            ),
                        ),
                ),
        )
        .child(
            section_card(theme)
                .child(card_title("Import, export and clear", theme))
                .child(card_note(
                    "Bring logins over from another browser, or save them to a CSV file. The CSV file is not encrypted, so anyone who opens it can read your passwords.",
                    theme,
                ))
                .child(
                    btn_row()
                        .child(
                            pill_btn("pw-go-import", "Import from another browser", true, theme)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| {
                                        c.open_settings_page(Some(SettingsSection::Import), cx);
                                    });
                                })),
                        )
                        .child(
                            pill_btn("pw-export-csv", "Export to CSV…", false, theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    let ctrl = this.controller.clone();
                                    this.controller.update(cx, |c, cx| {
                                        c.with_reauth(cx, move |_, cx| {
                                            let rx = super::pick_save_path(
                                                cx,
                                                "CSV File",
                                                &["csv"],
                                                "arona-passwords.csv",
                                            );
                                            let ctrl = ctrl.clone();
                                            cx.spawn(async move |_c, cx| {
                                                if let Ok(Some(path)) = rx.recv_async().await {
                                                    let _ = cx.update(|cx| {
                                                        ctrl.update(cx, |c, cx| {
                                                            c.export_passwords_file(path, cx);
                                                        });
                                                    });
                                                }
                                            })
                                            .detach();
                                        });
                                    });
                                }),
                            ),
                        )
                        .child(
                            pill_btn(
                                "pw-clear-all",
                                if confirm_clear {
                                    "Click again to clear all logins"
                                } else {
                                    "Clear all logins"
                                },
                                confirm_clear,
                                theme,
                            )
                            .text_color(hex_rgba(0xf87171, 0.95))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| c.clear_all_passwords(cx));
                            })),
                        ),
                ),
        )
        .children(autofill_cards)
        .into_any_element()
}

/// Saved addresses and cards with an inline add/edit form.
fn render_autofill_cards(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Vec<AnyElement> {
    let inputs = win.settings_inputs.as_ref().expect("settings_inputs initialized");
    let addr_tfs = inputs.address_fields.clone();
    let card_tfs = inputs.card_fields.clone();
    let editing_address = inputs.editing_address;
    let editing_card = inputs.editing_card;
    let (addresses, cards) = {
        let v = &win.controller.read(cx).password_vault;
        (v.addresses.clone(), v.cards.clone())
    };

    let addr_rows: Vec<AnyElement> = addresses
        .into_iter()
        .map(|a| {
            let id = a.id;
            let tfs = addr_tfs.clone();
            let values = [
                a.name.clone(),
                a.organization.clone(),
                a.street.clone(),
                a.city.clone(),
                a.postal_code.clone(),
                a.region.clone(),
                a.country.clone(),
                a.email.clone(),
                a.phone.clone(),
            ];
            vault_row(
                SharedString::from(format!("addr-{id}")),
                a.label(),
                theme,
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    for (tf, v) in tfs.iter().zip(values.clone()) {
                        tf.update(cx, |tf, cx| tf.set_text(v, window, cx));
                    }
                    if let Some(inp) = this.settings_inputs.as_mut() {
                        inp.editing_address = Some(id);
                    }
                    cx.notify();
                }),
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| c.delete_address(id, cx));
                }),
            )
        })
        .collect();

    let card_rows: Vec<AnyElement> = cards
        .into_iter()
        .map(|c| {
            let id = c.id;
            let tfs = card_tfs.clone();
            let values = [
                c.name.clone(),
                c.digits(),
                format!("{:02}", c.exp_month),
                c.exp_year.to_string(),
            ];
            vault_row(
                SharedString::from(format!("card-{id}")),
                format!("{} · {} · {:02}/{}", c.name, c.masked(), c.exp_month, c.exp_year % 100),
                theme,
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    for (tf, v) in tfs.iter().zip(values.clone()) {
                        tf.update(cx, |tf, cx| tf.set_text(v, window, cx));
                    }
                    if let Some(inp) = this.settings_inputs.as_mut() {
                        inp.editing_card = Some(id);
                    }
                    cx.notify();
                }),
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| c.delete_card(id, cx));
                }),
            )
        })
        .collect();

    let addr_save = addr_tfs.clone();
    let card_save = card_tfs.clone();
    vec![
        section_card(theme)
            .child(card_title("Addresses", theme))
            .child(card_note(
                "Offered when you click into an address field on a website.",
                theme,
            ))
            .child(row_list(
                addr_rows,
                "No saved addresses yet. Fill in the fields below and click Save address.",
            ))
            .when(editing_address.is_some(), |d| {
                d.child(card_note("Editing a saved address. Click Update address to save your changes.", theme))
            })
            .child(div().flex().flex_wrap().gap(px(8.)).children(
                addr_tfs.iter().map(|tf| div().w(px(220.)).child(tf.clone())),
            ))
            .child(
                btn_row().child(
                    pill_btn(
                        "addr-save",
                        if editing_address.is_some() { "Update address" } else { "Save address" },
                        true,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let v: Vec<String> =
                            addr_save.iter().map(|tf| tf.read(cx).text().trim().to_owned()).collect();
                        let addr = AddressEntry {
                            id: editing_address.unwrap_or_else(Uuid::nil),
                            name: v[0].clone(),
                            organization: v[1].clone(),
                            street: v[2].clone(),
                            city: v[3].clone(),
                            postal_code: v[4].clone(),
                            region: v[5].clone(),
                            country: v[6].clone(),
                            email: v[7].clone(),
                            phone: v[8].clone(),
                        };
                        if addr.label().is_empty() {
                            this.controller.update(cx, |c, cx| {
                                c.show_toast("Enter at least a name or street", cx);
                            });
                            return;
                        }
                        for tf in &addr_save {
                            tf.update(cx, |tf, cx| tf.set_text("", window, cx));
                        }
                        if let Some(inp) = this.settings_inputs.as_mut() {
                            inp.editing_address = None;
                        }
                        this.controller.update(cx, |c, cx| c.upsert_address(addr, cx));
                    })),
                ),
            )
            .into_any_element(),
        section_card(theme)
            .child(card_title("Payment cards", theme))
            .child(card_note(
                "Card numbers are shown masked and only filled on secure (https) sites after you pick a card. The security code (CVV) is never saved.",
                theme,
            ))
            .child(row_list(
                card_rows,
                "No saved cards yet. Enter the name, card number and expiry (MM and YYYY) below and click Save card.",
            ))
            .when(editing_card.is_some(), |d| {
                d.child(card_note("Editing a saved card. Click Update card to save your changes.", theme))
            })
            .child(div().flex().flex_wrap().gap(px(8.)).children(
                card_tfs.iter().enumerate().map(|(i, tf)| {
                    div().w(px(if i < 2 { 220. } else { 80. })).child(tf.clone())
                }),
            ))
            .child(
                btn_row().child(
                    pill_btn(
                        "card-save",
                        if editing_card.is_some() { "Update card" } else { "Save card" },
                        true,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let v: Vec<String> =
                            card_save.iter().map(|tf| tf.read(cx).text().trim().to_owned()).collect();
                        let card = CardEntry {
                            id: editing_card.unwrap_or_else(Uuid::nil),
                            name: v[0].clone(),
                            number: v[1].clone(),
                            exp_month: v[2].parse().unwrap_or(0),
                            exp_year: v[3].parse().unwrap_or(0),
                        };
                        let valid = (12..=19).contains(&card.digits().len())
                            && (1..=12).contains(&card.exp_month)
                            && card.exp_year >= 2000;
                        if valid {
                            for tf in &card_save {
                                tf.update(cx, |tf, cx| tf.set_text("", window, cx));
                            }
                            if let Some(inp) = this.settings_inputs.as_mut() {
                                inp.editing_card = None;
                            }
                        }
                        this.controller.update(cx, |c, cx| c.upsert_card(card, cx));
                    })),
                ),
            )
            .into_any_element(),
    ]
}

fn vault_row(
    id: SharedString,
    label: String,
    theme: &SpaceTheme,
    on_edit: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_delete: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(id.clone())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .px(px(12.))
        .py(px(8.))
        .rounded_md()
        .bg(hex_rgba(linear_ctrl(), 0.6))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(hex_rgba(ink(0xF5F6FA, false), 0.96))
                .truncate()
                .child(label),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .gap(px(6.))
                .child(pill_btn(SharedString::from(format!("{id}-edit")), "Edit", false, theme).on_click(on_edit))
                .child(
                    pill_btn(SharedString::from(format!("{id}-del")), "Delete", false, theme)
                        .text_color(hex_rgba(0xf87171, 0.95))
                        .on_click(on_delete),
                ),
        )
        .into_any_element()
}
