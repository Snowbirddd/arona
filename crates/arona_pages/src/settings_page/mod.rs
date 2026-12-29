//! Full-viewport Settings Page (`Ctrl+,` or Settings buttons). Left rail groups the
//! `SettingsSection`s into Browser, Privacy & Security, Account & Data, Add-ons and Advanced.

use arona_motion::Tween;
use arona_ui_kit::motion::{Tactile as _, arrive, glide, glide_scope};
use crate::theme_util::spx;
use crate::theme_util::ink;
use crate::theme_util::tok;
use arona_core::appearance::UiStyle;
use std::path::PathBuf;
use std::sync::Arc;

use arona_core::extensions::{ExtensionSource, InstalledExtension};
use arona_core::sync::{SyncCollection, SyncServerPairing, build_sync_pairing_uri};
use arona_core::url_util::display_host;
use arona_core::{FolderId, SearchEngine, SidebarNode, Space, SpaceId, SpaceTheme, TopBarItem};
use chrono::{DateTime, Local, Utc};
use gpui::{
    AnimationExt,
    AnyElement, App, ClickEvent, Context, Div, ElementId, Entity, FontWeight, Image, InteractiveElement,
    ObjectFit, ParentElement, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    div, img, prelude::*, px,
};

use crate::PagesView;
use crate::color_picker::{format_hex_color, render_color_picker, rgb_to_hsv};
use crate::state::{BrowserController, SettingsSection};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme_util::{
    Icon, SPACE_ICON_CHOICES, ctrl_svg, hairline, hex_rgba, icon_btn, subtle_white,
    theme_color_for_target,
};
use arona_core::password_vault::{
    AddressEntry, CardEntry, PasswordGenOptions, generate_password,
};
use uuid::Uuid;

mod adblock;
mod appearance_ui;
mod control_panels;
mod extensions;
mod favorites_grid;
mod general;
mod passwords;
mod privacy;

/// Persistent GPUI inputs rendered inside the full-page Settings view.
pub struct SettingsInputs {
    pub space_name: Entity<TextField>,
    pub new_profile_name: Entity<TextField>,
    pub password_search: Entity<TextField>,
    pub settings_search: Entity<TextField>,
    pub new_pw_url: Entity<TextField>,
    pub new_pw_user: Entity<TextField>,
    pub new_pw_pass: Entity<TextField>,
    pub history_search: Entity<TextField>,
    pub adblock_rule: Entity<TextField>,
    pub adblock_test_url: Entity<TextField>,
    pub adblock_test_host: Entity<TextField>,
    pub filter_list_url: Entity<TextField>,
    pub import_csv_path: Entity<TextField>,
    pub import_folder_path: Entity<TextField>,
    pub gecko_primary_pw: Entity<TextField>,
    pub theme_name: Entity<TextField>,
    pub pin_hex: Entity<TextField>,
    pub cmdbar_placeholder: Entity<TextField>,
    pub pin_global_scope: bool,
    pub pin_token_idx: usize,
    pub extension_store_input: Entity<TextField>,
    pub air_traffic_pattern: Entity<TextField>,
    pub live_folder_url: Entity<TextField>,
    pub media_exclude_host: Entity<TextField>,
    pub sync_server_url: Entity<TextField>,
    pub sync_auth_token: Entity<TextField>,
    pub sync_passphrase: Entity<TextField>,
    pub selected_air_traffic_space: Option<SpaceId>,
    pub selected_live_folder: Option<FolderId>,
    /// Name, organization, street, city, postal code, region, country, email, phone.
    pub address_fields: [Entity<TextField>; 9],
    /// Cardholder name, number (masked input), expiry month, expiry year. No CVV field by design.
    pub card_fields: [Entity<TextField>; 4],
    pub editing_address: Option<Uuid>,
    pub editing_card: Option<Uuid>,
    last_space: Option<SpaceId>,
    last_sync_snapshot: Option<(String, String, String)>,
    last_colors: Option<(u32, u32, u32, u32, u32)>,
    cached_default_browser: Option<(bool, std::time::Instant)>,
}

