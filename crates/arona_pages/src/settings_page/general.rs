use crate::theme_util::spx;
use crate::theme_util::ink;
use super::*;
use arona_core::model::PageAccess;

const fn top_bar_icon(item: TopBarItem) -> Icon {
    match item {
        TopBarItem::Navigation => Icon::Reload,
        TopBarItem::CopyUrl => Icon::Link,
        TopBarItem::Shield => Icon::Shield,
        TopBarItem::Boosts => Icon::Pencil,
        TopBarItem::Favorite => Icon::Bookmark,
        TopBarItem::SplitView => Icon::Split,
        TopBarItem::PopOut => Icon::Pip,
        TopBarItem::FindInPage => Icon::Search,
        TopBarItem::DevTools => Icon::Code,
        TopBarItem::ReaderMode => Icon::Reader,
        TopBarItem::Screenshot => Icon::Camera,
        TopBarItem::Extensions => Icon::Extensions,
        TopBarItem::Settings => Icon::Settings,
    }
}

pub(super) fn render_general_section(
    win: &mut PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let retard_mode = win.controller.read(cx).data.retard_mode;
    let always_on_top = win.controller.read(cx).data.always_on_top;
    let mini_global = win.controller.read(cx).data.mini_window_global;

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(section_heading(
            "General",
            if cfg!(target_os = "android") {
                "Everyday basics: your search engine, videos, and links."
            } else {
                "Everyday basics: your search engine, spell check, videos, and default browser."
            },
            theme,
        ))
        .children(
            render_browser_pref_cards(win, theme, cx)
                .into_iter()
                .enumerate()
                .map(|(i, card)| glide(("gen-card", i), card)),
        )
        .child(glide(
            "gen-window",
            section_card(theme)
                .when(cfg!(target_os = "android"), |d| d.hidden())
                .child(card_title("Window", theme))
                .child(toggle_row(
                    "set-always-on-top",
                    "Always on top",
                    "Keep the Arona window floating above other windows.",
                    always_on_top,
                    theme,
                    |this, _, window, cx| {
                        let next = this.controller.update(cx, |c, cx| {
                            let next = !c.data.always_on_top;
                            c.data.always_on_top = next;
                            c.save_now();
                            c.show_toast(
                                if next { "Always on top enabled" } else { "Always on top disabled" },
                                cx,
                            );
                            cx.notify();
                            next
                        });
                        arona_ui_kit::win_util::set_window_always_on_top(window, next);
                    },
                    cx,
                ))
                .child(toggle_row(
                    "set-mini-window-global",
                    "Mini Window from any app",
                    "Its shortcut (Ctrl+Alt+N unless you changed it) also works while you use another app. Other apps then no longer get that shortcut.",
                    mini_global,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            let next = !c.data.mini_window_global;
                            c.set_mini_window_global(next, cx);
                        });
                    },
                    cx,
                )),
        ))
        .children(render_external_apps_card(win, theme, cx).map(|card| glide("gen-apps", card)))
        .child(glide(
            "gen-fun",
            section_card(theme)
                .child(card_title("Just for fun", theme))
                .child(toggle_row(
                    "set-retard-mode",
                    "Retard-mode",
                    "Comic Sans everywhere and silly messages (purely cosmetic)",
                    retard_mode,
                    theme,
                    |this, _, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.data.retard_mode = !c.data.retard_mode;
                            c.save_now();
                            cx.notify();
                        });
                    },
                    cx,
                )),
        ))
        .into_any_element()
}

/// Sites allowed to open desktop apps without asking; hidden while there are none.
fn render_external_apps_card(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Option<Div> {
    let allowed = win.controller.read(cx).data.external_apps_allowed.clone();
    if allowed.is_empty() {
        return None;
    }
    let rows: Vec<_> = allowed
        .into_iter()
        .enumerate()
        .map(|(i, rule)| {
            let label = format!("{} opens {}: links", rule.0, rule.1);
            let id = format!("{}-{}", rule.0, rule.1);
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
                        .child(label),
                )
                .child(
                    pill_btn(SharedString::from(format!("set-ext-app-rm-{i}")), "Remove", false, theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| c.forget_external_app(&rule, cx));
                        }),
                    ),
                );
            glide(id, row)
        })
        .collect();
    Some(
        section_card(theme)
            .child(card_title("Links that open apps", theme))
            .child(card_note("These sites open their desktop app without asking.", theme))
            .child(glide_scope("ext-apps", div().flex().flex_col().gap(px(6.)).children(rows))),
    )
}

