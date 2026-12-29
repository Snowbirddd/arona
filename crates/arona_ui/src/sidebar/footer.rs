//! Bottom of the sidebar: downloads flyout, Space switcher, profile button and tool buttons.

use arona_ui_kit::motion::Tactile as _;
use super::*;

/// One row of the downloads flyout: name, Open / Show in Folder, status line, progress bar.
fn download_row(
    s: &Sb,
    entry: &arona_core::DownloadEntry,
    cx: &Context<BrowserWindow>,
) -> AnyElement {
    let (theme, accent) = (s.theme, s.pal.accent);
    let dl_id = entry.id;
    let filename = if entry.filename.trim().is_empty() {
        "Download"
    } else {
        entry.filename.as_str()
    };
    let save_path_open = entry.save_path.clone();
    let save_path = entry.save_path.clone();
    let has_path = !entry.save_path.trim().is_empty();
    let is_active = entry.status == DownloadStatus::InProgress;
    let pct = (entry.total_bytes > 0)
        .then(|| (entry.received_bytes as f32 / entry.total_bytes as f32).clamp(0.0, 1.0));
    let meta_text = match entry.status {
        DownloadStatus::InProgress => {
            let size_part = match pct {
                Some(p) => format!(
                    "{} / {} · {}%",
                    format_dl_bytes(entry.received_bytes),
                    format_dl_bytes(entry.total_bytes),
                    (p * 100.0).round() as u32
                ),
                None => format_dl_bytes(entry.received_bytes),
            };
            if entry.speed_bps > 0 {
                format!("{size_part} · {}/s", format_dl_bytes(entry.speed_bps))
            } else {
                size_part
            }
        }
        DownloadStatus::Completed => match entry.total_bytes.max(entry.received_bytes) {
            0 => "Completed".to_owned(),
            sz => format!("Completed · {}", format_dl_bytes(sz)),
        },
        DownloadStatus::Canceled => "Canceled".to_owned(),
        DownloadStatus::Interrupted => "Interrupted".to_owned(),
    };
    let meta_color = match entry.status {
        DownloadStatus::InProgress => accent,
        DownloadStatus::Completed => hex_rgba(theme.text_muted, 0.88),
        DownloadStatus::Canceled | DownloadStatus::Interrupted => hex_rgba(tok(|t| t.danger), 0.92),
    };

    let row = div()
        .id(SharedString::from(format!("sb-dl-row-{dl_id}")))
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(3.))
        .h(spx(42.))
        .px(px(6.))
        .rounded(px(7.))
        .hover(|s| s.bg(subtle_white(0.06)))
        .eased()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_1()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(hex_rgba(theme.text_primary, 0.95))
                        .truncate()
                        .child(SharedString::from(filename.to_owned())),
                )
                .when(entry.status == DownloadStatus::Completed && has_path, |d| {
                    let is_copyable_img = arona_core::is_copyable_image_path(&entry.save_path);
                    let save_path_copy = entry.save_path.clone();
                    let file_btn = |id: String, glyph: Icon, color: u32, label: &'static str| {
                        icon_btn(
                            SharedString::from(id),
                            icon(glyph, 12., hex_rgba(color, 0.88)),
                            subtle_white(0.14),
                        )
                        .h(spx(20.))
                        .px_1()
                        .tooltip(s.pal.tip(label))
                    };
                    d.child(arrive(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(2.))
                            .when(is_copyable_img, |row| {
                                row.child(
                                    file_btn(
                                        format!("sb-dl-copy-img-{dl_id}"),
                                        Icon::Copy,
                                        theme.text_primary,
                                        "Copy Image",
                                    )
                                    .on_click(on_ctrl(cx, move |c, cx| {
                                        c.copy_image_file_to_clipboard(&save_path_copy, cx)
                                    })),
                                )
                            })
                            .child(
                                file_btn(
                                    format!("sb-dl-open-{dl_id}"),
                                    Icon::External,
                                    theme.text_primary,
                                    "Open File",
                                )
                                .on_click(on_ctrl(cx, move |c, cx| {
                                    c.open_download_file(&save_path_open, cx)
                                })),
                            )
                            .child(
                                file_btn(
                                    format!("sb-dl-dir-{dl_id}"),
                                    Icon::Folder,
                                    theme.text_muted,
                                    "Show in Folder",
                                )
                                .on_click(on_ctrl(cx, move |c, cx| {
                                    c.reveal_download_in_folder(&save_path, cx)
                                })),
                            ),
                        "sb-dl-actions-in",
                        arona_motion::Tween::Enter,
                        0.,
                    ))
                }),
        )
        .child(
            div()
                .text_size(spx(10.))
                .text_color(meta_color)
                .truncate()
                .child(SharedString::from(meta_text)),
        )
        .when(is_active, |d| {
            d.child(progress_bar(
                "sb-dl-bar",
                pct.unwrap_or(0.35).clamp(0.04, 1.0),
                subtle_white(0.10),
                accent,
            ))
        });
    glide(("sb-dl-glide", dl_id.as_u64_pair().0), row).into_any_element()
}