impl SettingsInputs {
    pub fn new(window: &mut Window, cx: &mut Context<PagesView>) -> (Self, Vec<Subscription>) {
        let password_search =
            cx.new(|cx| TextField::new("Filter logins by site or username...", false, window, cx));
        let history_search =
            cx.new(|cx| TextField::new("Search browsing history...", false, window, cx));

        let settings_search =
            cx.new(|cx| TextField::new("Search settings", false, window, cx));
        // Typing filters the left rail; Enter opens the first matching page.
        let sub_settings_search = cx.subscribe_in(&settings_search, window, |this: &mut PagesView, tf, ev, window, cx| {
            match ev {
                TextFieldEvent::Changed(_) => cx.notify(),
                TextFieldEvent::Submit(q) => {
                    if let Some(&(sec, label, _)) = setting_hits(q.trim()).first() {
                        request_setting_focus(label);
                        tf.update(cx, |input, cx| input.set_text("", window, cx));
                        this.controller.update(cx, |c, cx| c.open_settings_page(Some(sec), cx));
                    }
                }
                _ => {}
            }
        });
        let sub_pw = cx.subscribe_in(&password_search, window, |_, _, ev, _, cx| {
            if matches!(ev, TextFieldEvent::Changed(_)) {
                cx.notify();
            }
        });
        let sub_hist = cx.subscribe_in(&history_search, window, |_, _, ev, _, cx| {
            if matches!(ev, TextFieldEvent::Changed(_)) {
                cx.notify();
            }
        });

        let extension_store_input = cx.new(|cx| {
            TextField::new(
                "Paste Chrome Web Store / Edge Add-ons URL or 32-char ID...",
                false,
                window,
                cx,
            )
        });
        let sub_ext_store = cx.subscribe_in(&extension_store_input, window, |this, tf, ev, window, cx| {
            if let TextFieldEvent::Submit(raw) = ev {
                let trimmed = raw.trim().to_owned();
                if !trimmed.is_empty() {
                    tf.update(cx, |input, cx| input.set_text("", window, cx));
                    this.controller.update(cx, |c, cx| {
                        c.install_extension_from_store_input(trimmed, cx);
                    });
                }
            }
        });

        let air_traffic_pattern = cx.new(|cx| {
            TextField::new(
                "Host or pattern (e.g. github.com, *.linear.app, docs.rs/rust)...",
                false,
                window,
                cx,
            )
        });
        let sub_atc = cx.subscribe_in(&air_traffic_pattern, window, |this, tf, ev, window, cx| {
            if let TextFieldEvent::Submit(raw) = ev {
                let pattern = raw.trim().to_owned();
                if !pattern.is_empty() {
                    let target_space = this
                        .settings_inputs
                        .as_ref()
                        .and_then(|s| s.selected_air_traffic_space)
                        .unwrap_or_else(|| this.controller.read(cx).data.active_space_id);
                    tf.update(cx, |input, cx| input.set_text("", window, cx));
                    this.controller.update(cx, |c, cx| {
                        c.add_air_traffic_rule(pattern, target_space, cx);
                    });
                }
            }
        });

        let live_folder_url = cx.new(|cx| {
            TextField::new(
                "RSS, Atom, or GitHub JSON feed URL (https://...)...",
                false,
                window,
                cx,
            )
        });
        let sub_live_folder = cx.subscribe_in(&live_folder_url, window, |this, tf, ev, window, cx| {
            if let TextFieldEvent::Submit(raw) = ev {
                let url = raw.trim().to_owned();
                if !url.is_empty()
                    && let Some(fid) = this
                        .settings_inputs
                        .as_ref()
                        .and_then(|s| s.selected_live_folder)
                {
                    tf.update(cx, |input, cx| input.set_text("", window, cx));
                    this.controller.update(cx, |c, cx| {
                        c.set_live_folder_feed(fid, url, 30, cx);
                    });
                }
            }
        });

        let adblock_test_url = cx.new(|cx| {
            TextField::new("https://doubleclick.net/ad.js", false, window, cx)
        });
        let adblock_test_host = cx.new(|cx| {
            TextField::new("Optional page host (e.g. example.com)", false, window, cx)
        });
        let sub_ab_test_url = cx.subscribe_in(&adblock_test_url, window, |_, _, ev, _, cx| {
            if matches!(ev, TextFieldEvent::Changed(_) | TextFieldEvent::Submit(_)) {
                cx.notify();
            }
        });
        let sub_ab_test_host = cx.subscribe_in(&adblock_test_host, window, |_, _, ev, _, cx| {
            if matches!(ev, TextFieldEvent::Changed(_) | TextFieldEvent::Submit(_)) {
                cx.notify();
            }
        });

        let media_exclude_host = cx.new(|cx| {
            TextField::new("e.g. twitch.tv or discord.com", false, window, cx)
        });
        let sub_media_exclude =
            cx.subscribe_in(&media_exclude_host, window, |this, tf, ev, window, cx| {
                if let TextFieldEvent::Submit(raw) = ev {
                    let trimmed = raw.trim().to_owned();
                    if !trimmed.is_empty() {
                        tf.update(cx, |input, cx| input.set_text("", window, cx));
                        this.controller.update(cx, |c, cx| {
                            if c.data.add_media_controls_excluded_host(&trimmed).is_some() {
                                c.save_now();
                                cx.notify();
                            }
                        });
                    }
                }
            });

        let inputs = Self {
            space_name: cx.new(|cx| TextField::new("Space name", false, window, cx)),
            new_profile_name: cx.new(|cx| TextField::new("New profile name", false, window, cx)),
            password_search,
            settings_search,
            new_pw_url: cx.new(|cx| TextField::new("https://example.com", false, window, cx)),
            new_pw_user: cx.new(|cx| TextField::new("Username or email", false, window, cx)),
            new_pw_pass: cx.new(|cx| TextField::new("Password", false, window, cx)),
            history_search,
            adblock_rule: cx.new(|cx| {
                TextField::new("||ads.example.com^ or ##.banner", false, window, cx)
            }),
            adblock_test_url,
            adblock_test_host,
            filter_list_url: cx.new(|cx| {
                TextField::new("https://example.com/list.txt or C:\\path\\list.txt", false, window, cx)
            }),
            import_csv_path: cx.new(|cx| {
                TextField::new("Select or paste a CSV / JSON password file path...", false, window, cx)
            }),
            import_folder_path: cx.new(|cx| {
                TextField::new("Custom browser profile folder (or History / places.sqlite)...", false, window, cx)
            }),
            gecko_primary_pw: cx.new(|cx| {
                TextField::new("Optional Firefox/Zen Primary Password (leave empty if none)", false, window, cx)
            }),
            extension_store_input,
            air_traffic_pattern,
            live_folder_url,
            media_exclude_host,
            theme_name: cx.new(|cx| {
                TextField::new("New name for the selected theme", false, window, cx)
            }),
            pin_hex: cx.new(|cx| TextField::new("#RRGGBB", false, window, cx)),
            cmdbar_placeholder: cx.new(|cx| {
                TextField::new("Search tabs, URL, or > commands...", false, window, cx)
            }),
            pin_global_scope: false,
            pin_token_idx: 5,
            sync_server_url: cx.new(|cx| {
                TextField::new("https://sync.example.com or http://192.168.1.50:8787", false, window, cx)
            }),
            sync_auth_token: cx.new(|cx| {
                TextField::new("Optional Bearer token (ARONA_SYNC_TOKEN)", false, window, cx)
            }),
            sync_passphrase: cx.new(|cx| {
                TextField::new("E2EE recovery passphrase (never leaves your devices)", true, window, cx)
            }),
            selected_air_traffic_space: None,
            selected_live_folder: None,
            address_fields: [
                "Full name",
                "Organization",
                "Street address",
                "City",
                "Postal code",
                "State / region",
                "Country",
                "Email",
                "Phone",
            ]
            .map(|ph| cx.new(|cx| TextField::new(ph, false, window, cx))),
            card_fields: [
                ("Name on card", false),
                ("Card number", true),
                ("MM", false),
                ("YYYY", false),
            ]
            .map(|(ph, secure)| cx.new(|cx| TextField::new(ph, secure, window, cx))),
            editing_address: None,
            editing_card: None,
            last_space: None,
            last_sync_snapshot: None,
            last_colors: None,
            cached_default_browser: None,
        };

        (
            inputs,
            vec![
                sub_settings_search,
                sub_pw,
                sub_hist,
                sub_ext_store,
                sub_atc,
                sub_live_folder,
                sub_ab_test_url,
                sub_ab_test_host,
                sub_media_exclude,
            ],
        )
    }