/// Compact updater + release changelog widget pinned to the bottom of the Settings left rail.
pub(super) fn render_update_sidebar(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Div {
    use arona_state::UpdateStatus;
    let status = win.controller.read(cx).update_status.clone();
    let current = option_env!("ARONA_BUILD_VERSION").unwrap_or(if cfg!(debug_assertions) {
        "dev"
    } else {
        arona_core::updater::APP_VERSION
    });
    let (note, changelog, install) = match &status {
        UpdateStatus::Idle => (format!("v{current}"), None, false),
        UpdateStatus::Checking => (format!("v{current} · Checking..."), None, false),
        UpdateStatus::UpToDate => (format!("v{current} · Up to date"), None, false),
        UpdateStatus::Downloading => (format!("v{current} · Downloading..."), None, false),
        UpdateStatus::Error(e) => (format!("v{current} · {e}"), None, false),
        UpdateStatus::Available(info) if info.small => (
            format!("v{} available", info.manifest.version),
            (!info.manifest.changelog.trim().is_empty()).then(|| info.manifest.changelog.trim().to_owned()),
            true,
        ),
        UpdateStatus::Available(info) => (
            format!(
                "v{} needs full installer: {}",
                info.manifest.version,
                if info.manifest.full_url.is_empty() { "GitHub releases" } else { &info.manifest.full_url }
            ),
            (!info.manifest.changelog.trim().is_empty()).then(|| info.manifest.changelog.trim().to_owned()),
            false,
        ),
    };
    let control = if install {
        let btn = pill_btn("update-install", "Install and restart", true, theme)
            .w_full()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| c.install_update(cx));
            }));
        arrive(btn, "update-install-in", Tween::Enter, 0.)
    } else {
        pill_btn("update-check", "Check for updates", false, theme)
            .w_full()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| c.check_for_updates(true, cx));
            }))
            .into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(px(10.))
        .py(px(10.))
        .mb(px(8.))
        .rounded_lg()
        .bg(subtle_white(0.035))
        .border_1()
        .border_color(chrome().line(0.06))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex_rgba(ink(0xE2E5EE, false), 0.96))
                        .child("Updates"),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(hex_rgba(ink(0x9BA1B0, true), 0.95))
                .child(note),
        )
        .when_some(changelog, |d, text| {
            d.child(arrive(
                div()
                    .id("update-changelog")
                    .max_h(px(96.))
                    .overflow_y_scroll()
                    .px(px(6.))
                    .py(px(5.))
                    .rounded_md()
                    .bg(subtle_white(0.03))
                    .text_xs()
                    .text_color(hex_rgba(ink(0xC8CDD8, true), 0.92))
                    .child(text),
                "update-changelog-in",
                Tween::Enter,
                6.,
            ))
        })
        .child(control)
}

/// One setting: bold label and one plain sentence on the left, its control on the right.
pub(super) fn setting_row(
    label: &str,
    desc: impl Into<SharedString>,
    control: impl IntoElement,
    theme: &SpaceTheme,
) -> Div {
    super::focus_match(
        label,
        theme,
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    // Wrap the control under the label once the row gets narrower than this.
                    .min_w(px(160.))
                    .gap(px(2.))
                    .child(card_title(label, theme).font_weight(FontWeight::SEMIBOLD))
                    .child(card_note(desc, theme)),
            )
            .child(div().flex().flex_none().items_center().gap(px(6.)).child(control)),
    )
}

/// Label and helper sentence stacked above a wrapping row of choices.
pub(super) fn choice_group(
    label: &str,
    desc: impl Into<SharedString>,
    choices: Vec<impl IntoElement>,
    theme: &SpaceTheme,
) -> Div {
    super::focus_match(
        label,
        theme,
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(card_title(label, theme).font_weight(FontWeight::SEMIBOLD))
                    .child(card_note(desc, theme)),
            )
            .child(glide_scope(
                SharedString::from(format!("choices-{label}")),
                div().flex().flex_wrap().gap(px(8.)).children(choices),
            )),
    )
}

const SPELLCHECK_LANGUAGES: &[(&str, &str)] = &[
    ("en-US", "English (US)"),
    ("en-GB", "English (UK)"),
    ("de-DE", "Deutsch"),
    ("fr-FR", "Français"),
    ("es-ES", "Español"),
    ("it-IT", "Italiano"),
    ("nl-NL", "Nederlands"),
    ("pt-BR", "Português (BR)"),
    ("pl-PL", "Polski"),
    ("sv-SE", "Svenska"),
    ("ru-RU", "Русский"),
];

