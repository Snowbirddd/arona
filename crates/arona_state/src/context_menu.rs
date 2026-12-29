//! Floating right-click context menu popup (`WindowKind::PopUp`) rendered above WebView2.

use arona_ui_kit::motion::{Tactile as _, arrive, leave};
use crate::theme_util::ts;
use crate::theme_util::spx;
use std::time::{Duration, Instant};

use arona_core::{FolderId, SpaceId, TabId, TopBarItem};
use uuid::Uuid;
use gpui::{
    AnyWindowHandle, App, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, KeyDownEvent, MouseButton, ParentElement, Pixels, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::*, px,
};

use crate::state::BrowserController;
use crate::theme_util::{Icon, ctrl_svg, hairline, hex_rgba, orbit_menu_surface, subtle_white};

/// Actions triggered by right-clicking tabs, favorites, folders, or top bar icons.
#[derive(Debug, Clone)]
pub enum ContextMenuAction {
    SwitchTab(TabId),
    PinTab(TabId, Option<FolderId>),
    UnpinTab(TabId),
    ResetPinnedOrigin(TabId),
    AddFavorite(TabId),
    DemoteFavorite(TabId),
    MoveFavoriteToPinned(TabId),
    OpenInSplit(TabId),
    OpenInPeek(String),
    CopyUrl(String),
    /// Android share sheet for a URL (as-is / with tracking params stripped).
    ShareUrl(String),
    ShareCleanUrl(String),
    ReloadTab(TabId),
    ToggleMuteTab(TabId),
    TogglePictureInPicture(TabId),
    TogglePopOutTab(TabId),
    CloseTab(TabId),
    CloseAndUnpinTab(TabId),
    PinActiveTabToFolder(FolderId),
    ToggleFolder(SpaceId, FolderId),
    ToggleFolderCounts,
    DeleteFolder(SpaceId, FolderId),
    NewSubfolder(SpaceId, FolderId),
    RenameFolder(SpaceId, FolderId),
    RenameTab(TabId),
    DuplicateTab(TabId),
    CloseOtherTabs(TabId),
    CloseTabsBelow(TabId),
    CloseTabsAbove(TabId),
    ReopenClosedTab,
    NewFolderWithTabs(Vec<TabId>),
    CloseTabs(Vec<TabId>),
    SetTabsPinned(Vec<TabId>, bool),
    MoveTabsToSpace(Vec<TabId>, SpaceId),
    RenameSpace(SpaceId),
    NewFolder(SpaceId),
    OpenSpaceTheme(SpaceId),
    DeleteSpace(SpaceId),
    NewSpace,
    RemoveTopBarItem(TopBarItem),
    ShowTopBarItem(TopBarItem),
    ToggleTopBar,
    OpenTopBarSettings,
    OpenExtensionPopup(String),
    OpenExtensionOptions(String),
    OpenExtensionsSettings,
    AutofillEntry(TabId, Uuid),
    OpenPasswordVault,
    MoveTabToSpace(TabId, SpaceId),
    RefreshLiveFolder(FolderId),
    RemoveLiveFolderFeed(FolderId),
    OpenLiveFoldersSettings,
    PageOpenUrl(TabId, String, bool),
    PageOpenUrlInSplit(String),
    PageSaveUrl(TabId, String),
    PageSaveImageAsPng(TabId, String),
    PageCopyImage(TabId, String),
    PageGoBack(TabId),
    PageGoForward(TabId),
    PageToggleReaderMode,
    PageCaptureScreenshot,
    PageSearchSelection(String),
    PageInspectAt(TabId, i32, i32),
    CefMenuCommand(u64, i32),
}

/// One clickable row inside a [`ContextMenuWindow`].
#[derive(Debug, Clone)]
pub struct ContextMenuItem {
    pub icon: Icon,
    pub label: String,
    pub destructive: bool,
    pub separator_before: bool,
    pub action: ContextMenuAction,
}

impl ContextMenuItem {
    pub fn new(icon: Icon, label: impl Into<String>, action: ContextMenuAction) -> Self {
        Self {
            icon,
            label: label.into(),
            destructive: false,
            separator_before: false,
            action,
        }
    }