/// Thin rounded progress bar whose fill moves to `ratio`.
fn progress_bar(id: impl Into<ElementId>, ratio: f32, track: Rgba, fill: Rgba) -> Div {
    div()
        .w_full()
        .h(px(3.))
        .rounded_full()
        .bg(track)
        .overflow_hidden()
        .child(div().h_full().rounded_full().bg(fill).with_spring(
            id,
            crate::theme_util::spring_to(arona_motion::SpringToken::Reveal, ratio),
            |el, ratio| el.w(relative(ratio.clamp(0.0, 1.0))),
        ))
}

const USAGE_FLYOUT_H: f32 = 168.0;
const VPN_FLYOUT_H: f32 = 132.0;
const VPN_FLYOUT_LIST_H: f32 = 250.0;

fn vpn_card(s: &Sb, win: &BrowserWindow, cx: &Context<BrowserWindow>) -> AnyElement {
    use arona_state::VpnStatus;
    let (theme, pal, c) = (s.theme, s.pal, s.ctrl);
    let on = matches!(c.vpn_status, VpnStatus::Connected | VpnStatus::Connecting);
    let (label, dot) = match &c.vpn_status {
        VpnStatus::Off => ("Off".to_owned(), hex_rgba(theme.text_muted, 0.6)),
        VpnStatus::Connecting => ("Connecting…".to_owned(), pal.accent),
        VpnStatus::Connected => ("Protected".to_owned(), hex_rgba(0x4ade80, 1.0)),
        VpnStatus::Error(e) => (e.clone(), hex_rgba(tok(|t| t.danger), 0.95)),
    };
    let btn = |id: &'static str, text: &'static str| {
        div()
            .id(id)
            .px(px(8.))
            .h(spx(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .bg(pal.chip)
            .text_size(spx(11.))
            .text_color(hex_rgba(theme.text_primary, 0.95))
            .hover(|s| s.bg(subtle_white(0.14)))
            .tactile()
            .child(text)
    };
    let mut card = orbit_glass(
        div().w_full().p_2().rounded(px(10.)).flex().flex_col().gap(px(8.)),
    )
    .bg(hex_rgba(theme.surface_bg, 0.94))
    .child(
        div()
            .px(px(4.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().id("sb-vpn-dot").size(px(6.)).rounded_full().bg(dot).eased())
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hex_rgba(theme.text_primary, 0.96))
                    .child("Mullvad VPN"),
            )
            .child(arrive(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(spx(10.5))
                    .text_color(hex_rgba(theme.text_muted, 0.9))
                    .child(label.clone()),
                SharedString::from(label),
                arona_motion::Tween::Fade,
                0.,
            )),
    );
    if !c.vpn_has_login {
        card = card
            .child(arrive(
                div().px(px(2.)).child(win.vpn_input.clone()),
                "sb-vpn-login-in",
                arona_motion::Tween::Enter,
                0.,
            ))
            .child(
                btn("sb-vpn-login", "Log in & connect").on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        let acc = this.vpn_input.read(cx).text().to_owned();
                        this.controller.update(cx, |c, cx| c.vpn_connect(Some(acc), cx));
                    },
                )),
            );
    } else {
        let cities = c.vpn_cities();
        let list = div()
            .id("sb-vpn-list")
            .h(px(112.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.))
            .when(cities.is_empty(), |d| {
                d.child(
                    div()
                        .p_2()
                        .text_size(spx(10.5))
                        .text_color(hex_rgba(theme.text_muted, 0.9))
                        .child("Loading locations…"),
                )
            })
            .children(cities.into_iter().enumerate().map(|(i, name)| {
                let sel = name == c.data.vpn_city;
                let pick = name.clone();
                div()
                    .id(("sb-vpn-city", i))
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .flex_none()
                    .text_size(spx(11.))
                    .text_color(hex_rgba(theme.text_primary, if sel { 1.0 } else { 0.8 }))
                    .when(sel, |d| d.bg(pal.chip).font_weight(FontWeight::SEMIBOLD))
                    .hover(|s| s.bg(subtle_white(0.1)))
                    .child(name)
                    .tactile()
                    .on_click(on_ctrl(cx, move |c, cx| c.vpn_set_city(pick.clone(), cx)))
            }));
        card = card
            .child(arrive(list, "sb-vpn-list-in", arona_motion::Tween::Enter, 0.))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(if on {
                        btn("sb-vpn-toggle", "Disconnect")
                            .flex_1()
                            .on_click(on_ctrl(cx, |c, cx| c.vpn_disconnect(cx)))
                    } else {
                        btn("sb-vpn-toggle", "Connect")
                            .flex_1()
                            .on_click(on_ctrl(cx, |c, cx| c.vpn_connect(None, cx)))
                    })
                    .child(btn("sb-vpn-logout", "Log out").on_click(on_ctrl(cx, |c, cx| c.vpn_logout(cx)))),
            );
    }
    card.into_any_element()
}