/// Search, Writing, Videos, and Default browser cards for the General section.
fn render_browser_pref_cards(
    win: &mut PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Vec<Div> {
    let active_profile = win.controller.read(cx).data.active_profile().clone();
    let engine_btns: Vec<_> = SearchEngine::presets()
        .into_iter()
        .enumerate()
        .map(|(i, eng)| {
            let is_cur = eng == active_profile.search_engine;
            let label = eng.label().to_owned();
            pill_btn(
                SharedString::from(format!("set-gen-eng-{i}")),
                &label,
                is_cur,
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    let pid = c.data.active_profile().id;
                    if let Some(p) = c.data.profile_mut(pid) {
                        p.search_engine = eng.clone();
                    }
                    c.save_now();
                    cx.notify();
                });
            }))
        })
        .collect();

    let (suggest_on, spell_on, spell_langs, engine_label) = {
        let d = &win.controller.read(cx).data;
        (
            d.search_suggestions,
            d.spellcheck_enabled,
            d.spellcheck_languages.clone(),
            d.active_profile().search_engine.label().to_owned(),
        )
    };
    let is_default = win
        .settings_inputs
        .as_mut()
        .map_or_else(arona_core::default_browser::is_default_browser, |inputs| {
            inputs.is_default_browser_cached()
        });
    let auto_pip_on = win.controller.read(cx).data.auto_pip;
    let video_controls_on = win.controller.read(cx).data.video_controls_enabled;
    let hover_zoom_on = win.controller.read(cx).data.hover_zoom_enabled;
    let auto_peek_on = win.controller.read(cx).data.auto_peek_enabled;
    let downloads_by_host_on = win.controller.read(cx).data.downloads_by_host;
    let (android_desktop_on, android_debug_on) = {
        let d = &win.controller.read(cx).data;
        (d.android_desktop_mode, d.android_webview_debugging)
    };

    let lang_btns: Vec<_> = SPELLCHECK_LANGUAGES
        .iter()
        .map(|&(code, label)| {
            pill_btn(
                SharedString::from(format!("spell-lang-{code}")),
                label,
                spell_langs.iter().any(|l| l == code),
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller
                    .update(cx, |c, cx| c.toggle_spellcheck_language(code, cx));
            }))
        })
        .collect();

    vec![
        section_card(theme)
            .child(card_title("Search", theme))
            .child(choice_group(
                "Search engine",
                format!(
                    "Used when you type something that isn't a web address. Applies to the \"{}\" profile.",
                    active_profile.name
                ),
                engine_btns,
                theme,
            ))
            .child(setting_row(
                "Search suggestions",
                format!(
                    "Shows ideas as you type in the Command Bar. When on, what you type (except web addresses) is sent to {engine_label}."
                ),
                crate::theme_util::switch("set-suggest", suggest_on, theme)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller
                            .update(cx, |c, cx| c.set_search_suggestions(!suggest_on, cx));
                    })),
                theme,
            )),
        section_card(theme)
            .when(cfg!(target_os = "android"), |d| d.hidden())
            .child(card_title("Writing", theme))
            .child(setting_row(
                "Spell check",
                "Underlines misspelled words as you type. Right-click a word for fixes.",
                crate::theme_util::switch("set-spell", spell_on, theme)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller
                            .update(cx, |c, cx| c.set_spellcheck_enabled(!spell_on, cx));
                    })),
                theme,
            ))
            .when(spell_on, |d| {
                d.child(arrive(
                    choice_group("Languages", "Pick every language you write in.", lang_btns, theme),
                    "spell-langs",
                    Tween::Enter,
                    6.,
                ))
            }),
        section_card(theme)
            .child(card_title("Videos", theme))
            .child(setting_row(
                "Picture-in-Picture when you switch tabs",
                "A playing video keeps going in a small floating window, and moves back when you return to its tab.",
                crate::theme_util::switch("set-auto-pip", auto_pip_on, theme)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller
                            .update(cx, |c, cx| c.set_auto_pip(!auto_pip_on, cx));
                    })),
                theme,
            ))
            .child(setting_row(
                "Video speed & frame controls",
                "Point at a video for speed (S/D/R), frame-step, and Save Frame controls.",
                crate::theme_util::switch("set-video-controls", video_controls_on, theme)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller
                            .update(cx, |c, cx| c.set_video_controls_enabled(!video_controls_on, cx));
                    })),
                theme,
            )),
        section_card(theme)
            .child(card_title("Pictures", theme))
            .child(setting_row(
                "Enlarge pictures on hover",
                "Rest the pointer on a picture or picture link to see it larger. Applies to pages you open or reload.",
                crate::theme_util::switch("set-hover-zoom", hover_zoom_on, theme)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            c.data.hover_zoom_enabled = !hover_zoom_on;
                            c.save_now();
                            cx.notify();
                        });
                    })),
                theme,
            )),
        section_card(theme)
            .child(card_title("Links", theme))
            .child(setting_row(
                "Auto Peek for external links",
                "Clicking an external link opens it in Peek view automatically; same-site links stay on the page or open in a tab.",
                crate::theme_util::switch("set-auto-peek", auto_peek_on, theme)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller
                            .update(cx, |c, cx| c.set_auto_peek_enabled(!auto_peek_on, cx));
                    })),
                theme,
            )),
        render_playback_controls_card(win, theme, cx),
        section_card(theme)
            .child(card_title("Downloads", theme))
            .child(setting_row(
                "Organize downloads by website",
                "Save downloads into subfolders named after the website (for example, Downloads\\pixiv.net).",
                crate::theme_util::switch("set-downloads-by-host", downloads_by_host_on, theme)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.controller
                            .update(cx, |c, cx| c.set_downloads_by_host(!downloads_by_host_on, cx));
                    })),
                theme,
            )),
        section_card(theme)
            .when(cfg!(target_os = "android"), |d| d.hidden())
            .child(card_title("Default browser", theme))
            .child(if is_default {
                let row = setting_row(
                    "Arona is your default browser",
                    "Links you open from other apps open here.",
                    div(),
                    theme,
                );
                arrive(row, "is-default", Tween::Enter, 0.)
            } else {
                let row = setting_row(
                    "Arona is not your default browser",
                    "Make it the default so links from other apps open here. Windows will ask you to confirm.",
                    pill_btn("set-default-browser", "Make default", true, theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(inputs) = this.settings_inputs.as_mut() {
                                inputs.cached_default_browser = None;
                            }
                            this.controller.update(cx, |c, cx| c.make_default_browser(cx));
                        }),
                    ),
                    theme,
                );
                arrive(row, "not-default", Tween::Enter, 0.)
            }),
        section_card(theme)
            .when(!cfg!(target_os = "android"), |d| d.hidden())
            .child(card_title("Android WebView", theme))
            .child(toggle_row(
                "set-android-desktop-mode",
                "Desktop site by default",
                "Ask websites for their desktop version in new tabs",
                android_desktop_on,
                theme,
                move |this, _, _, cx| {
                    this.controller
                        .update(cx, |c, cx| c.set_android_desktop_mode(!android_desktop_on, cx));
                },
                cx,
            ))
            .child(toggle_row(
                "set-android-webview-debugging",
                "WebView remote debugging",
                "Inspect pages from a computer over USB using chrome://inspect",
                android_debug_on,
                theme,
                move |this, _, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.set_android_webview_debugging(!android_debug_on, cx);
                    });
                },
                cx,
            )),
    ]
}