    pub fn with_separator(mut self) -> Self {
        self.separator_before = true;
        self
    }

    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
}

/// Builds the context menu shown when right-clicking a top-bar icon or the top-bar spacer.
pub fn build_top_bar_item_menu(item: Option<TopBarItem>) -> Vec<ContextMenuItem> {
    let mut items = Vec::new();
    if let Some(it) = item {
        items.push(
            ContextMenuItem::new(
                Icon::Close,
                format!("Remove \"{}\" from Top Bar", it.label()),
                ContextMenuAction::RemoveTopBarItem(it),
            )
            .destructive(),
        );
    }
    items.push(
        ContextMenuItem::new(Icon::Minus, "Hide Top Titlebar", ContextMenuAction::ToggleTopBar)
            .with_separator(),
    );
    items.push(ContextMenuItem::new(
        Icon::Settings,
        "Customize Top Bar / Settings...",
        ContextMenuAction::OpenTopBarSettings,
    ));
    items
}

/// Builds the account picker popup shown when clicking the top-bar key button or pressing `Ctrl+Shift+L` with multiple matches.
pub fn build_autofill_menu(tab_id: TabId, entries: &[(Uuid, String, String)]) -> Vec<ContextMenuItem> {
    let mut items: Vec<ContextMenuItem> = entries
        .iter()
        .map(|(id, username, host)| {
            let user_label = if username.trim().is_empty() {
                "(no username)"
            } else {
                username.trim()
            };
            ContextMenuItem::new(
                Icon::Key,
                format!("{user_label}  ·  {host}"),
                ContextMenuAction::AutofillEntry(tab_id, *id),
            )
        })
        .collect();
    items.push(
        ContextMenuItem::new(
            Icon::Settings,
            "Manage Saved Passwords...",
            ContextMenuAction::OpenPasswordVault,
        )
        .with_separator(),
    );
    items
}

/// Builds the context menu shown when right-clicking a Space pill in the sidebar dock.
pub fn build_space_context_menu(
    space_id: SpaceId,
    space_name: &str,
    can_delete: bool,
) -> Vec<ContextMenuItem> {
    let mut items = vec![
        ContextMenuItem::new(
            Icon::Contrast,
            "Customize Space Theme & Icon",
            ContextMenuAction::OpenSpaceTheme(space_id),
        ),
        ContextMenuItem::new(Icon::Pencil, "Rename Space", ContextMenuAction::RenameSpace(space_id)),
        ContextMenuItem::new(Icon::Folder, "New Folder", ContextMenuAction::NewFolder(space_id)),
        ContextMenuItem::new(Icon::Plus, "New Space", ContextMenuAction::NewSpace).with_separator(),
    ];
    if can_delete {
        items.push(
            ContextMenuItem::new(
                Icon::Close,
                format!("Remove Space \"{space_name}\""),
                ContextMenuAction::DeleteSpace(space_id),
            )
            .with_separator()
            .destructive(),
        );
    }
    items
}

/// Builds the Extensions menu from `(runtime_id, name, has_popup, has_options)` tuples.
pub fn build_extensions_menu(entries: &[(String, String, bool, bool)]) -> Vec<ContextMenuItem> {
    let mut items: Vec<ContextMenuItem> = entries
        .iter()
        .map(|(runtime_id, name, has_popup, has_options)| {
            let action = if *has_popup {
                ContextMenuAction::OpenExtensionPopup(runtime_id.clone())
            } else if *has_options {
                ContextMenuAction::OpenExtensionOptions(runtime_id.clone())
            } else {
                ContextMenuAction::OpenExtensionsSettings
            };
            let label = if !*has_popup && *has_options {
                format!("{name} (Options)")
            } else {
                name.clone()
            };
            ContextMenuItem::new(Icon::Extensions, label, action)
        })
        .collect();
    let mut manage = ContextMenuItem::new(
        Icon::Settings,
        "Manage Extensions...",
        ContextMenuAction::OpenExtensionsSettings,
    );
    if !entries.is_empty() {
        manage = manage.with_separator();
    }
    items.push(manage);
    items
}