fn mb_gb(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

/// One labelled meter: title + readout on top, progress bar below.
fn usage_row(s: &Sb, label: &str, readout: String, ratio: f32) -> Div {
    let (theme, pal) = (s.theme, s.pal);
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .px(px(4.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(spx(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex_rgba(theme.text_primary, 0.92))
                        .child(label.to_owned()),
                )
                .child(
                    div()
                        .text_size(spx(10.5))
                        .text_color(hex_rgba(theme.text_muted, 0.9))
                        .child(readout),
                ),
        )
        .child(progress_bar(
            SharedString::from(label.to_owned()),
            ratio.clamp(0.0, 1.0),
            pal.chip,
            pal.accent,
        ))
}

fn usage_card(u: &crate::system_usage::SystemUsage, s: &Sb) -> AnyElement {
    let theme = s.theme;
    let pct = |used: u64, total: u64| {
        if total == 0 { 0.0 } else { used as f32 / total as f32 }
    };
    let ram_ratio = pct(u.sys_ram_used, u.sys_ram_total);
    let gpu_ratio = pct(u.gpu_used, u.gpu_budget);
    let gpu_readout = if u.gpu_budget == 0 {
        "Unavailable".to_owned()
    } else {
        format!("{} / {}", mb_gb(u.gpu_used), mb_gb(u.gpu_budget))
    };
    orbit_glass(
        div()
            .w_full()
            .p_2()
            .rounded(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.)),
    )
    .bg(hex_rgba(theme.surface_bg, 0.94))
    .child(
        div()
            .px(px(4.))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hex_rgba(theme.text_primary, 0.96))
            .child("System Usage"),
    )
    .child(usage_row(
        s,
        "RAM",
        format!(
            "Arona {} · System {} / {} ({:.0}%)",
            mb_gb(u.app_ram),
            mb_gb(u.sys_ram_used),
            mb_gb(u.sys_ram_total),
            ram_ratio * 100.0
        ),
        ram_ratio,
    ))
    .child(usage_row(
        s,
        "CPU",
        format!("Arona {:.0}% · System {:.0}%", u.app_cpu, u.sys_cpu),
        u.sys_cpu / 100.0,
    ))
    .child(usage_row(
        s,
        &if u.gpu_name.is_empty() {
            "GPU memory (Arona)".to_owned()
        } else {
            format!("GPU · {}", u.gpu_name)
        },
        gpu_readout,
        gpu_ratio,
    ))
    .into_any_element()
}