    pub(super) fn is_default_browser_cached(&mut self) -> bool {
        const TTL: std::time::Duration = std::time::Duration::from_secs(5);
        if let Some((cached, at)) = self.cached_default_browser
            && at.elapsed() < TTL
        {
            return cached;
        }
        let val = arona_core::default_browser::is_default_browser();
        self.cached_default_browser = Some((val, std::time::Instant::now()));
        val
    }

    pub fn sync_from_state(
        &mut self,
        controller: &Entity<BrowserController>,
        window: &mut Window,
        cx: &mut Context<PagesView>,
    ) {
        let (cur_space_id, space_name, theme, valid_space_ids, active_folder_ids) = {
            let ctrl = controller.read(cx);
            let active_space = ctrl.data.active_space();
            let space_name = active_space.map(|s| s.name.clone()).unwrap_or_default();
            let theme = active_space
                .map(|s| s.theme.clone())
                .unwrap_or_else(|| SpaceTheme::presets()[0].clone());
            let valid_space_ids: Vec<SpaceId> = ctrl.data.spaces.iter().map(|s| s.id).collect();
            let mut active_folders = Vec::new();
            if let Some(sp) = active_space {
                collect_folders_in_nodes(&sp.pinned, &mut active_folders);
            }
            let active_folder_ids: Vec<FolderId> =
                active_folders.into_iter().map(|(id, _)| id).collect();
            (
                ctrl.data.active_space_id,
                space_name,
                theme,
                valid_space_ids,
                active_folder_ids,
            )
        };

        let colors = (
            theme.frame_bg,
            theme.border,
            theme.accent,
            theme.text_primary,
            theme.text_muted,
        );
        if self.last_colors != Some(colors) {
            self.last_colors = Some(colors);
            for tf in [
                &self.space_name,
                &self.new_profile_name,
                &self.password_search,
                &self.settings_search,
                &self.new_pw_url,
                &self.new_pw_user,
                &self.new_pw_pass,
                &self.history_search,
                &self.adblock_rule,
                &self.adblock_test_url,
                &self.adblock_test_host,
                &self.filter_list_url,
                &self.import_csv_path,
                &self.import_folder_path,
                &self.gecko_primary_pw,
                &self.theme_name,
                &self.pin_hex,
                &self.cmdbar_placeholder,
                &self.extension_store_input,
                &self.air_traffic_pattern,
                &self.live_folder_url,
                &self.media_exclude_host,
                &self.sync_server_url,
                &self.sync_auth_token,
                &self.sync_passphrase,
            ]
            .into_iter()
            .chain(&self.address_fields)
            .chain(&self.card_fields)
            {
                tf.update(cx, |input, cx| {
                    input.set_colors(colors.0, colors.1, colors.2, colors.3, colors.4, cx);
                });
            }
        }

        if self
            .selected_air_traffic_space
            .is_none_or(|id| !valid_space_ids.contains(&id))
        {
            self.selected_air_traffic_space = Some(cur_space_id);
        }
        if self
            .selected_live_folder
            .is_none_or(|fid| !active_folder_ids.contains(&fid))
        {
            self.selected_live_folder = active_folder_ids.first().copied();
        }

        if self.last_space != Some(cur_space_id) {
            self.last_space = Some(cur_space_id);
            self.space_name
                .update(cx, |tf, cx| tf.set_text(space_name, window, cx));
        }

        let sync_snap = {
            let s = &controller.read(cx).sync_config;
            (
                s.server_url.clone(),
                s.auth_token.clone(),
                s.passphrase.clone(),
            )
        };
        if self.last_sync_snapshot.as_ref() != Some(&sync_snap) {
            let (u, t, p) = sync_snap.clone();
            self.last_sync_snapshot = Some(sync_snap);
            self.sync_server_url
                .update(cx, |tf, cx| tf.set_text(u, window, cx));
            self.sync_auth_token
                .update(cx, |tf, cx| tf.set_text(t, window, cx));
            self.sync_passphrase
                .update(cx, |tf, cx| tf.set_text(p, window, cx));
        }
    }
}

pub(super) fn collect_folders_in_nodes(nodes: &[SidebarNode], out: &mut Vec<(FolderId, String)>) {
    for node in nodes {
        if let SidebarNode::Folder {
            id, name, children, ..
        } = node
        {
            out.push((*id, name.clone()));
            collect_folders_in_nodes(children, out);
        }
    }
}

pub(super) fn folder_name_across_spaces(spaces: &[Space], folder_id: FolderId) -> String {
    fn find_in_nodes(nodes: &[SidebarNode], target: FolderId) -> Option<String> {
        for node in nodes {
            if let SidebarNode::Folder {
                id, name, children, ..
            } = node
            {
                if *id == target {
                    return Some(name.clone());
                }
                if let Some(found) = find_in_nodes(children, target) {
                    return Some(found);
                }
            }
        }
        None
    }
    for sp in spaces {
        if let Some(name) = find_in_nodes(&sp.pinned, folder_id) {
            return format!("{} · {}", sp.name, name);
        }
    }
    format!("Folder {}", &folder_id.0.to_string()[..8])
}

pub(super) fn format_sync_timestamp(dt: DateTime<Utc>) -> String {
    crate::theme_util::format_relative_timestamp(dt)
}

pub(super) use crate::theme_util::{linear_canvas, linear_card, linear_ctrl, linear_rail};

/// Pick one file without blocking the UI. Android: SAF picker through gpui; desktop: `rfd` on a
/// worker thread. The receiver yields `None` on cancel.
pub(super) fn pick_file(
    cx: &mut gpui::App,
    label: &'static str,
    exts: &'static [&'static str],
) -> flume::Receiver<Option<PathBuf>> {
    let (tx, rx) = flume::bounded(1);
    #[cfg(target_os = "android")]
    {
        let _ = (label, exts);
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |_| {
            let path = picked.await.ok().and_then(Result::ok).flatten();
            let _ = tx.send(path.and_then(|v| v.into_iter().next()));
        })
        .detach();
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = &cx;
        std::thread::spawn(move || {
            let _ = tx.send(
                crate::file_dialog::FileDialog::new()
                    .add_filter(label, exts)
                    .pick_file(),
            );
        });
    }
    rx
}

