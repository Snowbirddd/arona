//! Settings > Appearance: the favorites grid as the sidebar shows it, to drag icons around in and
//! to set how wide each row is.

use super::*;
use arona_core::favorites::{MAX_PER_ROW, editor_rows, pattern, resize_row};
use arona_core::TabId;

/// A favorite being dragged inside the grid; also draws itself under the pointer.
#[derive(Clone)]
struct DraggedFavorite {
    tab_id: TabId,
    url: String,
    title: String,
    icon: Option<Arc<Image>>,
}

impl DraggedFavorite {
    fn glyph(&self, size: f32) -> impl IntoElement + use<> {
        crate::theme_util::render_site_glyph(self.icon.clone(), &self.url, &self.title, size)
    }
}

impl gpui::Render for DraggedFavorite {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().p(px(6.)).rounded(px(6.)).bg(subtle_white(0.18)).child(self.glyph(18.0))
    }
}

pub(super) fn render(win: &PagesView, theme: &SpaceTheme, cx: &mut Context<PagesView>) -> Div {
    let ctrl = win.controller.read(cx);
    let data = &ctrl.data;
    let automatic = data.favorite_rows.is_empty();
    let favs: Vec<DraggedFavorite> = data
        .favorite_tab_ids()
        .into_iter()
        .filter_map(|id| data.tabs.get(&id))
        .map(|tab| DraggedFavorite {
            tab_id: tab.id,
            url: tab.url.clone(),
            title: tab.display_title().to_owned(),
            icon: ctrl.favicon_for_url(&tab.url),
        })
        .collect();
    // Only Zendia's own layout looks at the width; 16 is its side padding.
    let rows = editor_rows(&data.favorite_rows, favs.len(), tok(|t| t.ui_style), data.sidebar_width - 16.0);
    let accent = hex_rgba(theme.accent, 0.9);

    let mut grid = div().flex().flex_col().gap(px(4.));
    let mut favs = favs.into_iter();
    // One more row than there are, to add to.
    for row in 0..=rows.len() {
        let (slots, tiles) = rows.get(row).copied().unwrap_or((0, 0));
        let mut line = div().flex().items_center().gap(px(4.));
        for col in 0..MAX_PER_ROW {
            let resized = resize_row(&rows, row, col + 1);
            let cell = div()
                .id(("fav-cell", row * MAX_PER_ROW + col))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(30.))
                .rounded(px(6.))
                .border_1()
                .border_color(subtle_white(if col < slots { 0.16 } else { 0.07 }))
                .when(col < slots, |d| d.bg(subtle_white(0.07)))
                .hover(|s| s.bg(subtle_white(0.13)))
                .eased()
                .drag_over::<DraggedFavorite>(move |s, _, _, _| s.border_color(accent))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let resized = resized.clone();
                    this.controller.update(cx, |c, cx| c.set_favorite_rows(resized, cx));
                }));
            let fav = if col < tiles { favs.next() } else { None };
            line = line.child(if let Some(fav) = fav {
                let onto = fav.tab_id;
                cell.child(fav.glyph(16.0))
                    .on_drag(fav, |fav, _, _, cx| cx.new(|_| fav.clone()))
                    .on_drop(cx.listener(move |this, fav: &DraggedFavorite, _, cx| {
                        let id = fav.tab_id;
                        this.controller.update(cx, |c, cx| c.swap_favorites(id, onto, cx));
                    }))
            } else {
                let rows = rows.clone();
                cell.on_drop(cx.listener(move |this, fav: &DraggedFavorite, _, cx| {
                    let id = fav.tab_id;
                    this.controller.update(cx, |c, cx| c.move_favorite_to_row(id, &rows, row, cx));
                }))
            });
        }
        // Only a row without favorites can go: the others would just refill it.
        let removable = row < rows.len() && tiles == 0;
        let mut without = pattern(&rows);
        if removable {
            without.remove(row);
        }
        grid = grid.child(line.child(div().flex_none().size(px(20.)).when(removable, |d| {
            d.child(
                div()
                    .id(("fav-row-del", row))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded(px(5.))
                    .hover(|s| s.bg(subtle_white(0.13)))
                    .eased()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let without = without.clone();
                        this.controller.update(cx, |c, cx| c.set_favorite_rows(without, cx));
                    }))
                    .child(ctrl_svg(Icon::Close, 11., hex_rgba(theme.text_muted, 0.9))),
            )
        })));
    }

    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div().flex().child(pill_btn("set-favrow-auto", "Automatic", automatic, theme).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| c.set_favorite_rows(Vec::new(), cx));
                },
            ))),
        )
        .child(grid)
}