/// Builds context menu items for moving `tab_id` to any other Space in `spaces`.
pub fn build_tab_move_to_space_items(
    tab_id: TabId,
    current_space_id: SpaceId,
    spaces: &[(SpaceId, String)],
) -> Vec<ContextMenuItem> {
    let mut items = Vec::new();
    for (space_id, name) in spaces {
        if *space_id == current_space_id {
            continue;
        }
        let mut item = ContextMenuItem::new(
            Icon::Forward,
            format!("Move to Space \"{name}\""),
            ContextMenuAction::MoveTabToSpace(tab_id, *space_id),
        );
        if items.is_empty() {
            item = item.with_separator();
        }
        items.push(item);
    }
    items
}

fn push_section_item(
    items: &mut Vec<ContextMenuItem>,
    section_started: &mut bool,
    mut item: ContextMenuItem,
) {
    if !*section_started && !items.is_empty() {
        item = item.with_separator();
    }
    *section_started = true;
    items.push(item);
}

fn is_http_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Builds the context menu shown when right-clicking inside a web page.
pub fn build_page_context_menu(info: &arona_engine::PageContextMenuInfo) -> Vec<ContextMenuItem> {
    let mut items = Vec::new();

    let link_url = info.link_url.trim();
    if !link_url.is_empty() {
        let mut started = false;
        let link_items = [
            (
                Icon::External,
                "Open Link in New Tab",
                ContextMenuAction::PageOpenUrl(info.tab_id, link_url.to_owned(), true),
            ),
            (
                Icon::Plus,
                "Open Link in Background Tab",
                ContextMenuAction::PageOpenUrl(info.tab_id, link_url.to_owned(), false),
            ),
            (
                Icon::Split,
                "Open Link in Split View",
                ContextMenuAction::PageOpenUrlInSplit(link_url.to_owned()),
            ),
            (
                Icon::Eye,
                "Open Link in Peek",
                ContextMenuAction::OpenInPeek(link_url.to_owned()),
            ),
            (
                Icon::Link,
                "Copy Link Address",
                ContextMenuAction::CopyUrl(link_url.to_owned()),
            ),
            (
                Icon::External,
                "Share Link",
                ContextMenuAction::ShareUrl(link_url.to_owned()),
            ),
        ];
        // Page-controlled URL: only http(s) may be opened; anything else can only be copied.
        let web = is_http_url(link_url);
        for (icon, label, action) in link_items
            .into_iter()
            .filter(|(_, _, a)| web || matches!(a, ContextMenuAction::CopyUrl(_)))
            .filter(|(_, _, a)| cfg!(target_os = "android") || !matches!(a, ContextMenuAction::ShareUrl(_)))
        {
            push_section_item(
                &mut items,
                &mut started,
                ContextMenuItem::new(icon, label, action),
            );
        }
    }

    let image_url = info.image_url.trim();
    if !image_url.is_empty() {
        let mut started = false;
        let image_items = [
            (
                Icon::External,
                "Open Image in New Tab",
                ContextMenuAction::PageOpenUrl(info.tab_id, image_url.to_owned(), true),
            ),
            (
                Icon::Download,
                "Save Image As...",
                ContextMenuAction::PageSaveUrl(info.tab_id, image_url.to_owned()),
            ),
            (
                Icon::Image,
                "Save Image as PNG",
                ContextMenuAction::PageSaveImageAsPng(info.tab_id, image_url.to_owned()),
            ),
            (
                Icon::Copy,
                "Copy Image",
                ContextMenuAction::PageCopyImage(info.tab_id, image_url.to_owned()),
            ),
            (
                Icon::Link,
                "Copy Image Address",
                ContextMenuAction::CopyUrl(image_url.to_owned()),
            ),
        ];
        let web = is_http_url(image_url);
        for (icon, label, action) in image_items
            .into_iter()
            .filter(|(_, _, a)| web || matches!(a, ContextMenuAction::CopyUrl(_)))
        {
            push_section_item(
                &mut items,
                &mut started,
                ContextMenuItem::new(icon, label, action),
            );
        }
    }

    if !info.misspelled_word.is_empty() {
        let mut started = false;
        let spell_cmd = arona_engine::page_menu_cmd::SPELLCHECK_SUGGESTION_0;
        for (i, word) in info.spelling_suggestions.iter().enumerate() {
            push_section_item(
                &mut items,
                &mut started,
                ContextMenuItem::new(
                    Icon::Check,
                    word.clone(),
                    ContextMenuAction::CefMenuCommand(info.request_id, spell_cmd + i as i32),
                ),
            );
        }
        push_section_item(
            &mut items,
            &mut started,
            ContextMenuItem::new(
                Icon::Plus,
                format!("Add \"{}\" to Dictionary", info.misspelled_word),
                ContextMenuAction::CefMenuCommand(
                    info.request_id,
                    arona_engine::page_menu_cmd::ADD_TO_DICTIONARY,
                ),
            ),
        );
    }

    if info.is_editable {
        let mut started = false;
        let edit_cmds = [
            (info.can_undo, Icon::RotateCcw, "Undo", arona_engine::page_menu_cmd::UNDO),
            (info.can_redo, Icon::RotateCw, "Redo", arona_engine::page_menu_cmd::REDO),
            (info.can_cut, Icon::Scissors, "Cut", arona_engine::page_menu_cmd::CUT),
            (info.can_copy, Icon::Copy, "Copy", arona_engine::page_menu_cmd::COPY),
            (info.can_paste, Icon::Clipboard, "Paste", arona_engine::page_menu_cmd::PASTE),
            (info.can_delete, Icon::Close, "Delete", arona_engine::page_menu_cmd::DELETE),
            (
                info.can_select_all,
                Icon::Maximize,
                "Select All",
                arona_engine::page_menu_cmd::SELECT_ALL,
            ),
        ];
        for (enabled, icon, label, cmd_id) in edit_cmds {
            if enabled {
                push_section_item(
                    &mut items,
                    &mut started,
                    ContextMenuItem::new(
                        icon,
                        label,
                        ContextMenuAction::CefMenuCommand(info.request_id, cmd_id),
                    ),
                );
            }
        }
    }

    if !info.is_editable && !info.selection_text.trim().is_empty() {
        let mut started = false;
        push_section_item(
            &mut items,
            &mut started,
            ContextMenuItem::new(
                Icon::Copy,
                "Copy",
                ContextMenuAction::CopyUrl(info.selection_text.clone()),
            ),
        );
        let compact: String = info
            .selection_text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let mut preview: String = compact.chars().take(28).collect();
        if compact.chars().count() > 28 {
            preview.push('…');
        }
        push_section_item(
            &mut items,
            &mut started,
            ContextMenuItem::new(
                Icon::Search,
                format!("Search Web for \"{preview}\""),
                ContextMenuAction::PageSearchSelection(info.selection_text.clone()),
            ),
        );
    }

    let mut nav_started = false;
    if info.can_go_back {
        push_section_item(
            &mut items,
            &mut nav_started,
            ContextMenuItem::new(Icon::Back, "Back", ContextMenuAction::PageGoBack(info.tab_id)),
        );
    }
    if info.can_go_forward {
        push_section_item(
            &mut items,
            &mut nav_started,
            ContextMenuItem::new(Icon::Forward, "Forward", ContextMenuAction::PageGoForward(info.tab_id)),
        );
    }
    push_section_item(
        &mut items,
        &mut nav_started,
        ContextMenuItem::new(Icon::Reload, "Reload", ContextMenuAction::ReloadTab(info.tab_id)),
    );

    if cfg!(target_os = "android") && is_http_url(&info.page_url) {
        items.push(ContextMenuItem::new(
            Icon::External,
            "Share Page",
            ContextMenuAction::ShareUrl(info.page_url.clone()),
        ));
    }
    if !info.page_url.is_empty() {
        items.push(
            ContextMenuItem::new(
                Icon::Link,
                "Copy Page URL",
                ContextMenuAction::CopyUrl(info.page_url.clone()),
            )
            .with_separator(),
        );
    }
    let reader_item = ContextMenuItem::new(
        Icon::Reader,
        "Toggle Reader Mode",
        ContextMenuAction::PageToggleReaderMode,
    );
    items.push(if info.page_url.is_empty() {
        reader_item.with_separator()
    } else {
        reader_item
    });
    items.push(ContextMenuItem::new(
        Icon::Camera,
        "Capture Screenshot",
        ContextMenuAction::PageCaptureScreenshot,
    ));
    if info.page_url.starts_with("http://") || info.page_url.starts_with("https://") {
        items.push(ContextMenuItem::new(
            Icon::Download,
            "Save Page As...",
            ContextMenuAction::PageSaveUrl(info.tab_id, info.page_url.clone()),
        ));
    }
    if info.page_url.starts_with("http://") || info.page_url.starts_with("https://") {
        items.push(ContextMenuItem::new(
            Icon::Code,
            "View Page Source",
            ContextMenuAction::PageOpenUrl(
                info.tab_id,
                format!("view-source:{}", info.page_url),
                true,
            ),
        ));
    }
    items.push(ContextMenuItem::new(
        Icon::Code,
        "Inspect Element",
        ContextMenuAction::PageInspectAt(info.tab_id, info.browser_x, info.browser_y),
    ));

    items
}

