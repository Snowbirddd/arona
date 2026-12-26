//! Press-and-hold confirmation for actions that delete everything.

use arona_core::TabId;
use arona_motion::timing::HOLD_CONFIRM;
use gpui::{
    AnimationExt, Context, Div, InteractiveElement, MouseButton, MouseMoveEvent, ParentElement,
    Stateful, Styled, canvas, div, prelude::*, px, relative,
};

use crate::PagesView;
use crate::state::{BrowserController, SettingsSection};
use crate::theme_util::{hex_rgba, hold_fill};

const DANGER: u32 = 0xF87171;

/// A button being held down right now.
#[derive(Clone, Copy)]
pub struct Hold {
    id: &'static str,
    seq: u64,
    place: (Option<TabId>, SettingsSection),
}

impl PagesView {
    fn hold_place(&self, cx: &Context<Self>) -> (Option<TabId>, SettingsSection) {
        let c = self.controller.read(cx);
        (c.data.active_tab_id(), c.settings_section)
    }

    fn start_hold(
        &mut self,
        id: &'static str,
        action: fn(&mut BrowserController, &mut Context<BrowserController>),
        cx: &mut Context<Self>,
    ) {
        self.hold_seq += 1;
        let hold = Hold { id, seq: self.hold_seq, place: self.hold_place(cx) };
        self.hold = Some(hold);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOLD_CONFIRM).await;
            let _ = this.update(cx, |this, cx| {
                if this.hold.is_none_or(|h| h.seq != hold.seq) {
                    return;
                }
                this.hold = None;
                cx.notify();
                // The page may have been left with a shortcut meanwhile; then nobody sees the button.
                if this.hold_place(cx) == hold.place {
                    this.controller.update(cx, action);
                }
            });
        })
        .detach();
    }

    fn cancel_hold(&mut self, cx: &mut Context<Self>) {
        if self.hold.take().is_some() {
            cx.notify();
        }
    }
}

/// Turns `btn` into a red button that runs `action` once it was held for [`HOLD_CONFIRM`]. Letting go
/// or moving off it cancels. The time never follows the animation speed, as it is the safety check.
pub(crate) fn hold_btn(
    btn: Stateful<Div>,
    id: &'static str,
    win: &PagesView,
    action: fn(&mut BrowserController, &mut Context<BrowserController>),
    cx: &mut Context<PagesView>,
) -> Stateful<Div> {
    let held = win.hold.filter(|h| h.id == id);
    let view = cx.entity().downgrade();
    btn.relative()
        .overflow_hidden()
        .text_color(hex_rgba(DANGER, 1.0))
        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.start_hold(id, action, cx)))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                if this.hold.is_some() {
                    this.cancel_hold(cx);
                    this.controller.update(cx, |c, cx| c.show_toast("Keep holding to delete", cx));
                }
            }),
        )
        .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.cancel_hold(cx)))
        .when_some(held, |d, hold| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .h_full()
                    .bg(hex_rgba(DANGER, 0.32))
                    .with_animation(("hold-fill", hold.seq), hold_fill(), |el, t| {
                        el.w(relative(t))
                    }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        window.on_mouse_event(move |ev: &MouseMoveEvent, _, _, cx| {
                            if ev.pressed_button != Some(MouseButton::Left) || !bounds.contains(&ev.position) {
                                let _ = view.update(cx, |this, cx| this.cancel_hold(cx));
                            }
                        });
                    },
                )
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .size_full(),
            )
        })
}