pub(super) fn render_performance_section(
    win: &mut PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let (
        restore_on,
        unload_on,
        efficiency,
        page_access,
        vpn_on,
        gpu_on,
        game_mode_on,
        cpu_core_limit,
        cpu_usage_cap_pct,
    ) = {
        let d = &win.controller.read(cx).data;
        (
            d.restore_tabs,
            d.unload_inactive_tabs,
            d.efficiency_setting(),
            d.page_access,
            d.vpn_enabled,
            d.gpu_boost,
            d.game_mode,
            d.cpu_core_limit,
            d.cpu_usage_cap_pct,
        )
    };
    let available_cores = arona_ui_kit::game_mode::logical_cpu_count();

    let cpu_core_btns: Vec<_> = [
        (2, "2"),
        (4, "4"),
        (6, "6"),
        (8, "8"),
        (0, "Unlimited"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (cores, label))| {
        pill_btn(
            SharedString::from(format!("set-cpu-cores-{i}")),
            label,
            cpu_core_limit == cores,
            theme,
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.controller
                .update(cx, |c, cx| c.set_cpu_core_limit(cores, cx));
        }))
    })
    .collect();

    let efficiency_btns: Vec<_> = [
        (Some(true), "On"),
        (Some(false), "Off"),
        (None, "Windows"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (mode, label))| {
        pill_btn(
            SharedString::from(format!("set-efficiency-{i}")),
            label,
            efficiency == mode,
            theme,
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.controller
                .update(cx, |c, cx| c.set_efficiency_mode(mode, cx));
        }))
    })
    .collect();

    let page_access_btns: Vec<_> = [
        (PageAccess::Automatic, "Automatic"),
        (PageAccess::Off, "Off"),
        (PageAccess::Everything, "Everything"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (access, label))| {
        pill_btn(
            SharedString::from(format!("set-page-access-{i}")),
            label,
            page_access == access,
            theme,
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.controller
                .update(cx, |c, cx| c.set_page_access(access, cx));
        }))
    })
    .collect();

    let cpu_cap_btns: Vec<_> = [
        (25, "25%"),
        (50, "50%"),
        (75, "75%"),
        (0, "Unlimited"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (pct, label))| {
        pill_btn(
            SharedString::from(format!("set-cpu-cap-{i}")),
            label,
            cpu_usage_cap_pct == pct,
            theme,
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.controller
                .update(cx, |c, cx| c.set_cpu_usage_cap_pct(pct, cx));
        }))
    })
    .collect();

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(section_heading(
            "Performance",
            if cfg!(target_os = "android") {
                "Control tab restore behaviour."
            } else {
                "Control tab restore, CPU limits, and gaming priority."
            },
            theme,
        ))
        .child(
            section_card(theme)
                .child(card_title("Tabs", theme))
                .child(setting_row(
                    "Keep open tabs after restart",
                    "Saves your open tabs, pinned or not, and brings them back the next time Arona starts.",
                    crate::theme_util::switch("set-restore-tabs", restore_on, theme)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.set_restore_tabs(!restore_on, cx));
                        })),
                    theme,
                ))
                .child(setting_row(
                    "Unload inactive tabs",
                    "Saves memory: once more than 8 tabs are loaded, the ones you used least recently are closed in the background and reload when you open them. Unloaded tabs lose anything typed into forms and their scroll position. Visible, split, playing, picture-in-picture, popped-out and loading tabs are never unloaded.",
                    crate::theme_util::switch("set-unload-tabs", unload_on, theme)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.set_unload_inactive_tabs(!unload_on, cx));
                        })),
                    theme,
                ))
        )
        .child(
            section_card(theme)
                .when(cfg!(target_os = "android"), |d| d.hidden())
                .child(card_title("Processor & gaming", theme))
                .child(setting_row(
                    "VPN module",
                    "Built-in Mullvad VPN (sidebar shield). Off by default; changing this needs a restart of Arona.",
                    crate::theme_util::switch("set-vpn-enabled", vpn_on, theme)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.set_vpn_enabled(!vpn_on, cx));
                        })),
                    theme,
                ))
                .child(setting_row(
                    "GPU boost",
                    "Rasterizes pages on the GPU with zero-copy for smoother heavy pages. Off by default; can glitch on some drivers. Needs a restart of Arona.",
                    crate::theme_util::switch("set-gpu-boost", gpu_on, theme)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.set_gpu_boost(!gpu_on, cx));
                        })),
                    theme,
                ))
                .child(choice_group(
                    "Efficiency mode",
                    "On: full speed while you use Arona, low priority with Windows Efficiency mode (EcoQoS) while you use another program. Off: Windows never throttles what you have open. Windows: leave it to Windows' own decision. Hidden tabs are always throttled.",
                    efficiency_btns,
                    theme,
                ))
                .child(choice_group(
                    "Page access for other programs",
                    "Input methods, screen readers and other tools can ask Arona what is on a page, which slows down long pages. Automatic: only the visible part, or everything for screen readers. Off: fastest, but such programs can't see pages. Everything: always the whole page. Needs a restart of Arona.",
                    page_access_btns,
                    theme,
                ))
                .child(choice_group(
                    "Core count limit",
                    &format!(
                        "Limit Arona and all its background processes to at most this many logical CPU cores ({available_cores} available)."
                    ),
                    cpu_core_btns,
                    theme,
                ))
                .child(choice_group(
                    "CPU usage cap",
                    "Hard cap on total CPU time across Arona and its web processes.",
                    cpu_cap_btns,
                    theme,
                ))
                .child(setting_row(
                    "Game mode",
                    "While a full-screen or borderless game is on screen, Arona gives it priority on the graphics card and processor and puts idle tabs to sleep. Visible pages and videos keep playing.",
                    crate::theme_util::switch("set-game-mode", game_mode_on, theme)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.set_game_mode(!game_mode_on, cx));
                        })),
                    theme,
                )),
        )
        .into_any_element()
}