fn render_rail_footer(s: &Sb, cx: &Context<BrowserWindow>) -> [AnyElement; 2] {
    let (pal, data, theme) = (s.pal, &s.ctrl.data, s.theme);
    let active_space_id = data.active_space_id;
    let can_delete_space = data.spaces.len() > 1;
    let space_name = s
        .space
        .map_or_else(|| "Space".to_owned(), |sp| sp.name.clone());
    let space_icon = s
        .space
        .map(|sp| sp.icon.clone())
        .unwrap_or_default();
    let profile = data.active_profile();

    let space_tip = if can_delete_space {
        format!("Space: {space_name} · Click to switch · Right-click for menu")
    } else {
        format!("Space: {space_name} · Click for menu")
    };
    let space_name_left = space_name.clone();
    let space_name_right = space_name;
    let mut space_btn = square_btn("sb-rail-space", 34.0, pal)
        .rounded(px(9.))
        .border_1()
        .border_color(if pal.zendia { pal.card_edge } else { hex_rgba(theme.accent, 0.45) })
        .bg(if pal.zendia { pal.card } else { hex_rgba(theme.accent, 0.14) })
        .text_size(spx(14.))
        .text_color(pal.text)
        .tooltip(pal.tip(space_tip))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                let items =
                    build_space_context_menu(active_space_id, &space_name_right, can_delete_space);
                this.controller
                    .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
            }),
        )
        .child(arrive(
            if space_icon.trim().is_empty() {
                div().child(icon(Icon::Globe, 16.0, pal.icon))
            } else {
                div().child(SharedString::from(space_icon))
            },
            ("sb-rail-space-in", active_space_id.0.as_u64_pair().0),
            arona_motion::Tween::Enter,
            0.,
        ));
    if can_delete_space {
        space_btn = space_btn
            .on_click(on_ctrl(cx, move |c, cx| c.cycle_space(1, cx)))
            .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, _, cx| {
                let dy = f32::from(ev.delta.pixel_delta(px(24.)).y);
                let dx = f32::from(ev.delta.pixel_delta(px(24.)).x);
                let delta = if dy.abs() >= dx.abs() { dy } else { dx };
                if delta.abs() < 0.5 {
                    return;
                }
                let now = Instant::now();
                if this
                    .last_space_scroll
                    .is_some_and(|t| now.duration_since(t) < Duration::from_millis(180))
                {
                    return;
                }
                this.last_space_scroll = Some(now);
                let step = if delta < 0.0 { 1 } else { -1 };
                this.controller.update(cx, |c, cx| c.cycle_space(step, cx));
            }));
    } else {
        space_btn = space_btn.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                let items = build_space_context_menu(active_space_id, &space_name_left, false);
                this.controller
                    .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
            }),
        );
    }

    let settings_btn = square_btn("sb-rail-settings", 34.0, pal)
        .rounded(px(9.))
        .when(s.ctrl.settings_page_open, |d| {
            d.bg(hex_rgba(theme.accent, 0.22))
        })
        .tooltip(pal.tip(format!("Settings · Profile: {} (Ctrl+,)", profile.name)))
        .child(icon(Icon::Settings, 16.0, pal.icon))
        .on_click(on_ctrl(cx, move |c, cx| c.toggle_settings_page(None, cx)));

    let footer = div()
        .flex()
        .flex_col()
        .items_center()
        .flex_none()
        .w_full()
        .gap(px(6.))
        .pt(px(6.))
        .child(space_btn)
        .child(settings_btn);

    [div().into_any_element(), footer.into_any_element()]
}