/// Choose where to save `name`. Same threading/Android notes as [`pick_file`].
pub(super) fn pick_save_path(
    cx: &mut gpui::App,
    label: &'static str,
    exts: &'static [&'static str],
    name: &'static str,
) -> flume::Receiver<Option<PathBuf>> {
    let (tx, rx) = flume::bounded(1);
    #[cfg(target_os = "android")]
    {
        let _ = (label, exts);
        let picked = cx.prompt_for_new_path(&std::env::temp_dir(), Some(name));
        cx.spawn(async move |_| {
            let _ = tx.send(picked.await.ok().and_then(Result::ok).flatten());
        })
        .detach();
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = &cx;
        std::thread::spawn(move || {
            let _ = tx.send(
                crate::file_dialog::FileDialog::new()
                    .add_filter(label, exts)
                    .set_file_name(name)
                    .save_file(),
            );
        });
    }
    rx
}

/// Settings chrome metrics for the browser style: Arc is rounder, roomier, borderless and calmer.
#[derive(Clone, Copy)]
pub(super) struct Chrome {
    arc: bool,
    card_r: f32,
    card_pad: f32,
    card_gap: f32,
    nav_r: f32,
    nav_h: f32,
    pub pill_h: f32,
    pub pill_r: f32,
}

pub(super) fn chrome() -> Chrome {
    if tok(|t| t.ui_style) == UiStyle::Arc {
        Chrome { arc: true, card_r: 14., card_pad: 22., card_gap: 16., nav_r: 10., nav_h: 34., pill_h: 26., pill_r: 13. }
    } else {
        Chrome { arc: false, card_r: 8., card_pad: 20., card_gap: 14., nav_r: 6., nav_h: 32., pill_h: 28., pill_r: 6. }
    }
}

impl Chrome {
    /// Hairline divider/border colour; Arc drops hard lines (transparent keeps layout identical).
    pub fn line(self, alpha: f32) -> gpui::Rgba {
        subtle_white(if self.arc { 0.0 } else { alpha })
    }
}

pub(super) fn section_card(_theme: &SpaceTheme) -> Div {
    let c = chrome();
    div()
        .flex()
        .flex_col()
        .gap(px(c.card_gap))
        .p(px(c.card_pad))
        .rounded(px(c.card_r))
        .bg(hex_rgba(
            linear_card(),
            ((if c.arc { 0.8 } else { 1.0 }) * crate::theme_util::surface_alphas().3).max(0.14),
        ))
        .border_1()
        .border_color(c.line(0.08))
}

fn row_text(label: SharedString, desc: SharedString) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_sm()
                .text_color(hex_rgba(ink(0xF5F6FA, false), 0.96))
                .child(label),
        )
        .when(!desc.is_empty(), |d| {
            d.child(
                div()
                    .text_xs()
                    .line_height(spx(17.))
                    .text_color(hex_rgba(ink(0xA4A9B6, true), 0.95))
                    .child(desc),
            )
        })
}

pub(super) fn pill_btn(
    id: impl Into<ElementId>,
    label: &str,
    selected: bool,
    theme: &SpaceTheme,
) -> gpui::Stateful<Div> {
    // ponytail: Android-only touch sizing (no Window here); desktop touch screens keep 28px.
    let c = chrome();
    crate::theme_util::pill_btn(id, label, selected, c.pill_h, 12., theme)
        .rounded(px(c.pill_r))
        .when(c.arc && selected, |d| d.border_color(gpui::transparent_black()))
        .when(cfg!(target_os = "android"), |d| d.min_h(px(36.)))
}

pub(super) fn section_heading(title: &str, subtitle: &str, _theme: &SpaceTheme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .pb(px(14.))
        .border_b_1()
        .border_color(chrome().line(0.08))
        .child(
            div()
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hex_rgba(ink(0xF5F6FA, false), 1.0))
                .child(title.to_owned()),
        )
        .when(!subtitle.is_empty(), |d| {
            d.child(
                div()
                    .text_sm()
                    .text_color(hex_rgba(ink(0xA4A9B6, true), 0.95))
                    .child(subtitle.to_owned()),
            )
        })
}

/// Minimum Settings pane width (logical px) that still fits the left rail layout.
const SETTINGS_RAIL_MIN_PANE_W: f32 = 720.0;

/// Settings uses its compact top-pill layout on phones, and also whenever the pane left of the
/// sidebar is narrower than `SETTINGS_RAIL_MIN_PANE_W` (e.g. ~900px window + 220px sidebar).
fn settings_compact(window: &Window, controller: &Entity<BrowserController>, cx: &App) -> bool {
    if crate::is_compact(window) {
        return true;
    }
    let data = &controller.read(cx).data;
    let sidebar_w = if data.sidebar_collapsed {
        0.0
    } else if data.effective_toolbar_layout() == arona_core::ToolbarLayout::CollapsedSidebar {
        arona_core::COLLAPSED_SIDEBAR_WIDTH
    } else if data.sidebar_width.is_nan() {
        0.0
    } else {
        data.sidebar_width.max(160.0)
    };
    f32::from(window.viewport_size().width) - sidebar_w < SETTINGS_RAIL_MIN_PANE_W
}