/// Site exclusion list for the sidebar Mini Media Player playback controls.
fn render_playback_controls_card(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> Div {
    let excluded_hosts = win
        .controller
        .read(cx)
        .data
        .media_controls_excluded_hosts
        .clone();

    let input_row = win.settings_inputs.as_ref().map(|inputs| {
        let input = inputs.media_exclude_host.clone();
        let input_for_click = input.clone();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().child(input))
            .child(
                pill_btn("set-media-exclude-add", "Exclude", true, theme).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        let raw = input_for_click.read(cx).text().trim().to_owned();
                        if raw.is_empty() {
                            return;
                        }
                        input_for_click.update(cx, |tf, cx| tf.set_text("", window, cx));
                        this.controller.update(cx, |c, cx| {
                            if c.data.add_media_controls_excluded_host(&raw).is_some() {
                                c.save_now();
                                cx.notify();
                            }
                        });
                    },
                )),
            )
    });

    let rows: Vec<AnyElement> = if excluded_hosts.is_empty() {
        vec![glide("none-excluded", card_note("No excluded sites yet.", theme)).into_any_element()]
    } else {
        excluded_hosts
            .into_iter()
            .enumerate()
            .map(|(i, host)| {
                let host_for_rm = host.clone();
                let id = host.clone();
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
                            .child(host),
                    )
                    .child(
                        pill_btn(
                            SharedString::from(format!("set-media-exclude-rm-{i}")),
                            "Remove",
                            false,
                            theme,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.update(cx, |c, cx| {
                                if c.data.remove_media_controls_excluded_host(&host_for_rm) {
                                    c.save_now();
                                    cx.notify();
                                }
                            });
                        })),
                    );
                glide(id, row).into_any_element()
            })
            .collect()
    };

    section_card(theme)
        .child(card_title("Playback controls", theme))
        .child(card_note(
            "Excluded sites will not show the sidebar mini media player when playing in the background.",
            theme,
        ))
        .children(input_row)
        .child(glide_scope("excluded-hosts", div().flex().flex_col().gap(px(6.)).children(rows)))
}