pub const MENU_OUTER_PAD: f32 = 10.0;
const MENU_INNER_PAD: f32 = 6.0;
const MENU_BORDER: f32 = 1.0;
const MENU_ROW_H: f32 = 32.0;
const MENU_ROW_GAP: f32 = 2.0;
const MENU_SEP_H: f32 = 9.0;
const MENU_WIDTH: f32 = 264.0;

/// Computes popup window `(width, height)` in logical pixels for a slice of menu items.
pub fn menu_dimensions(items: &[ContextMenuItem]) -> (f32, f32) {
    let seps = items
        .iter()
        .enumerate()
        .filter(|(idx, item)| item.separator_before && *idx > 0)
        .count();
    let total_children = items.len() + seps;
    let content_h = items.len() as f32 * MENU_ROW_H
        + seps as f32 * MENU_SEP_H
        + total_children.saturating_sub(1) as f32 * MENU_ROW_GAP;
    let chrome_h = (MENU_OUTER_PAD + MENU_INNER_PAD + MENU_BORDER) * 2.0 + 2.0;
    let h = (chrome_h + content_h).clamp(72.0, 440.0);
    (MENU_WIDTH * ts(), h * ts())
}

/// Top of a menu window that belongs to an input: just under it, or just above it when the screen
/// has no room below.
pub fn menu_y_at_field(
    top: Pixels,
    field_h: Pixels,
    menu_h: Pixels,
    display: Option<Bounds<Pixels>>,
) -> Pixels {
    // The window is `MENU_OUTER_PAD` bigger than the visible menu on every side.
    let reach = px(MENU_OUTER_PAD - 4.0);
    let below = top + field_h - reach;
    let above = top - menu_h + reach;
    match display {
        Some(d) if below + menu_h > d.bottom() && above >= d.top() => above,
        _ => below,
    }
}