/// Renders the Linear-styled Settings tab (`arona://settings`) inside the content viewport.
pub fn render_settings_page(
    win: &mut PagesView,
    window: &mut Window,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    win.ensure_settings_inputs(window, cx);
    if let Some(inputs) = &mut win.settings_inputs {
        inputs.sync_from_state(&win.controller, window, cx);
    }

    let (section, theme) = {
        let ctrl = win.controller.read(cx);
        let theme = ctrl
            .data
            .active_space()
            .map(|s| s.theme.clone())
            .unwrap_or_else(|| SpaceTheme::presets()[0].clone());
        (ctrl.settings_section, theme)
    };

    let search_tf = win
        .settings_inputs
        .as_ref()
        .map(|i| i.settings_search.clone())
        .expect("settings_inputs initialized");
    let search_query = search_tf.read(cx).text().trim().to_owned();
    let hits = setting_hits(&search_query);
    let any_match = search_query.is_empty() || !hits.is_empty();
    let shows = |s: &SettingsSection| search_query.is_empty() || hits.iter().any(|h| h.0 == *s);
    let c = chrome();
    if let Some(i) = &win.settings_inputs {
        i.settings_search.update(cx, |tf, _| tf.set_borderless(c.arc));
    }

    let hover_bg = subtle_white(0.055);
    let make_nav_group = |group_label: &'static str,
                          items: &[SettingsSection],
                          cx: &mut Context<PagesView>| {
        let rows: Vec<_> = items
            .iter()
            .filter(|s| shows(s))
            .map(|&sec| {
                let active = sec == section;
                let row = div()
                    .id(SharedString::from(format!("settings-nav-{sec:?}")))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(spx(c.nav_h))
                    .px(px(10.))
                    .rounded(px(c.nav_r))
                    .text_size(spx(13.))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .when(active, |d| d.text_color(hex_rgba(ink(0xF5F6FA, false), 1.0)))
                    .when(!active, |d| {
                        d.text_color(hex_rgba(ink(0xA4A9B6, true), 0.96))
                            .hover(move |s| s.bg(hover_bg).text_color(hex_rgba(ink(0xE2E5EE, false), 1.0)))
                    })
                    .child(
                        div()
                            .id("icon")
                            .w(px(16.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(if active { 0.95 } else { 0.65 })
                            .eased()
                            .child(
                                ctrl_svg(
                                    sec.icon(),
                                    14.,
                                    hex_rgba(if active { ink(0xF5F6FA, false) } else { ink(0xA4A9B6, true) }, 1.0),
                                )
                                .id("glyph")
                                .eased(),
                            ),
                    )
                    .child(sec.label())
                    .tactile()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller
                            .update(cx, |c, cx| c.open_settings_page(Some(sec), cx));
                    }));
                glide(("settings-nav-row", sec as usize), row)
            })
            .collect();

        (!rows.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(NAV_ROW_GAP))
                .child(glide(
                    group_label,
                    div()
                        .px(px(10.))
                        .h(spx(NAV_HEADER_H))
                        .flex_none()
                        .line_height(spx(16.))
                        .text_size(spx(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex_rgba(ink(0x7C8190, true), 0.95))
                        .child(group_label),
                ))
                .children(rows)
        })
    };

    let nav_groups: Vec<_> = NAV.iter().filter_map(|(label, items)| make_nav_group(label, items, cx)).collect();
    let scale = crate::theme_util::ts();
    let nav_highlight = nav_highlight_y(section, &shows, c.nav_h * scale, NAV_HEADER_H * scale).map(|y| {
        div()
            .absolute()
            .left_0()
            .right_0()
            .h(spx(c.nav_h))
            .rounded(px(c.nav_r))
            .bg(subtle_white(0.08))
            .child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(8.))
                    .w(px(2.))
                    .h(spx(16.))
                    .rounded_full()
                    .bg(hex_rgba(theme.accent, 0.95)),
            )
            .with_spring(
                "settings-nav-highlight",
                crate::theme_util::spring_to(arona_motion::SpringToken::Dot, px(y)).with_epsilon(0.25),
                |el, y| el.top(y),
            )
    });

    let compact = settings_compact(window, &win.controller, cx);
    let touch = crate::touch_ui(window);

    // Compact (phone) layout: title + search + horizontally scrollable section pills.
    let section_pills: Vec<_> = if compact {
        SettingsSection::ALL
            .iter()
            .copied()
            .filter(|s| shows(s))
            .map(|sec| {
                let pill = pill_btn(
                    SharedString::from(format!("settings-pill-{sec:?}")),
                    sec.label(),
                    sec == section,
                    &theme,
                )
                .flex_none()
                .whitespace_nowrap()
                .when(touch, |d| d.min_h(px(36.)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller
                        .update(cx, |c, cx| c.open_settings_page(Some(sec), cx));
                }));
                glide(("settings-pill", sec as usize), pill)
            })
            .collect()
    } else {
        Vec::new()
    };
    let (_, canvas_a, rail_a, _) = crate::theme_util::surface_alphas();
    let compact_header = div()
        .flex()
        .flex_col()
        .flex_none()
        .w_full()
        .gap(px(10.))
        .px(px(14.))
        .pt(px(12.))
        .pb(px(10.))
        .bg(hex_rgba(linear_rail(), rail_a))
        .border_b_1()
        .border_color(c.line(0.06))
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hex_rgba(ink(0xF5F6FA, false), 0.98))
                .child("Settings"),
        )
        .child(search_box(search_tf.clone(), c))
        .when(!any_match, |d| {
            d.child(arrive(
                div()
                    .text_xs()
                    .text_color(hex_rgba(ink(0x8A8F9E, true), 0.95))
                    .child("No settings match your search."),
                "settings-no-match",
                Tween::Enter,
                6.,
            ))
        })
        .child(glide_scope(
            "settings-pills",
            div()
                .id("settings-pill-scroll")
                .flex()
                .items_center()
                .gap(px(6.))
                .w_full()
                .min_w_0()
                .overflow_x_scroll()
                .children(section_pills),
        ));

    let left_rail = div()
        .flex()
        .flex_col()
        .justify_between()
        .w(px(208.))
        .flex_none()
        .h_full()
        .bg(hex_rgba(linear_rail(), rail_a))
        .border_r_1()
        .border_color(c.line(0.06))
        .px(px(12.))
        .py(px(18.))
        .child(
            div()
                .id("settings-nav-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .gap(px(16.))
                .child(
                    div()
                        .px(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hex_rgba(ink(0xF5F6FA, false), 0.98))
                                .child("Settings"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(hex_rgba(ink(0x8A8F9E, true), 0.95))
                                .child("Customize your browser"),
                        ),
                )
                .child(search_box(search_tf, c))
                .when(!any_match, |d| {
                    d.child(arrive(
                        div()
                            .px(px(10.))
                            .text_xs()
                            .text_color(hex_rgba(ink(0x8A8F9E, true), 0.95))
                            .child("No settings match your search."),
                        "settings-no-match",
                        Tween::Enter,
                        6.,
                    ))
                })
                .child(glide_scope(
                    "settings-nav",
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(px(NAV_GROUP_GAP))
                        .children(nav_highlight)
                        .children(nav_groups),
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .pt(px(10.))
                .border_t_1()
                .border_color(c.line(0.05))
                .child(general::render_update_sidebar(win, &theme, cx))
                .child(
                    div()
                        .px(px(10.))
                        .text_xs()
                        .text_color(hex_rgba(ink(0x8A8F9E, true), 0.9))
                        .child(format!("Your data stays on {}.", crate::THIS_DEVICE)),
                ),
        );

    // What the content area shows; a new one fades in.
    let body_id = if search_query.is_empty() { format!("{section:?}") } else { "search".to_owned() };
    let body = if !search_query.is_empty() {
        render_search_results(&hits, &theme, cx)
    } else {
        match section {
        SettingsSection::General => general::render_general_section(win, &theme, cx),
        SettingsSection::Appearance => general::render_appearance_section(win, &theme, cx),
        SettingsSection::Performance => general::render_performance_section(win, &theme, cx),
        SettingsSection::Profiles => extensions::render_profiles_section(win, &theme, cx),
        SettingsSection::Shortcuts => extensions::render_shortcuts_section(win, &theme, cx),
        SettingsSection::Passwords => passwords::render_passwords_section(win, &theme, cx),
        SettingsSection::HistoryPrivacy => privacy::render_history_privacy_section(win, &theme, cx),
        SettingsSection::Adblock => adblock::render_adblock_section(win, &theme, cx).into_any_element(),
        SettingsSection::ControlPanelYouTube => {
            control_panels::render_youtube_control_panel_section(win, &theme, cx).into_any_element()
        }
        SettingsSection::ControlPanelX => {
            control_panels::render_x_control_panel_section(win, &theme, cx).into_any_element()
        }
        SettingsSection::ControlPanelReddit => {
            control_panels::render_reddit_control_panel_section(win, &theme, cx).into_any_element()
        }
        SettingsSection::ControlPanelPixiv => {
            control_panels::render_pixiv_control_panel_section(win, &theme, cx).into_any_element()
        }
        SettingsSection::Sync => privacy::render_sync_section(win, &theme, cx),
        SettingsSection::Import => privacy::render_import_section(win, &theme, cx),
        SettingsSection::Extensions => extensions::render_extensions_section(win, &theme, cx),
        }
    };

    div()
        .flex()
        .when(compact, |d| d.flex_col())
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .when(compact, |d| d.child(compact_header))
        .when(!compact, |d| d.child(left_rail))
        .child(
            div()
                .id("settings-content-scroll")
                .track_scroll(&SETTINGS_SCROLL.with(|h| h.borrow().clone()))
                .flex_1()
                .min_w_0()
                .when(!compact, |d| d.h_full())
                .min_h_0()
                .overflow_y_scroll()
                .bg(hex_rgba(linear_canvas(), canvas_a))
                // Column (like the drawer's scroller) so the page's height is its content's
                // height and can exceed the window; a row here sized it to the window.
                .flex()
                .flex_col()
                .items_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .w_full()
                        .max_w(px(820.))
                        .px(px(if compact { 14. } else { 40. }))
                        .py(px(if compact { 16. } else { 32. }))
                        .gap(px(22.))
                        // Glides rather than `arrive`s: the page already fades in when it opens.
                        .child(glide_scope(
                            "settings-body",
                            glide(body_id, div().child(glide_scope("settings-cards", body))),
                        )),
                ),
        )
        .into_any_element()
}

pub(super) fn card_title(text: &str, theme: &SpaceTheme) -> Div {
    div()
        .text_base()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hex_rgba(theme.text_primary, 1.0))
        .child(text.to_owned())
}