pub(super) fn render_appearance_section(
    win: &PagesView,
    theme: &SpaceTheme,
    cx: &mut Context<PagesView>,
) -> AnyElement {
    let (
        space,
        spaces_count,
        hidden_items,
        sidebar_width,
        sidebar_collapsed,
        top_bar_shown,
        hide_frame,
        hide_folder_counts,
        app_icon,
    ) = {
        let ctrl = win.controller.read(cx);
        (
            ctrl.data.active_space().cloned(),
            ctrl.data.spaces.len(),
            ctrl.data.hidden_top_bar_items.clone(),
            ctrl.data.sidebar_width,
            ctrl.data.sidebar_collapsed,
            !ctrl.data.top_bar_auto_hides(),
            ctrl.data.hide_frame,
            ctrl.data.hide_folder_counts,
            ctrl.data.effective_app_icon().to_owned(),
        )
    };
    let browser_icon_btns: Vec<_> = arona_core::model::APP_ICON_PRESETS
        .iter()
        .enumerate()
        .map(|(i, &(id, label))| {
            pill_btn(
                SharedString::from(format!("set-browser-icon-{i}")),
                label,
                app_icon == id,
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| c.set_app_icon(id, cx));
            }))
        })
        .collect();
    let hover_bg = subtle_white(0.08);
    let space_id = space.as_ref().map(|s| s.id);
    let cur_icon = space
        .as_ref()
        .map(|s| s.icon.clone())
        .unwrap_or_else(|| SPACE_ICON_CHOICES[0].to_owned());

    let icon_btns: Vec<_> = SPACE_ICON_CHOICES
        .iter()
        .enumerate()
        .map(|(i, &glyph)| {
            let active = cur_icon == glyph;
            pill_btn(
                SharedString::from(format!("set-app-icon-{i}")),
                glyph,
                active,
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    if let Some(sp) = c.data.active_space_mut() {
                        sp.icon = glyph.to_owned();
                    }
                    c.save_now();
                    cx.notify();
                });
            }))
        })
        .collect();

    let (choices, labels, current_renamed, current_is_saved) = {
        let data = &win.controller.read(cx).data;
        let choices = data.theme_choices(theme);
        let labels: Vec<String> = choices.iter().map(|t| data.theme_label(&t.name)).collect();
        (
            choices,
            labels,
            data.theme_names.contains_key(&theme.name),
            data.is_saved_theme(&theme.name),
        )
    };
    let current_theme_name = theme.name.clone();
    let name_input = win.settings_inputs.as_ref().map(|s| s.theme_name.clone());
    let rename_row = name_input.map(|input| {
        let save_input = input.clone();
        let save_as_input = input.clone();
        let save_name = current_theme_name.clone();
        let reset_name = current_theme_name.clone();
        let delete_name = current_theme_name.clone();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().child(input))
            .child(
                pill_btn("set-theme-save", "Save theme", false, theme).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        let label = save_as_input.read(cx).text().trim().to_owned();
                        if label.is_empty() {
                            this.controller
                                .update(cx, |c, cx| c.show_toast("Enter a theme name first", cx));
                            return;
                        }
                        save_as_input.update(cx, |tf, cx| tf.set_text("", window, cx));
                        this.controller
                            .update(cx, |c, cx| c.save_custom_theme(&label, cx));
                    },
                )),
            )
            .child(
                pill_btn("set-theme-rename", "Rename", false, theme).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        let label = save_input.read(cx).text().trim().to_owned();
                        if label.is_empty() {
                            return;
                        }
                        save_input.update(cx, |tf, cx| tf.set_text("", window, cx));
                        this.controller
                            .update(cx, |c, cx| c.rename_theme(&save_name, &label, cx));
                    },
                )),
            )
            .when(current_renamed, |d| {
                d.child(arrive(
                    pill_btn("set-theme-reset", "Original name", false, theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.rename_theme(&reset_name, "", cx));
                        }),
                    ),
                    "set-theme-reset-in",
                    Tween::Enter,
                    0.,
                ))
            })
            .when(current_is_saved, |d| {
                d.child(arrive(
                    pill_btn("set-theme-delete", "Delete", false, theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller
                                .update(cx, |c, cx| c.delete_saved_theme(&delete_name, cx));
                        }),
                    ),
                    "set-theme-delete-in",
                    Tween::Enter,
                    0.,
                ))
            })
    });

    let swatches: Vec<_> = choices
        .into_iter()
        .enumerate()
        .map(|(i, preset)| {
            let is_cur = preset.name == theme.name;
            let p_clone = preset.clone();
            let swatch = div()
                .id(SharedString::from(format!("set-app-swatch-{i}")))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .w(px(180.))
                .px(px(12.))
                .py(px(10.))
                .rounded_lg()
                .bg(hex_rgba(preset.sidebar_bg, 0.98))
                .border_1()
                .border_color(if is_cur {
                    hex_rgba(preset.accent, 1.0)
                } else {
                    hex_rgba(preset.border, 0.7)
                })
                .text_color(hex_rgba(preset.text_primary, 1.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .w(px(10.))
                                .h(px(10.))
                                .rounded_full()
                                .bg(hex_rgba(preset.frame_bg, 1.0))
                                .border_1()
                                .border_color(hex_rgba(preset.border, 0.9)),
                        )
                        .child(
                            div()
                                .w(px(10.))
                                .h(px(10.))
                                .rounded_full()
                                .bg(hex_rgba(preset.accent, 1.0)),
                        ),
                )
                .child(div().text_xs().truncate().child(SharedString::from(labels[i].clone())))
                .tactile()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let rgb = theme_color_for_target(&p_clone, this.color_picker_target);
                    this.color_picker_hsv = rgb_to_hsv(rgb);
                    this.color_hex_input.update(cx, |tf, cx| {
                        tf.set_text(format_hex_color(rgb), window, cx);
                    });
                    this.controller.update(cx, |c, cx| {
                        c.set_active_space_theme(p_clone.clone(), cx);
                    });
                }));
            glide(preset.name, swatch)
        })
        .collect();

    let active_target = win.color_picker_target;
    let current_rgb = theme_color_for_target(theme, active_target);
    let color_picker_el = render_color_picker(
        "set-cp",
        active_target,
        current_rgb,
        win.color_picker_hsv,
        &win.color_hex_input,
        theme,
        move |target, this: &mut PagesView, window, cx| {
            this.color_picker_target = target;
            let rgb = {
                let ctrl = this.controller.read(cx);
                let t = ctrl
                    .data
                    .active_space()
                    .map(|s| s.theme.clone())
                    .unwrap_or_else(|| SpaceTheme::presets()[0].clone());
                theme_color_for_target(&t, target)
            };
            this.color_picker_hsv = rgb_to_hsv(rgb);
            this.color_hex_input.update(cx, |tf, cx| {
                tf.set_text(format_hex_color(rgb), window, cx);
            });
            cx.notify();
        },
        move |hsv, rgb, this: &mut PagesView, window, cx| {
            let target = this.color_picker_target;
            this.color_picker_hsv = hsv;
            this.color_hex_input.update(cx, |tf, cx| {
                tf.set_text(format_hex_color(rgb), window, cx);
            });
            this.controller.update(cx, |c, cx| {
                c.set_active_space_color(target, rgb, cx);
            });
        },
        cx,
    );

    let width_presets: &[(f32, &str)] = &[(210.0, "Narrow"), (256.0, "Normal"), (310.0, "Wide")];
    let width_btns: Vec<_> = width_presets
        .iter()
        .enumerate()
        .map(|(i, &(w, label))| {
            let active = (sidebar_width - w).abs() < 6.0;
            pill_btn(
                SharedString::from(format!("set-sb-w-{i}")),
                label,
                active,
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| {
                    c.data.sidebar_width = w;
                    c.data.sidebar_collapsed = false;
                    c.save_now();
                    cx.notify();
                });
            }))
        })
        .collect();

    let favorite_icon_size = win.controller.read(cx).data.effective_favorite_icon_size();
    let fav_size_btns: Vec<_> = [(Some(14), 14, "Small"), (None, 18, "Medium"), (Some(24), 24, "Large")]
        .into_iter()
        .map(|(val, px_size, label): (Option<u8>, u8, &str)| {
            pill_btn(
                SharedString::from(format!("set-fav-size-{px_size}")),
                label,
                favorite_icon_size == px_size,
                theme,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.controller
                    .update(cx, |c, cx| c.set_favorite_icon_size(val, cx));
            }))
        })
        .collect();

    let favorites_grid = super::favorites_grid::render(win, theme, cx);

    let topbar_btns: Vec<_> = TopBarItem::ALL
        .iter()
        .enumerate()
        .map(|(i, &item)| {
            let visible = !hidden_items.contains(&item);
            div()
                .id(SharedString::from(format!("set-app-tb-{i}")))
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(6.))
                .rounded_lg()
                .when(visible, |d| {
                    d.bg(hex_rgba(theme.accent, 0.22))
                        .border_1()
                        .border_color(hex_rgba(theme.accent, 0.75))
                        .text_color(hex_rgba(theme.text_primary, 0.98))
                })
                .when(!visible, |d| {
                    d.bg(hex_rgba(theme.frame_bg, 0.65))
                        .border_1()
                        .border_color(hex_rgba(theme.border, 0.45))
                        .text_color(hex_rgba(theme.text_muted, 0.85))
                        .hover(move |s| s.bg(hover_bg))
                })
                .text_xs()
                .child(ctrl_svg(
                    top_bar_icon(item),
                    13.,
                    hex_rgba(if visible { theme.text_primary } else { theme.text_muted }, 0.9),
                ))
                .child(item.label())
                .tactile()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        c.set_top_bar_item_visible(item, !visible, cx);
                    });
                }))
        })
        .collect();

    let android_bottom_bar = win.controller.read(cx).data.android_bottom_address_bar;

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(section_heading(
            "Appearance",
            "Change how Arona looks: layout, colors, icons, the sidebar, and the top bar.",
            theme,
        ))
        .child(super::appearance_ui::render_ui_style_card(win, theme, cx))
        .child(glide("ap-toolbar", super::appearance_ui::render_toolbar_layout_card(win, theme, cx)))
        .child(glide(
            "ap-address",
            section_card(theme)
                .when(!cfg!(target_os = "android"), |d| d.hidden())
                .child(card_title("Address bar", theme))
                .child(toggle_row(
                    "set-android-bottom-bar",
                    "Bottom address bar",
                    "Put address bar at the bottom",
                    android_bottom_bar,
                    theme,
                    move |this, _, _, cx| {
                        this.controller
                            .update(cx, |c, cx| c.set_android_bottom_address_bar(!android_bottom_bar, cx));
                    },
                    cx,
                )),
        ))
        .child(glide(
            "ap-theme",
            section_card(theme)
                .child(card_title("Theme colors", theme))
                .child(choice_group(
                    "Themes",
                    "Pick a look for the Space you're in. \"Custom\" keeps the colors you set yourself.",
                    swatches,
                    theme,
                ))
                .children(rename_row)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(card_title("Custom colors", theme).font_weight(FontWeight::SEMIBOLD))
                                .child(card_note(
                                    "Changing a color saves it to your Custom theme. Pure black (#000000) works too.",
                                    theme,
                                )),
                        )
                        .child(color_picker_el),
                ),
        ))
        .child(glide(
            "ap-space",
            section_card(theme)
                .child(card_title("Space name and icon", theme))
                .child(card_note("Rename the Space you're in, then pick a small icon for it.", theme))
                .child({
                    let space_name_tf = win
                        .settings_inputs
                        .as_ref()
                        .expect("settings_inputs initialized")
                        .space_name
                        .clone();
                    let space_name_save = space_name_tf.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(space_name_tf))
                        .child(
                            pill_btn("set-sp-save-name", "Save name", true, theme).on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let name = space_name_save.read(cx).text().trim().to_owned();
                                    if !name.is_empty()
                                        && let Some(sid) = space_id
                                    {
                                        this.controller.update(cx, |c, cx| {
                                            if let Some(sp) = c.data.spaces.iter_mut().find(|s| s.id == sid) {
                                                sp.name = name;
                                            }
                                            c.save_now();
                                            c.show_toast("Space name saved", cx);
                                        });
                                    }
                                }),
                            ),
                        )
                })
                .child(div().flex().flex_wrap().gap(px(6.)).children(icon_btns))
                .when_some(space_id.filter(|_| spaces_count > 1), |d, sid| {
                    d.child(arrive(
                        setting_row(
                            "Remove this Space",
                            "Deletes this Space and its tabs. At least one Space must remain.",
                            div()
                                .id("set-app-sp-remove")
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
                                .child("Remove Space")
                                .tactile()
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.controller.update(cx, |c, cx| c.delete_space(sid, cx));
                                })),
                            theme,
                        )
                        .pt(px(10.))
                        .border_t_1()
                        .border_color(subtle_white(0.08)),
                        "set-sp-remove-in",
                        Tween::Enter,
                        6.,
                    ))
                }),
        ))
        .child(glide(
            "ap-sidebar",
            section_card(theme)
                .child(card_title("Sidebar", theme))
                .child(setting_row(
                    "Show or hide",
                    "The list of tabs on the left side of the window.",
                    pill_btn(
                        "set-sb-collapse",
                        if sidebar_collapsed { "Show sidebar" } else { "Hide sidebar" },
                        sidebar_collapsed,
                        theme,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| c.toggle_sidebar(cx));
                    })),
                    theme,
                ))
                .child(choice_group(
                    "Width",
                    "How much room the sidebar takes up.",
                    width_btns,
                    theme,
                ))
                .child(choice_group(
                    "Favorite icon size",
                    "How big the favorite site icons and their tiles are.",
                    fav_size_btns,
                    theme,
                ))
                .child(setting_row(
                    "Favorites layout",
                    "Drag icons to arrange them. Click a square to set how many favorites its row holds.",
                    favorites_grid,
                    theme,
                ))
                .child(setting_row(
                    "Folder item counts",
                    "Shows how many items are inside a closed pinned folder.",
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            pill_btn("set-fc-show", "Show", !hide_folder_counts, theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if this.controller.read(cx).data.hide_folder_counts {
                                        this.controller
                                            .update(cx, |c, cx| c.toggle_folder_counts(cx));
                                    }
                                }),
                            ),
                        )
                        .child(
                            pill_btn("set-fc-hide", "Hide", hide_folder_counts, theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if !this.controller.read(cx).data.hide_folder_counts {
                                        this.controller
                                            .update(cx, |c, cx| c.toggle_folder_counts(cx));
                                    }
                                }),
                            ),
                        ),
                    theme,
                )),
        ))
        .child(glide(
            "ap-topbar",
            section_card(theme)
                .child(card_title("Top bar", theme))
                .child(setting_row(
                    "Page frame",
                    "The border around the web page. Without it, resize the window from the top bar or sidebar edge.",
                    div().flex().items_center().gap(px(6.)).children(
                        [("set-frame-show", "Show", false), ("set-frame-hide", "Hide", true)].map(
                            |(id, label, hide)| {
                                pill_btn(id, label, hide_frame == hide, theme).on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.controller.update(cx, |c, cx| {
                                            c.data.hide_frame = hide;
                                            c.save_now();
                                            cx.notify();
                                        });
                                    },
                                ))
                            },
                        ),
                    ),
                    theme,
                ))
                .when(top_bar_shown, |d| {
                    let row = setting_row(
                        "Top bar buttons",
                        "Click a button to show or hide it. Highlighted buttons are shown.",
                        pill_btn("set-app-tb-reset", "Reset", false, theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| c.reset_top_bar_items(cx));
                            }),
                        ),
                        theme,
                    );
                    let btns = div().flex().flex_wrap().gap(px(6.)).children(topbar_btns);
                    d.child(arrive(row, "tb-row", Tween::Enter, 6.))
                        .child(arrive(btns, "tb-btns", Tween::Enter, 6.))
                })
                .when(!top_bar_shown, |d| {
                    let note = card_note(
                        "Top bar buttons can be changed while the top bar is always visible: turn on \"Always show the title bar\" or pick another layout.",
                        theme,
                    );
                    d.child(arrive(note, "tb-note", Tween::Enter, 6.))
                }),
        ))
        .child(glide(
            "ap-icon",
            section_card(theme)
                .when(cfg!(target_os = "android"), |d| d.hidden())
                .child(card_title("App icon", theme))
                .child(card_note(
                    "The Arona icon shown on your window and in the Windows taskbar.",
                    theme,
                ))
                .child(div().flex().flex_wrap().gap(px(8.)).children(browser_icon_btns)),
        ))
        .children(
            super::appearance_ui::render_appearance_extra_cards(win, theme, cx)
                .into_iter()
                .enumerate()
                .map(|(i, card)| glide(("ap-extra", i), card)),
        )
        .into_any_element()
}