/// The downloads flyout (above the footer's downloads button; reveals on hover or click), then
/// the footer: Space switcher strip, profile button, tools and sidebar settings.
pub(super) fn render(s: &Sb, win: &BrowserWindow, cx: &Context<BrowserWindow>) -> [AnyElement; 2] {
    if s.rail_mode {
        return render_rail_footer(s, cx);
    }
    let (pal, data, theme) = (s.pal, &s.ctrl.data, s.theme);
    let mut downloads: Vec<&arona_core::DownloadEntry> = Vec::with_capacity(4);
    let mut recent: [Option<&arona_core::DownloadEntry>; 4] = [None; 4];
    let mut recent_len = 0usize;
    for d in data.downloads.iter().rev() {
        if d.status == DownloadStatus::InProgress {
            downloads.push(d);
            if downloads.len() == 4 {
                break;
            }
        } else if recent_len < 4 {
            recent[recent_len] = Some(d);
            recent_len += 1;
        }
    }
    for d in recent[..recent_len].iter().flatten() {
        if downloads.len() == 4 {
            break;
        }
        downloads.push(*d);
    }
    let (active_count, rx_sum, total_sum) = downloads
        .iter()
        .filter(|d| d.status == DownloadStatus::InProgress)
        .fold((0usize, 0u64, 0u64), |(cnt, rx, tot), d| {
            (
                cnt + 1,
                rx.saturating_add(d.received_bytes),
                tot.saturating_add(d.total_bytes),
            )
        });
    let mut active = downloads.iter().filter(|d| d.status == DownloadStatus::InProgress);
    // One download of unknown size makes the total unknown.
    let sizes_known = active.clone().all(|d| d.total_bytes > 0);
    let all_paused = active.all(|d| d.paused);
    let overall_progress = (active_count > 0 && sizes_known)
        .then(|| (rx_sum as f32 / total_sum as f32).clamp(0.0, 1.0));

    let downloads_card = orbit_glass(
        div()
            .w_full()
            .p_2()
            .rounded(px(10.))
            .flex()
            .flex_col()
            .gap(px(4.)),
    )
    .bg(hex_rgba(theme.surface_bg, 0.94))
    .child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(4.))
            .pb(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(active_count > 0, |d| {
                        d.child(arrive(
                            div().w(px(6.)).h(px(6.)).rounded_full().bg(pal.accent),
                            "sb-dl-active-dot",
                            arona_motion::Tween::Fade,
                            0.,
                        ))
                    })
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hex_rgba(theme.text_primary, 0.96))
                            .child(if active_count > 0 {
                                SharedString::from(format!("Downloading ({active_count})"))
                            } else {
                                SharedString::from("Downloads")
                            }),
                    ),
            )
            .child(
                div()
                    .id("sb-dl-view-all")
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(px(5.))
                    .text_size(spx(10.5))
                    .text_color(pal.accent)
                    .hover(|s| s.bg(subtle_white(0.08)))
                    .tactile()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.downloads_flyout_pinned = false;
                        this.downloads_trigger_hovered = false;
                        this.downloads_flyout_hovered = false;
                        this.controller
                            .update(cx, |c, cx| c.open_downloads_page(cx));
                    }))
                    .child("All"),
            ),
    )
    .when(downloads.is_empty(), |d| {
        d.child(arrive(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(4.))
                .py(px(6.))
                .child(
                    div()
                        .text_xs()
                        .text_color(hex_rgba(theme.text_muted, 0.78))
                        .child("No recent downloads"),
                )
                .child(
                    icon_btn(
                        "sb-dl-open-folder",
                        icon(Icon::Folder, 12., hex_rgba(theme.text_muted, 0.9)),
                        subtle_white(0.12),
                    )
                    .h(spx(22.))
                    .px_1p5()
                    .tooltip(pal.tip("Open Downloads Folder"))
                    .on_click(on_ctrl(cx, move |c, cx| c.open_downloads_folder(cx))),
                ),
            "sb-dl-empty-in",
            arona_motion::Tween::Enter,
            0.,
        ))
    })
    .when(!downloads.is_empty(), |d| {
        d.child(glide_scope(
            "sb-dl-rows",
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(downloads.iter().map(|entry| download_row(s, entry, cx))),
        ))
    })
    .into_any_element();
    let flyout_h = if downloads.is_empty() {
        76.0
    } else {
        36.0 + downloads.len() as f32 * 46.0 + 12.0
    };
    let downloads_flyout = reveal_host(
        div()
            .id("sb-downloads-flyout-host")
            .flex_none()
            .on_hover(hover_flag(cx, |w| &mut w.downloads_flyout_hovered)),
        "sb-downloads-flyout-wrap",
        arona_motion::SpringToken::Reveal,
        win.downloads_flyout_pinned
            || win.downloads_trigger_hovered
            || win.downloads_flyout_hovered,
        flyout_h * ts() + 2.0,
        Some(downloads_card),
        || {},
    );

    let usage_open =
        win.usage_flyout_pinned || win.usage_trigger_hovered || win.usage_flyout_hovered;
    if usage_open
        && !win
            .usage_sampling
            .swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        // Immediate sample, then every 1s; the loop ends (and clears the flag) once the flyout closes.
        let flag = win.usage_sampling.clone();
        cx.spawn(async move |this, cx| {
            let mut sampler = crate::system_usage::Sampler::default();
            loop {
                let (back, u) = cx
                    .background_executor()
                    .spawn(async move {
                        let u = sampler.sample();
                        (sampler, u)
                    })
                    .await;
                sampler = back;
                let open = this
                    .update(cx, |w, cx| {
                        let open = w.usage_flyout_pinned
                            || w.usage_trigger_hovered
                            || w.usage_flyout_hovered;
                        if open {
                            w.usage = u;
                            cx.notify();
                        }
                        open
                    })
                    .unwrap_or(false);
                if !open {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
            }
            flag.store(false, std::sync::atomic::Ordering::Relaxed);
        })
        .detach();
    }
    let usage_flyout = reveal_host(
        div()
            .id("sb-usage-flyout-host")
            .flex_none()
            .on_hover(hover_flag(cx, |w| &mut w.usage_flyout_hovered)),
        "sb-usage-flyout-wrap",
        arona_motion::SpringToken::Reveal,
        usage_open,
        USAGE_FLYOUT_H * ts() + 2.0,
        Some(usage_card(&win.usage, s)),
        || {},
    );

    let vpn_open = win.vpn_flyout_pinned || win.vpn_trigger_hovered || win.vpn_flyout_hovered;
    let vpn_flyout = reveal_host(
        div()
            .id("sb-vpn-flyout-host")
            .flex_none()
            .on_hover(hover_flag(cx, |w| &mut w.vpn_flyout_hovered)),
        "sb-vpn-flyout-wrap",
        arona_motion::SpringToken::Reveal,
        vpn_open,
        (if s.ctrl.vpn_has_login { VPN_FLYOUT_LIST_H } else { VPN_FLYOUT_H }) * ts() + 2.0,
        Some(vpn_card(s, win, cx)),
        || {},
    );

    // Space switcher strip.
    let active_space_id = data.active_space_id;
    let can_delete_space = data.spaces.len() > 1;
    let space_buttons = data.spaces.iter().map(|sp| {
        let (sid, is_cur) = (sp.id, sp.id == active_space_id);
        let sp_name = sp.name.clone();
        let (accent, text_primary, text_muted) =
            (theme.accent, theme.text_primary, theme.text_muted);
        let dot = div()
            .id(SharedString::from(format!("space-dot-{}", sid.0)))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(spx(28.))
            .rounded(px(8.))
            .border_1()
            .border_color(transparent_black())
            .cursor_pointer()
            .tooltip(pal.tip(format!("Space: {sp_name}")))
            .when(!is_cur, |d| d.hover(move |s| s.bg(pal.row_hover)))
            .text_size(spx(13.))
            .child(SharedString::from(sp.icon.clone()))
            .drag_over::<DraggedTab>(move |style, _, _, _| {
                style
                    .bg(hex_rgba(accent, 0.34))
                    .border_color(hex_rgba(accent, 0.95))
            })
            .on_drop(on_tab_drop(cx, move |c, id, cx| {
                c.move_tab_to_space(id, sid, cx)
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let pos = ev.position;
                    let items = build_space_context_menu(sid, &sp_name, can_delete_space);
                    this.controller
                        .update(cx, |c, cx| c.open_context_menu(pos, items, cx));
                }),
            )
            .on_click(on_ctrl(cx, move |c, cx| c.switch_space(sid, cx)))
            .with_spring(
                SharedString::from(format!("space-dot-spring-{}", sid.0)),
                crate::theme_util::spring_to(arona_motion::SpringToken::Dot, is_cur),
                move |el, phase| {
                    let t = phase.0.clamp(0.0, 1.0);
                    let text_col = phase.interpolate_clamped(
                        hex_rgba(text_muted, 1.0),
                        hex_rgba(text_primary, 1.0),
                    );
                    let (bg, edge) = if pal.zendia {
                        (pal.surface, gpui::hsla_to_rgba(transparent_black()))
                    } else {
                        (hex_rgba(accent, 0.22), hex_rgba(accent, 1.0))
                    };
                    let faded = |c: Rgba| Rgba { alpha: c.alpha * t, ..c };
                    el.when(t > 0.005, |d| d.bg(faded(bg)))
                        .border_color(faded(edge))
                        .text_color(text_col)
                },
            );
        glide(("space-dot-glide", sid.0.as_u64_pair().0), div().flex_none().child(dot))
    });
    let spaces_row = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(spx(28.))
        .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, _, cx| {
            let dy = f32::from(ev.delta.pixel_delta(px(24.)).y);
            let dx = f32::from(ev.delta.pixel_delta(px(24.)).x);
            let delta = if dy.abs() >= dx.abs() { dy } else { dx };
            if delta.abs() < 0.5 {
                return;
            }
            let now = Instant::now();
            if this
                .last_space_scroll
                .is_some_and(|t| now.duration_since(t) < Duration::from_millis(180))
            {
                return;
            }
            this.last_space_scroll = Some(now);
            let step = if delta < 0.0 { 1 } else { -1 };
            this.controller.update(cx, |c, cx| c.cycle_space(step, cx));
        }))
        .child(glide_scope(
            "dock-spaces",
            div()
                .id("dock-spaces-scroll")
                .flex()
                .items_center()
                .gap(px(4.))
                .flex_1()
                .min_w_0()
                .overflow_x_scroll()
                .children(space_buttons),
        ))
        .child(
            square_btn("dock-add-space", 28.0, pal)
                .tooltip(pal.tip("Create New Space"))
                .child(icon(Icon::Plus, 14.0, pal.icon))
                .on_click(on_ctrl(cx, move |c, cx| {
                    c.execute_action(BrowserAction::NewSpace, cx)
                })),
        );

    // Profile button (only with a second profile) and the tool buttons.
    let profile = data.active_profile();
    let tool_size = if s.compact { 28.0 } else { 32.0 };
    let selected_bg = hex_rgba(theme.accent, 0.22);
    let profile_initial = profile
        .name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "•".to_owned(), |c| c.to_uppercase().to_string());
    let profile_btn = div()
        .id("sb-profile-btn")
        .flex()
        .items_center()
        .gap(px(8.))
        .h(spx(32.))
        .px(px(if s.compact { 6. } else { 8. }))
        .min_w_0()
        .rounded(px(8.))
        .hover(move |s| s.bg(pal.row_hover))
        .tooltip(pal.tip(format!("Profile: {} · Manage Profiles", profile.name)))
        .tactile()
        .on_click(on_ctrl(cx, move |c, cx| {
            c.toggle_settings_page(Some(SettingsSection::Profiles), cx)
        }))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(spx(20.))
                .rounded(px(6.))
                .bg(pal.accent)
                .text_size(spx(11.))
                .font_weight(FontWeight::BOLD)
                .text_color(pal.on_accent)
                .child(SharedString::from(profile_initial)),
        )
        .when(!s.compact, |d| {
            d.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(pal.text)
                    .child(SharedString::from(profile.name.clone())),
            )
            .child(icon(Icon::ChevronDown, 14.0, pal.icon))
        });

    let downloads_tip = match (active_count, overall_progress) {
        (0, _) => "Downloads (Ctrl+J) — Hover for flyout".to_owned(),
        (n, Some(p)) => format!(
            "Downloading ({n}) · {}% — Click to pin",
            (p * 100.0).round() as u32
        ),
        (n, None) => format!("Downloading ({n}) — Click to pin"),
    };
    let downloads_btn = div()
        .id("dock-downloads-wrap")
        .flex()
        .flex_none()
        .items_center()
        .on_hover(hover_flag(cx, |w| &mut w.downloads_trigger_hovered))
        .child(
            square_btn("dock-downloads-btn", tool_size, pal)
                .relative()
                .when(
                    active_count == 0
                        && (s.ctrl.downloads_page_open || win.downloads_flyout_pinned),
                    |d| d.bg(selected_bg),
                )
                .tooltip(pal.tip(downloads_tip))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.downloads_flyout_pinned = !this.downloads_flyout_pinned;
                    this.usage_flyout_pinned = false;
                    cx.notify();
                }))
                .map(|d| {
                    if active_count > 0 {
                        // Nothing moves while everything is paused, so nothing spins.
                        let ratio = overall_progress.or(all_paused.then_some(0.0));
                        let ring = tool_size - 4.0;
                        d.child(arrive(
                            icon(Icon::Download, 13.0, pal.accent),
                            "dock-dl-busy",
                            arona_motion::Tween::Fade,
                            0.,
                        ))
                        .child(arrive(
                            div().absolute().top(px(2.)).left(px(2.)).size(px(ring)).child(
                                crate::theme_util::progress_ring("dock-dl-ring", ratio, ring, pal.chip, pal.accent),
                            ),
                            "dock-dl-ring-in",
                            arona_motion::Tween::Fade,
                            0.,
                        ))
                    } else if s.ctrl.download_done.is_some() {
                        d.child(crate::theme_util::check_pop("dock-dl-done", 16.0, pal.accent))
                    } else {
                        d.child(arrive(
                            icon(Icon::Download, 16.0, pal.icon),
                            "dock-dl-idle",
                            arona_motion::Tween::Fade,
                            0.,
                        ))
                    }
                }),
        );

    let tool = |id: &'static str, glyph: Icon, selected: bool| {
        square_btn(id, tool_size, pal)
            .when(selected, |d| d.bg(selected_bg))
            .child(icon(glyph, 16.0, pal.icon))
    };
    let has_profile_btn = data.profiles.len() > 1;
    let footer_row = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        // Without the profile switcher the icons spread over the full width instead of hugging the right.
        .when(!has_profile_btn, |d| d.justify_between())
        .when(has_profile_btn, |d| {
            d.child(arrive(
                div().min_w_0().child(profile_btn),
                "sb-profile-in",
                arona_motion::Tween::Enter,
                0.,
            ))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
        })
        .child(downloads_btn)
        .when(data.vpn_enabled, |d| d.child(arrive(
            div().flex_none().child(tool("dock-vpn", Icon::Shield, win.vpn_flyout_pinned || s.ctrl.vpn_status == arona_state::VpnStatus::Connected)
                .on_hover(hover_flag(cx, |w| &mut w.vpn_trigger_hovered))
                .tooltip(pal.tip("Mullvad VPN"))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.vpn_flyout_pinned = !this.vpn_flyout_pinned;
                    this.controller.update(cx, |c, cx| c.vpn_load_relays(cx));
                    this.downloads_flyout_pinned = false;
                    this.usage_flyout_pinned = false;
                    cx.notify();
                }))),
            "dock-vpn-in",
            arona_motion::Tween::Enter,
            0.,
        )))
        .child(
            tool("dock-usage", Icon::Activity, win.usage_flyout_pinned)
                .on_hover(hover_flag(cx, |w| &mut w.usage_trigger_hovered))
                .tooltip(pal.tip("System Usage"))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.usage_flyout_pinned = !this.usage_flyout_pinned;
                    this.downloads_flyout_pinned = false;
                    this.vpn_flyout_pinned = false;
                    cx.notify();
                })),
        )
        .child(
            tool(
                "dock-lib",
                Icon::Library,
                s.ctrl.active_drawer == Some(DrawerTab::Library),
            )
            .tooltip(pal.tip("History & Downloads"))
            .on_click(on_ctrl(cx, move |c, cx| {
                c.toggle_drawer(DrawerTab::Library, cx)
            })),
        )
        .child(
            tool("dock-settings", Icon::Settings, s.ctrl.settings_page_open)
                .tooltip(pal.tip(format!("Settings · Profile: {} (Ctrl+,)", profile.name)))
                .on_click(on_ctrl(cx, move |c, cx| c.toggle_settings_page(None, cx))),
        );

    let footer = div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(8.))
        .pt(px(BLOCK_GAP))
        // The space switcher is only useful with a second space (Settings can add one).
        .when(can_delete_space, |d| {
            d.child(arrive(spaces_row, "sb-spaces-in", arona_motion::Tween::Enter, 0.))
        })
        .child(footer_row);
    [
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(downloads_flyout)
            .child(usage_flyout)
            .child(vpn_flyout)
            .into_any_element(),
        footer.into_any_element(),
    ]
}