pub(super) fn card_note(text: impl Into<SharedString>, _theme: &SpaceTheme) -> Div {
    // Fixed light grey instead of theme.text_muted: some space themes make muted text too dim
    // on the dark settings cards.
    div()
        .text_xs()
        .line_height(spx(17.))
        .text_color(hex_rgba(ink(0xA4A9B6, true), 0.95))
        .child(text.into())
}

pub(super) fn toggle_row(
    id: &'static str,
    label: &'static str,
    desc: &'static str,
    enabled: bool,
    theme: &SpaceTheme,
    on_toggle: impl Fn(&mut PagesView, &ClickEvent, &mut Window, &mut Context<PagesView>) + 'static,
    cx: &mut Context<PagesView>,
) -> Div {
    focus_match(
        label,
        theme,
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .py(px(10.))
            .border_b_1()
            .border_color(chrome().line(0.05))
            .child(row_text(label.into(), desc.into()))
            .child(
                crate::theme_util::switch(id, enabled, theme)
                    .on_click(cx.listener(on_toggle)),
            ),
    )
}

use SettingsSection as S;

/// The left rail, group by group.
const NAV: [(&str, &[SettingsSection]); 4] = [
    ("BROWSER", &[S::General, S::Appearance, S::Performance, S::Profiles, S::Shortcuts]),
    ("PRIVACY & SECURITY", &[S::Passwords, S::HistoryPrivacy, S::Adblock]),
    ("ACCOUNT & DATA", &[S::Sync, S::Import]),
    (
        "ADD-ONS",
        &[
            S::Extensions,
            S::ControlPanelYouTube,
            S::ControlPanelX,
            S::ControlPanelReddit,
            S::ControlPanelPixiv,
        ],
    ),
];
const NAV_ROW_GAP: f32 = 2.;
const NAV_GROUP_GAP: f32 = 16.;
const NAV_HEADER_H: f32 = 20.;

/// Top of `section`'s row inside the rail, from the same sizes the rail is laid out with.
/// `None` while the search hides it.
fn nav_highlight_y(
    section: SettingsSection,
    shows: impl Fn(&SettingsSection) -> bool,
    row_h: f32,
    header_h: f32,
) -> Option<f32> {
    let mut y = 0.;
    for (_, items) in NAV {
        let rows: Vec<_> = items.iter().filter(|s| shows(s)).collect();
        if rows.is_empty() {
            continue;
        }
        if let Some(i) = rows.iter().position(|s| **s == section) {
            return Some(y + header_h + NAV_ROW_GAP + i as f32 * (row_h + NAV_ROW_GAP));
        }
        y += header_h + rows.len() as f32 * (row_h + NAV_ROW_GAP) + NAV_GROUP_GAP;
    }
    None
}

#[cfg(test)]
mod nav_tests {
    use super::*;