/// How long a login menu must be left alone before a login can be picked. The page decides when and
/// where the menu opens, so it can put it under a pointer that is already clicking.
const LOGIN_PICK_GRACE: Duration = Duration::from_millis(500);

/// Whether a pick at `now` counts. One that comes too early starts the wait again, so a series of
/// quick clicks never gets through.
fn login_pick_allowed(armed_at: &mut Instant, now: Instant) -> bool {
    let ok = now.duration_since(*armed_at) >= LOGIN_PICK_GRACE;
    if !ok {
        *armed_at = now;
    }
    ok
}

/// Floating popup menu window layered cleanly above native WebView2 child HWNDs.
pub struct ContextMenuWindow {
    controller: Entity<BrowserController>,
    items: Vec<ContextMenuItem>,
    selected: Option<usize>,
    scroll_handle: ScrollHandle,
    focus_handle: FocusHandle,
    opened_at: Instant,
    /// Start of the current [`LOGIN_PICK_GRACE`] wait.
    armed_at: Instant,
    /// The Peek or pop-out window this menu belongs to; None is the main window.
    owner: Option<AnyWindowHandle>,
    was_active: bool,
    closing: bool,
    /// Rendered inside the main window (Android) instead of its own `WindowKind::PopUp`.
    inline_mode: bool,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ContextMenuWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ContextMenuWindow {
    pub fn new(
        controller: Entity<BrowserController>,
        items: Vec<ContextMenuItem>,
        owner: Option<AnyWindowHandle>,
        inline_mode: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        if !inline_mode {
            window.activate();
        }
        window.focus(&focus_handle, cx);

        let mut subscriptions = Vec::new();
        if !inline_mode {
            subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.was_active = true;
                } else if this.was_active || this.opened_at.elapsed() > arona_motion::timing::ACTIVATION_GRACE {
                    this.close(false, window, cx);
                }
            }));
        }

        Self {
            controller,
            items,
            selected: None,
            scroll_handle: ScrollHandle::new(),
            focus_handle,
            opened_at: Instant::now(),
            armed_at: Instant::now(),
            owner,
            was_active: window.is_window_active(),
            closing: false,
            inline_mode,
            _subscriptions: subscriptions,
        }
    }

    fn run_item(&mut self, action: ContextMenuAction, window: &mut Window, cx: &mut Context<Self>) {
        let is_login = matches!(action, ContextMenuAction::AutofillEntry(..));
        if self.closing || (is_login && !login_pick_allowed(&mut self.armed_at, Instant::now())) {
            return;
        }
        if !is_login {
            // Other actions can open something in the main window, so that one comes forward.
            self.owner = None;
        }
        let opens_popup = matches!(action, ContextMenuAction::OpenInPeek(_));
        self.controller
            .update(cx, |ctrl, cx| ctrl.execute_context_menu_action(action, cx));
        self.close(!opens_popup, window, cx);
    }

    fn close(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        if self.inline_mode {
            self.controller.update(cx, |ctrl, cx| ctrl.dismiss_inline_overlay(cx));
            return;
        }
        let my_handle = window.window_handle();
        let owner = self.owner;
        let back_to = self.controller.update(cx, |ctrl, _| {
            if ctrl.context_menu_window == Some(my_handle) {
                ctrl.context_menu_window = None;
                ctrl.dismiss_pending_page_context_menu();
            }
            owner.or(ctrl.main_window_handle)
        });
        leave(window, cx, refocus && back_to.is_some(), |_, _| {});
        if refocus && let Some(h) = back_to {
            cx.spawn(async move |_, cx| {
                let _ = cx.update(|cx| {
                    let _ = h.update(cx, |_, win, _| win.activate());
                });
            })
            .detach();
        }
    }
}