    #[test]
    fn highlight_follows_the_visible_rows() {
        let y = |s, hide: &[SettingsSection]| nav_highlight_y(s, |x| !hide.contains(x), 32., 20.);
        assert_eq!(y(S::General, &[]), Some(22.));
        assert_eq!(y(S::Appearance, &[]), Some(56.));
        // Second group: 20 + 5 rows of 34 + 16, then its own header.
        assert_eq!(y(S::Passwords, &[]), Some(228.));
        assert_eq!(y(S::Passwords, NAV[0].1), Some(22.));
        assert_eq!(y(S::General, &[S::General]), None);
        // Every section can be reached from the rail.
        assert!(S::ALL.iter().all(|s| y(*s, &[]).is_some()));
    }
}

thread_local! {
    static SETTINGS_SCROLL: std::cell::RefCell<gpui::ScrollHandle> =
        std::cell::RefCell::new(gpui::ScrollHandle::new());
    static FOCUS_SETTING: std::cell::RefCell<Option<(&'static str, std::time::Instant, bool)>> =
        const { std::cell::RefCell::new(None) };
}

fn request_setting_focus(label: &'static str) {
    FOCUS_SETTING.with(|slot| *slot.borrow_mut() = Some((label, std::time::Instant::now(), true)));
}

/// Highlights and scrolls once to the row matching the last clicked search result.
pub(super) fn focus_match(label: &str, theme: &SpaceTheme, el: Div) -> Div {
    let matched = FOCUS_SETTING.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some((target, at, _)) = *guard else {
            return false;
        };
        if at.elapsed() > std::time::Duration::from_secs(3) {
            *guard = None;
            return false;
        }
        let a = label.to_lowercase();
        let b = target.to_lowercase();
        !a.is_empty() && !b.is_empty() && (a == b || a.contains(&b) || b.contains(&a))
    });
    // Always there and outside the row's layout, so it can fade and never moves the row.
    let el = el.relative().child(
        div()
            .id(SharedString::from(format!("focus-{label}")))
            .absolute()
            .left(px(-8.))
            .right(px(-8.))
            .top(px(-6.))
            .bottom(px(-6.))
            .rounded_md()
            .bg(hex_rgba(theme.accent, 0.14))
            .border_1()
            .border_color(hex_rgba(theme.accent, 0.72))
            .opacity(if matched { 1.0 } else { 0.0 })
            .eased(),
    );
    if !matched {
        return el;
    }
    el.child(
        gpui::canvas(
            |bounds, _, _| {
                let should_scroll = FOCUS_SETTING.with(|slot| {
                    let mut guard = slot.borrow_mut();
                    if let Some((_, _, pending)) = guard.as_mut()
                        && *pending
                    {
                        *pending = false;
                        return true;
                    }
                    false
                });
                if should_scroll {
                    SETTINGS_SCROLL.with(|h| {
                        let h = h.borrow();
                        let view = h.bounds();
                        if view.size.height > px(0.) {
                            let target_top = view.origin.y + px(48.);
                            let delta = bounds.origin.y - target_top;
                            let next_y = (h.offset().y - delta).min(px(0.));
                            h.set_offset(gpui::point(px(0.), next_y));
                        }
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0(),
    )
}

/// Searchable settings that live inside a section: `(section, label, keywords)`.
/// Site-tweak toggles come from `control_panels::search_index`.
const SETTING_INDEX: &[(SettingsSection, &str, &str)] = &[
    (S::General, "Arona updates", "check for updates install new version changelog sidebar"),
    (S::General, "Search engine", "default search google bing duckduckgo"),
    (S::General, "Search suggestions", "autocomplete address bar"),
    (S::General, "Spell check", "misspelled words writing"),
    (S::General, "Languages", "spell check dictionary writing"),
    (S::General, "Picture-in-Picture when you switch tabs", "pip video floating window"),
    (S::General, "Video speed & frame controls", "video speed playback rate frame step save frame screenshot"),
    (S::General, "Enlarge pictures on hover", "image zoom preview"),
    (S::General, "Auto Peek for external links", "peek view links"),
    (S::General, "Playback controls", "media player excluded sites background volume"),
    (S::General, "Organize downloads by website", "downloads folder subfolder host site"),
    (S::General, "Default browser", "make arona default links other apps"),
    (S::General, "Mini Window from any app", "global hotkey system wide shortcut quick window"),
    (S::General, "Links that open apps", "external protocol desktop app discord mailto always allow"),
    (S::General, "Always on top", "pin window topmost float above other windows"),
    (S::General, "Desktop site by default", "android desktop mode"),
    (S::General, "WebView remote debugging", "android chrome inspect usb"),
    (S::General, "Retard-mode", "comic sans fun silly"),
    (S::Appearance, "Browser style", "ui style default arc look"),
    (S::Appearance, "Window transparency", "transparent frosted glass acrylic blur translucent backdrop"),
    (S::Appearance, "Frost intensity", "frosted glass acrylic blur strength light medium heavy"),
    (S::Appearance, "Tint opacity", "transparency alpha glass opacity chrome tint"),
    (S::Appearance, "Surface opacity", "surface transparency cards tiles address bar settings glass"),
    (S::Appearance, "Toolbar layout", "single multiple toolbars collapsed sidebar"),
    (S::Appearance, "Always show the title bar", "single toolbar top bar window buttons pin titlebar"),
    (S::Appearance, "Expand collapsed sidebar on hover", "compact icon rail"),
    (S::Appearance, "Bottom address bar", "android address bar position"),
    (S::Appearance, "Themes", "theme colors presets space look"),
    (S::Appearance, "Save theme", "saved custom themes delete preset"),
    (S::Appearance, "Backdrop", "favorite tiles address bar pill color"),
    (S::Appearance, "Custom colors", "color picker accent background"),
    (S::Appearance, "Space name and icon", "rename space emoji icon"),
    (S::Appearance, "Remove this Space", "delete space"),
    (S::Appearance, "Show or hide the sidebar", "sidebar tabs list"),
    (S::Appearance, "Sidebar width", "sidebar size room"),
    (S::Appearance, "Favorite icon size", "favorites tiles"),
    (S::Appearance, "Favorites layout", "favorites per row tiles grid arrange order columns"),
    (S::Appearance, "Folder item counts", "pinned folder badge"),
    (S::Appearance, "Page frame", "border around web page"),
    (S::Appearance, "Top bar buttons", "toolbar buttons show hide"),
    (S::Appearance, "App icon", "taskbar icon"),
    (S::Appearance, "Row density", "compact comfortable sidebar rows height"),
    (S::Appearance, "Sidebar min width", "resize sidebar"),
    (S::Appearance, "Sidebar max width", "resize sidebar"),
    (S::Appearance, "Text scale", "font size zoom interface"),
    (S::Appearance, "UI font", "font family typography"),
    (S::Appearance, "OLED font smoothing", "oled grayscale antialiasing fringing subpixel cleartype"),
    (S::Appearance, "Animation speed", "motion springs transitions"),
    (S::Appearance, "Reduced motion", "animations accessibility"),
    (S::Appearance, "Smooth animations", "refresh rate hz"),
    (S::Appearance, "Max New Tab favorites", "new tab page tiles"),
    (S::Appearance, "Max New Tab history items", "new tab page recent pages"),
    (S::Appearance, "Command Bar width", "ctrl+t ctrl+l"),
    (S::Appearance, "Command Bar max results", "rows"),
    (S::Appearance, "Command Bar placeholder", "text"),
    (S::Appearance, "Advanced color pins", "pin scope semantic tokens contrast"),
    (S::Appearance, "Share or import pack", "export appearance json clipboard"),
    (S::Appearance, "Reset appearance", "defaults"),
    (S::Performance, "Keep open tabs after restart", "restore session tabs"),
    (S::Performance, "VPN module", "mullvad vpn shield"),
    (S::Performance, "GPU boost", "gpu rasterization zero-copy"),
    (S::Performance, "Efficiency mode", "ecoqos power low priority"),
    (S::Performance, "Page access for other programs", "accessibility screen reader input method ime speed"),
    (S::Performance, "Core count limit", "cpu cores"),
    (S::Performance, "CPU usage cap", "cpu limit"),
    (S::Performance, "Game mode", "gaming fullscreen priority sleep tabs"),
    (S::Profiles, "Spaces and profiles", "cookies sign-ins profile"),
    (S::Shortcuts, "Keyboard shortcuts", "keys hotkeys bindings"),
    (S::Passwords, "Saved logins", "passwords usernames"),
    (S::Passwords, "Add a login", "password new"),
    (S::Passwords, "Import, export and clear passwords", "csv json"),
    (S::Passwords, "Addresses", "autofill address"),
    (S::Passwords, "Payment cards", "credit card autofill"),
    (S::HistoryPrivacy, "Browsing history", "search remove visited pages"),
    (S::HistoryPrivacy, "Clear browsing data", "danger zone cookies cache delete"),
    (S::Adblock, "Ad blocker", "turn on off"),
    (S::Adblock, "Blocking level", "light standard strict trackers site breaks"),
    (S::Adblock, "Hide ad elements", "cosmetic cookie banners sponsored"),
    (S::Adblock, "Block ad pop-ups", "popups redirects new windows"),
    (S::Adblock, "YouTube ad blocking", "skip video ads"),
    (S::Adblock, "Sites where blocking is paused", "allowlist whitelist exceptions"),
    (S::Adblock, "Filter lists", "easylist subscriptions"),
    (S::Adblock, "Your own rules", "custom filters"),
    (S::Adblock, "Live rule tester", "test url"),
    (S::Adblock, "Live request log", "blocked requests"),
    (S::Sync, "Turn on sync", "enable"),
    (S::Sync, "Sync spaces and tabs", "what to sync"),
    (S::Sync, "Sync passwords", "what to sync"),
    (S::Sync, "Sync history", "what to sync"),
    (S::Sync, "Your sync server", "url token passphrase e2ee pairing"),
    (S::Import, "Import from browsers on this computer", "chrome firefox edge zen"),
    (S::Import, "Import passwords from a file", "csv json"),
    (S::Import, "Import from a folder", "profile folder places.sqlite"),
    (S::Extensions, "Extensions", "chrome web store edge add-ons install"),
    (S::Extensions, "Extension updates", "check"),
];

/// Matches for a Settings search: whole sections first (so Enter keeps opening the first
/// matching page), then individual settings. Empty query -> nothing.
fn setting_hits(query: &str) -> Vec<(SettingsSection, &'static str, &'static str)> {
    if query.is_empty() {
        return Vec::new();
    }
    let sections = S::ALL.iter().filter(|s| s.matches_search(query)).map(|&s| (s, s.label(), ""));
    let rows = SETTING_INDEX
        .iter()
        .copied()
        .chain(control_panels::search_index())
        .filter(|&(s, l, k)| S::words_match(&format!("{l} {k} {}", s.label()), query));
    sections.chain(rows).collect()
}

/// The settings search field: the field's own box by default, a soft borderless pill in Arc.
fn search_box(tf: Entity<TextField>, c: Chrome) -> Div {
    div().when(c.arc, |d| d.rounded(px(c.nav_r)).px(px(12.)).bg(subtle_white(0.06))).child(tf)
}

/// Content area while the search box has text: one clickable row per hit.
fn render_search_results(
    hits: &[(SettingsSection, &'static str, &'static str)],
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let c = chrome();
    let hover_bg = subtle_white(0.055);
    let rows = hits.iter().enumerate().map(|(i, &(sec, label, desc))| {
        let sub = if desc.is_empty() { sec.label().to_owned() } else { format!("{} · {desc}", sec.label()) };
        let row = div()
            .id(("settings-hit", i))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(c.nav_r))
            .hover(move |s| s.bg(hover_bg))
            .tactile()
            .child(row_text(label.into(), sub.into()))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                request_setting_focus(label);
                if let Some(i) = &this.settings_inputs {
                    i.settings_search.update(cx, |tf, cx| tf.set_text("", window, cx));
                }
                this.controller.update(cx, |c, cx| c.open_settings_page(Some(sec), cx));
            }));
        glide(format!("{sec:?}-{label}-{desc}"), row)
    });
    section_card(theme)
        .child(card_title("Search results", theme))
        .when(hits.is_empty(), |d| d.child(glide("no-hits", card_note("No settings match your search.", theme))))
        .children(rows)
        .into_any_element()
}