impl Render for ContextMenuWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = arona_core::appearance::active_theme(&self.controller.read(cx).data);

        let mut list = Vec::new();
        for (idx, item) in self.items.iter().enumerate() {
            let action = item.action.clone();
            let destructive = item.destructive;
            let is_selected = self.selected == Some(idx);
            let hover_bg = if destructive {
                hex_rgba(0xef4444, 0.22)
            } else {
                subtle_white(0.09)
            };
            let text_col = if destructive {
                hex_rgba(0xfca5a5, 1.0)
            } else {
                hex_rgba(theme.text_primary, 0.96)
            };
            let icon_col = if destructive {
                hex_rgba(0xf87171, 1.0)
            } else {
                hex_rgba(theme.accent, 0.95)
            };

            let row = div()
                .id(SharedString::from(format!("ctx-item-{idx}")))
                .flex()
                .items_center()
                .gap(px(10.))
                .h(spx(MENU_ROW_H))
                .px(px(10.))
                .rounded_lg()
                .when(is_selected, |d| d.bg(hover_bg))
                .hover(move |s| s.bg(hover_bg))
                .text_xs()
                .text_color(text_col)
                .child(
                    div()
                        .w(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(ctrl_svg(item.icon, 14., icon_col)),
                )
                .child(div().flex_1().truncate().child(SharedString::from(item.label.clone())))
                .tactile()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.run_item(action.clone(), window, cx);
                }));

            if item.separator_before && idx > 0 {
                list.push(
                    div()
                        .py(px(4.))
                        .px(px(8.))
                        .child(hairline(theme.border))
                        .into_any_element(),
                );
            }
            list.push(row.into_any_element());
        }

        crate::theme_util::root_type(div(), window)
            .id("context-menu-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.closing {
                    return;
                }
                let len = this.items.len();
                let child_index = |items: &[ContextMenuItem], target: usize| {
                    target
                        + items[..target]
                            .iter()
                            .enumerate()
                            .filter(|(i, it)| it.separator_before && *i > 0)
                            .count()
                };
                match ev.keystroke.key.as_str() {
                    "escape" => {
                        this.close(true, window, cx);
                        cx.stop_propagation();
                    }
                    "down" if len > 0 => {
                        let next = match this.selected {
                            Some(i) => (i + 1) % len,
                            None => 0,
                        };
                        this.selected = Some(next);
                        this.scroll_handle.scroll_to_item(child_index(&this.items, next));
                        cx.notify();
                        cx.stop_propagation();
                    }
                    "up" if len > 0 => {
                        let prev = match this.selected {
                            Some(0) | None => len - 1,
                            Some(i) => i - 1,
                        };
                        this.selected = Some(prev);
                        this.scroll_handle.scroll_to_item(child_index(&this.items, prev));
                        cx.notify();
                        cx.stop_propagation();
                    }
                    "enter" => {
                        if let Some(idx) = this.selected
                            && let Some(item) = this.items.get(idx).cloned()
                        {
                            this.run_item(item.action, window, cx);
                            cx.stop_propagation();
                        }
                    }
                    _ => {}
                }
            }))
            .size_full()
            .p(px(MENU_OUTER_PAD))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close(true, window, cx)),
            )
            .child(arrive(
                orbit_menu_surface(
                    div()
                        .flex()
                        .flex_col()
                        .size_full()
                        .rounded(px(12.))
                        .p(px(MENU_INNER_PAD)),
                    theme.sidebar_bg,
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("ctx-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(MENU_ROW_GAP))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll_handle)
                        .children(list),
                ),
                "ctx-menu-enter",
                arona_motion::Tween::Pop,
                6.0,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_clicks_never_pick_a_login() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut armed = t0;
        for ms in [100, 500, 900, 1300] {
            assert!(!login_pick_allowed(&mut armed, at(ms)));
        }
        assert!(login_pick_allowed(&mut armed, at(1800)));
    }

    #[test]
    fn login_menu_sits_under_its_field_or_above_it() {
        let screen = Some(Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(1920.), px(1080.))));
        let y = |top: f32| f32::from(menu_y_at_field(px(top), px(40.), px(200.), screen));
        // Visible menu = window without its padding.
        assert_eq!(y(300.) + MENU_OUTER_PAD, 344.0);
        assert_eq!(y(950.) + 200.0 - MENU_OUTER_PAD, 946.0);
    }

    #[test]
    fn page_context_menu_image_png_and_copy_only_for_http() {
        let tid = TabId::new();
        let make_info = |image_url: &str| arona_engine::PageContextMenuInfo {
            request_id: 1,
            tab_id: tid,
            client_x_px: 0,
            client_y_px: 0,
            browser_x: 0,
            browser_y: 0,
            can_go_back: false,
            can_go_forward: false,
            link_url: String::new(),
            image_url: image_url.to_owned(),
            page_url: "https://example.com".to_owned(),
            selection_text: String::new(),
            is_editable: false,
            can_undo: false,
            can_redo: false,
            can_cut: false,
            can_copy: false,
            can_paste: false,
            can_delete: false,
            can_select_all: false,
            misspelled_word: String::new(),
            spelling_suggestions: Vec::new(),
        };

        let http_items = build_page_context_menu(&make_info("https://example.com/pic.webp"));
        assert!(http_items.iter().any(|i| matches!(
            &i.action,
            ContextMenuAction::PageSaveImageAsPng(t, u) if *t == tid && u == "https://example.com/pic.webp"
        )));
        assert!(http_items.iter().any(|i| matches!(
            &i.action,
            ContextMenuAction::PageCopyImage(t, u) if *t == tid && u == "https://example.com/pic.webp"
        )));

        let data_items = build_page_context_menu(&make_info("data:image/png;base64,AAAA"));
        assert!(!data_items.iter().any(|i| matches!(
            i.action,
            ContextMenuAction::PageSaveImageAsPng(_, _) | ContextMenuAction::PageCopyImage(_, _)
        )));
    }
}
