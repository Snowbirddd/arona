//! The shared motion parts every surface is built from. All timing comes from `arona_motion`
//! tokens; with motion off each part is instant, and none of them asks for a frame while idle.
//!
//! - [`Tactile::tactile`] / [`Tactile::eased`]: press, hover and selection changes ease in place.
//! - [`glide_scope`] + [`glide`]: list items slide to their new place, fade in when added and out
//!   when removed.
//! - [`arrive`]: content that appears fades (and rises) in; inside a scope it also fades out.
//! - [`leave`]: popup windows fade out instead of vanishing.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use arona_motion::Tween;
use gpui::{
    AnimationExt, AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Motion, Pixels, Point, StatefulInteractiveElement, Styled, Window, WindowId, point, px,
};

use crate::theme_util::{tok, tween};

/// Opacity while an element is held down.
const PRESSED: f32 = 0.72;
/// Two moves this close together are someone else's animation (a folder opening, a resize): follow it.
const FOLLOW_WITHIN: Duration = Duration::from_millis(50);

fn duration(t: Tween) -> Duration {
    let (scale, reduced) = tok(|k| (k.duration_scale, k.reduced_motion));
    t.duration(scale, reduced)
}

fn motion(t: Tween) -> Option<Motion> {
    let d = duration(t);
    (!d.is_zero()).then(|| Motion::new(d).with_easing(move |x| t.ease().apply(x)))
}

/// Eased style changes for anything with an id. Call it last, right before `.on_click(...)`: text
/// colour only eases when the element has already set one.
pub trait Tactile: StatefulInteractiveElement + Styled {
    /// Background, border, text colour and opacity changes ease instead of jumping.
    fn eased(mut self) -> Self {
        let Some(m) = motion(Tween::Fade) else { return self };
        // GPUI eases an unset opacity or text colour from fully transparent, which would blink.
        let has_text = self.style().text.color.is_some();
        if self.style().opacity.is_none() {
            self = self.opacity(1.0);
        }
        self.transitions(|t| {
            let t = t.bg(m.clone()).border_color(m.clone()).opacity(m.clone());
            if has_text { t.text_color(m) } else { t }
        })
    }

    /// [`eased`](Self::eased), plus the pointer cursor and press feedback of a clickable.
    fn tactile(self) -> Self {
        self.cursor_pointer().active(|s| s.opacity(PRESSED)).eased()
    }
}

impl<E: StatefulInteractiveElement + Styled> Tactile for E {}

/// Fades `el` in the first time `id` appears, sliding it down by `rise` px meanwhile. Inside a
/// [`glide_scope`] it fades out again when it, or its `id`, goes away.
pub fn arrive<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    t: Tween,
    rise: f32,
) -> AnyElement {
    if duration(t).is_zero() {
        return el.into_any_element();
    }
    let id = id.into();
    let child = el
        .with_animation(id.clone(), tween(t), move |el, d| {
            let el = el.opacity(d.clamp(0.0, 1.0));
            if rise == 0.0 { el } else { el.mt(px((d - 1.0) * rise)) }
        })
        .into_any_element();
    Traced { id, child }.into_any_element()
}

thread_local! {
    /// What the scopes being laid out contain, innermost last.
    static ITEMS: RefCell<Vec<Vec<u64>>> = const { RefCell::new(Vec::new()) };
    static SCOPE: Cell<Option<Scope>> = const { Cell::new(None) };
    static LEAVING: RefCell<Vec<(WindowId, std::time::Instant)>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone, Copy)]
struct Scope {
    origin: Point<Pixels>,
    /// The list was already on screen, so an item without a past is a new one.
    warm: bool,
}

/// Wraps the container of [`glide`] items; positions are measured inside it, without scrolling.
/// Give another list (another Space, say) another id, so its items don't count as new.
/// Doesn't affect layout.
pub fn glide_scope(id: impl Into<ElementId>, child: impl IntoElement) -> impl IntoElement {
    GlideScope { id: id.into(), child: child.into_any_element(), warm: false, items: Vec::new() }
}

/// A list item that slides to its new place when the list changes, and fades in when it is added.
/// `id` must belong to the item (a tab id), not to its place in the list. Doesn't affect layout.
/// Not for `uniform_list` rows: those come and go while scrolling.
pub fn glide<E: Styled + IntoElement + 'static>(id: impl Into<ElementId>, child: E) -> impl IntoElement {
    Glide { id: id.into(), child: Some(child) }
}

struct GlideScope {
    id: ElementId,
    child: AnyElement,
    warm: bool,
    items: Vec<u64>,
}

/// Content whose last picture can fade out once it is gone.
struct Traced {
    id: ElementId,
    child: AnyElement,
}

/// What a scope showed last, and what is still fading out of it.
#[derive(Default)]
struct ScopeState {
    items: Vec<u64>,
    leaving: Vec<Leaving>,
}

struct Leaving {
    key: u64,
    since: Clock,
    /// Share of its opacity it was last drawn with.
    shown: f32,
}

fn key(id: &GlobalElementId) -> u64 {
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};
    let mut h = DefaultHasher::new();
    id.hash(&mut h);
    h.finish()
}

/// Tells the scope being laid out, if any, that `id` is in it.
fn register(id: &GlobalElementId) {
    ITEMS.with_borrow_mut(|scopes| {
        if let Some(items) = scopes.last_mut() {
            items.push(key(id));
        }
    });
}

impl ScopeState {
    /// Draws everything that went away since the last frame, a little fainter each time.
    fn fade_removed(&mut self, items: Vec<u64>, window: &mut Window, now: Clock) {
        let time = duration(Tween::Quick).as_secs_f32();
        if time > 0.0 {
            self.leaving.retain(|l| !items.contains(&l.key));
            let gone: Vec<u64> = self.items.iter().copied().filter(|k| !items.contains(k)).collect();
            // Something inside a removed row fades with that row, not a second time on its own.
            let own = gone.iter().filter(|&&k| !gone.iter().any(|&outer| window.is_marked_inside(k, outer)));
            self.leaving.extend(own.map(|&key| Leaving { key, since: now, shown: 1.0 }));
        } else {
            self.leaving.clear();
        }
        self.items = items;
        self.leaving.retain_mut(|l| {
            let shown = 1.0 - now.saturating_duration_since(l.since).as_secs_f32() / time;
            let fade = (shown / l.shown).min(1.0);
            l.shown = shown;
            shown > 0.0 && window.repaint_faded(l.key, fade)
        });
        if !self.leaving.is_empty() {
            window.request_animation_frame();
        }
    }
}

struct Glide<E> {
    id: ElementId,
    child: Option<E>,
}

type Clock = std::time::Instant;

#[derive(Clone, Copy)]
struct GlideState {
    born: Option<Clock>,
    /// Where the item was drawn, relative to its place, when it last started to slide.
    from: Point<Pixels>,
    started: Option<Clock>,
    place: Option<Point<Pixels>>,
    moved: Option<Clock>,
}

/// Remaining share of a slide or fade started at `since`; 0 once it is over.
fn remaining(since: Option<Clock>, now: Clock, t: Tween) -> f32 {
    let (Some(since), d) = (since, duration(t)) else { return 0.0 };
    let elapsed = now.saturating_duration_since(since);
    if elapsed >= d { 0.0 } else { 1.0 - t.ease().apply(elapsed.as_secs_f32() / d.as_secs_f32()) }
}

impl GlideState {
    fn offset(&self, now: Clock) -> Point<Pixels> {
        let r = remaining(self.started, now, Tween::Settle);
        point(self.from.x * r, self.from.y * r)
    }

    /// Records the item's place and returns where to draw it, relative to that place.
    fn step(&mut self, place: Point<Pixels>, now: Clock) -> Point<Pixels> {
        // Layout rounds to whole pixels, so a list that itself moves shifts its rows by up to one.
        if let Some(old) = self.place.replace(place)
            && ((old.x - place.x).abs() > px(1.0) || (old.y - place.y).abs() > px(1.0))
        {
            let following = self.moved.is_some_and(|m| now.saturating_duration_since(m) < FOLLOW_WITHIN);
            self.moved = Some(now);
            if !following {
                self.from = self.offset(now) + old - place;
                self.started = Some(now);
            }
        }
        self.offset(now)
    }
}

impl IntoElement for GlideScope {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl<E: Styled + IntoElement + 'static> IntoElement for Glide<E> {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for GlideScope {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let id = id.expect("a scope has an id");
        self.warm = window
            .with_element_state(id, |seen: Option<ScopeState>, _| (seen.is_some(), seen.unwrap_or_default()));
        let outer = SCOPE.replace(Some(Scope { origin: Point::default(), warm: self.warm }));
        ITEMS.with_borrow_mut(|s| s.push(Vec::new()));
        let layout = self.child.request_layout(window, cx);
        self.items = ITEMS.with_borrow_mut(|s| s.pop()).unwrap_or_default();
        SCOPE.set(outer);
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let origin = bounds.origin - window.element_offset();
        let outer = SCOPE.replace(Some(Scope { origin, warm: self.warm }));
        self.child.prepaint(window, cx);
        SCOPE.set(outer);
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        // Under the items that stay, so whatever slides into the gap covers it.
        let (items, now) = (std::mem::take(&mut self.items), cx.background_executor().now());
        window.with_element_state(id.expect("a scope has an id"), |state: Option<ScopeState>, window| {
            let mut state = state.unwrap_or_default();
            state.fade_removed(items, window, now);
            ((), state)
        });
        self.child.paint(window, cx);
    }
}

impl IntoElement for Traced {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Traced {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        register(id.expect("traced content has an id"));
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.paint_marked(key(id.expect("traced content has an id")), |window| self.child.paint(window, cx));
    }
}

impl<E: Styled + IntoElement + 'static> Element for Glide<E> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        let now = cx.background_executor().now();
        register(id.expect("an item has an id"));
        let mut child = self.child.take().expect("laid out once");
        let hidden = window.with_element_state(id.expect("an item has an id"), |state: Option<GlideState>, _| {
            let state = state.unwrap_or_else(|| GlideState {
                born: SCOPE.get().filter(|s| s.warm).map(|_| now),
                from: Point::default(),
                started: None,
                place: None,
                moved: None,
            });
            (remaining(state.born, now, Tween::Enter), state)
        });
        if hidden > 0.0 {
            let own = child.style().opacity.unwrap_or(1.0);
            child = child.opacity(own * (1.0 - hidden));
            window.request_animation_frame();
        }
        let mut child = child.into_any_element();
        (child.request_layout(window, cx), child)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        let now = cx.background_executor().now();
        let origin = SCOPE.get().map_or_else(Point::default, |s| s.origin);
        let place = bounds.origin - window.element_offset() - origin;
        let offset = window.with_element_state(id.expect("an item has an id"), |state: Option<GlideState>, _| {
            let mut state = state.expect("made during layout");
            (state.step(place, now), state)
        });
        if offset == Point::default() {
            child.prepaint(window, cx);
        } else {
            window.request_animation_frame();
            window.with_element_offset(offset, |window| child.prepaint(window, cx));
        }
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.paint_marked(key(id.expect("an item has an id")), |window| child.paint(window, cx));
    }
}

/// Closes a popup window with a short fade; it takes no more clicks meanwhile. `gone` runs right
/// before the window is removed. Pass `refocusing` when the caller activates another window now:
/// otherwise a popup that still has the keyboard closes at once, so no key press gets lost.
pub fn leave(
    window: &mut Window,
    cx: &mut App,
    refocusing: bool,
    gone: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let fade = duration(Tween::Quick);
    if fade.is_zero() || (window.is_window_active() && !refocusing) {
        gone(window, cx);
        window.remove_window();
        return;
    }
    let handle = window.window_handle();
    if leaving(handle.window_id()).is_some() {
        return;
    }
    LEAVING.with_borrow_mut(|l| l.push((handle.window_id(), std::time::Instant::now())));
    crate::popup_frame::let_clicks_through(window);
    window.refresh();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(fade).await;
        LEAVING.with_borrow_mut(|l| l.retain(|(id, _)| *id != handle.window_id()));
        let _ = handle.update(cx, |_, window, cx| {
            gone(window, cx);
            window.remove_window();
        });
    })
    .detach();
}

fn leaving(id: WindowId) -> Option<std::time::Instant> {
    LEAVING.with_borrow(|l| l.iter().find(|(w, _)| *w == id).map(|(_, at)| *at))
}

/// Opacity of a window's root while it [`leave`]s; `None` otherwise. Used by `root_type`.
pub(crate) fn leaving_opacity(window: &Window) -> Option<f32> {
    let since = leaving(window.window_handle().window_id())?;
    window.request_animation_frame();
    let d = duration(Tween::Quick).as_secs_f32().max(0.001);
    // Evenly: the usual ease-out is all but invisible after two frames, which looks like a cut.
    Some((1.0 - since.elapsed().as_secs_f32() / d).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, MouseButton, ParentElement, Render, TestApp, div, prelude::*, rgb};
    use std::rc::Rc;

    const ROW: f32 = 20.;

    #[derive(Default)]
    struct List {
        rows: Vec<u64>,
        list: usize,
        drawn: Rc<RefCell<Vec<(u64, f32)>>>,
    }

    impl Render for List {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.drawn.borrow_mut().clear();
            glide_scope(
                ("list", self.list),
                div().flex().flex_col().children(self.rows.iter().map(|&id| {
                    let drawn = self.drawn.clone();
                    glide(
                        ("row", id),
                        div().h(px(ROW)).w(px(50.)).child(
                            gpui::canvas(
                                move |b, _, _| drawn.borrow_mut().push((id, f32::from(b.origin.y))),
                                |_, _, _, _| (),
                            )
                            .size_full(),
                        ),
                    )
                })),
            )
        }
    }

    fn y(drawn: &Rc<RefCell<Vec<(u64, f32)>>>, id: u64) -> f32 {
        drawn.borrow().iter().find(|r| r.0 == id).expect("row drawn").1
    }

    /// Runs the clock in 8 ms frames and returns every frame's position of `id`.
    fn play(app: &mut TestApp, window: &mut gpui::TestAppWindow<List>, id: u64, frames: usize) -> Vec<f32> {
        let drawn = window.read(|l, _| l.drawn.clone());
        (0..frames)
            .map(|_| {
                app.advance_clock(Duration::from_millis(8));
                window.update(|_, _, cx| cx.notify());
                window.draw();
                y(&drawn, id)
            })
            .collect()
    }

    #[test]
    fn rows_slide_to_their_new_place_without_jumping() {
        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| List { rows: vec![1, 2, 3], ..Default::default() });
        window.draw();
        let drawn = window.read(|l, _| l.drawn.clone());
        assert_eq!(y(&drawn, 3), 40.);
        app.advance_clock(Duration::from_secs(1));
        window.update(|l, _, cx| {
            l.rows.remove(0);
            cx.notify();
        });
        window.draw();
        assert_eq!(y(&drawn, 3), 40., "starts where it was");
        let path = play(&mut app, &mut window, 3, 60);
        assert!(path.windows(2).all(|p| p[1] <= p[0]), "one direction: {path:?}");
        assert_eq!(*path.last().unwrap(), 20., "ends in its place");
    }

    /// Random edits at random moments: a row never jumps by more than the slide allows, and always
    /// ends exactly in its place.
    #[test]
    fn interrupted_slides_stay_continuous_and_settle() {
        let mut seed = 7u64;
        let mut rnd = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for _ in 0..40 {
            let mut app = TestApp::new();
            let mut window = app.open_window(|_, _| List { rows: (0..8).collect(), ..Default::default() });
            window.draw();
            let drawn = window.read(|l, _| l.drawn.clone());
            for _ in 0..12 {
                let gap = 60 + rnd(300);
                app.advance_clock(Duration::from_millis(gap));
                window.update(|_, _, cx| cx.notify());
                window.draw();
                let before = drawn.borrow().clone();
                let (a, b) = (rnd(8) as usize, rnd(8) as usize);
                window.update(|l, _, cx| {
                    let row = l.rows.remove(a);
                    l.rows.insert(b, row);
                    cx.notify();
                });
                window.draw();
                for (id, was) in before {
                    let is = y(&drawn, id);
                    assert!(is.is_finite() && (is - was).abs() < 0.01, "row {id} jumped from {was} to {is}");
                }
            }
            play(&mut app, &mut window, 0, 60);
            let rows = window.read(|l, _| l.rows.clone());
            for (i, id) in rows.into_iter().enumerate() {
                assert_eq!(y(&drawn, id), i as f32 * ROW);
            }
        }
    }

    #[test]
    fn another_list_and_motion_off_are_instant() {
        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| List { rows: vec![1, 2], ..Default::default() });
        window.draw();
        let drawn = window.read(|l, _| l.drawn.clone());
        app.advance_clock(Duration::from_secs(1));
        window.update(|l, _, cx| {
            (l.rows, l.list) = (vec![2, 1], 1);
            cx.notify();
        });
        window.draw();
        assert_eq!((y(&drawn, 2), y(&drawn, 1)), (0., 20.), "another list doesn't slide");

        with_motion_off(|| {
            app.advance_clock(Duration::from_secs(1));
            window.update(|l, _, cx| {
                l.rows = vec![1, 2];
                cx.notify();
            });
            window.draw();
            assert_eq!((y(&drawn, 1), y(&drawn, 2)), (0., 20.));
        });
    }

    #[test]
    fn nothing_redraws_once_settled() {
        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| List { rows: vec![1, 2, 3], ..Default::default() });
        window.draw();
        window.update(|l, _, cx| {
            l.rows.swap(0, 2);
            cx.notify();
        });
        window.draw();
        let asked = |window: &mut gpui::TestAppWindow<List>| window.update(|_, w, cx| w.simulate_next_frame(cx));
        assert!(asked(&mut window) > 0, "a slide asks for its next frame");
        play(&mut app, &mut window, 1, 60);
        asked(&mut window);
        window.draw();
        assert_eq!(asked(&mut window), 0, "a settled list asks for nothing");
    }

    fn with_motion_off(f: impl FnOnce()) {
        let on = tok(|t| t.clone());
        let mut off = on.clone();
        off.reduced_motion = true;
        crate::theme_util::set_tokens(off);
        f();
        crate::theme_util::set_tokens(on);
    }

    struct Button {
        clicks: usize,
    }

    impl Render for Button {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("b")
                .size(px(40.))
                .bg(rgb(0x202020))
                .hover(|s| s.bg(rgb(0xffffff)))
                .tactile()
                .on_click(cx.listener(|b, _, _, _| b.clicks += 1))
        }
    }

    #[test]
    fn a_click_counts_while_everything_still_moves() {
        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| Button { clicks: 0 });
        window.draw();
        for i in 1..=5 {
            window.simulate_click(point(px(10.), px(10.)), MouseButton::Left);
            assert_eq!(window.read(|b, _| b.clicks), i, "no animation holds back a click");
        }
    }

    struct Mover {
        top: f32,
    }

    impl Render for Mover {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().pt(px(self.top)).child(
                div().id("m").size(px(40.)).bg(rgb(0x202020)).hover(|s| s.bg(rgb(0xffffff))).tactile(),
            )
        }
    }

    /// Content that moves under a resting mouse gains or loses its highlight, then stands still.
    #[test]
    fn a_resting_mouse_never_keeps_it_redrawing() {
        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| Mover { top: 100. });
        window.draw();
        window.simulate_mouse_move(point(px(10.), px(10.)));
        for top in [0., 100.] {
            window.update(|m, _, cx| {
                m.top = top;
                cx.notify();
            });
            let mut asked = 0;
            for _ in 0..100 {
                app.advance_clock(Duration::from_millis(8));
                let handle: gpui::AnyWindowHandle = window.handle().into();
                asked = app.update(|cx| handle.update(cx, |_, w, cx| w.simulate_next_frame(cx)).unwrap());
            }
            assert_eq!(asked, 0, "still redrawing 0.8 s after moving to {top}");
        }
    }

    struct Swatch {
        /// Resting background, if it has one.
        rest: Option<u32>,
        hover: u32,
    }

    impl Render for Swatch {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let hover = gpui::rgba(self.hover);
            div().id("s").size(px(40.)).when_some(self.rest, |d, c| d.bg(gpui::rgba(c))).hover(move |s| s.bg(hover)).tactile()
        }
    }

    /// Red, green and blue of the window at the swatch when it lies on a surface of brightness `base`.
    fn seen(window: &mut gpui::TestAppWindow<Swatch>, base: f32) -> [f32; 3] {
        window.update(|_, w, _| {
            w.painted_quads().iter().fold([base; 3], |under, q| {
                let Some(c) = q.background.as_solid() else { return under };
                // HSL to RGB: channel offsets 0, 8 and 4 are red, green and blue.
                let (h, s, l) = (c.color.hue.into_positive_degrees() / 30.0, c.color.saturation, c.color.lightness);
                [(0.0, 0), (8.0, 1), (4.0, 2)].map(|(n, i)| {
                    let k: f32 = (n + h) % 12.0;
                    let v = l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
                    under[i] + (v - under[i]) * c.alpha
                })
            })
        })
    }

    /// Every colour on the way into and out of a hover lies between the two ends: no dark or bright flash.
    #[test]
    fn hover_colours_never_flash() {
        let cases = [(None, 0xffffff14, 0.1), (None, 0x00000014, 1.0), (None, 0xe8d8ffff, 1.0), (None, 0x6d5cffff, 0.1), (Some(0x202020ff), 0x6d5cff40, 0.1), (Some(0x1c1e26e6), 0xffffff17, 0.1), (Some(0xf0f0f0e6), 0x00000017, 1.0)];
        for (rest, hover, base) in cases {
            let mut app = TestApp::new();
            let mut window = app.open_window(|_, _| Swatch { rest, hover });
            window.draw();
            let from = seen(&mut window, base);
            let mut path = Vec::new();
            let mut ends = vec![from];
            for x in [10., 200.] {
                window.simulate_mouse_move(point(px(x), px(10.)));
                for _ in 0..40 {
                    app.advance_clock(Duration::from_millis(4));
                    window.update(|_, _, cx| cx.notify());
                    window.draw();
                    path.push(seen(&mut window, base));
                }
                ends.push(*path.last().unwrap());
            }
            assert_ne!(ends[0], ends[1], "the hover shows");
            assert!(rest.is_some() || ends[0] == [base; 3], "no background paints nothing: {:?}", ends[0]);
            for c in &path {
                for i in 0..3 {
                    let (lo, hi) = (ends[0][i].min(ends[1][i]), ends[0][i].max(ends[1][i]));
                    assert!(c[i] > lo - 0.004 && c[i] < hi + 0.004, "{rest:x?} -> {hover:x} on {base}: {c:?} outside {ends:?}");
                }
            }
        }
    }

    /// The trap `eased` works around: without its own opacity a pressed element would start at 0.
    #[test]
    fn pressing_never_blinks() {
        let mut el = div().id("b").tactile();
        assert_eq!(el.style().opacity, Some(1.0));
        let mut el = div().id("b").opacity(0.5).eased();
        assert_eq!(el.style().opacity, Some(0.5));
        with_motion_off(|| assert_eq!(div().id("b").eased().style().opacity, None));
    }

    /// A popup takes no more input and is gone after its fade; `gone` runs exactly once.
    #[test]
    fn a_leaving_window_goes_once() {
        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| Button { clicks: 0 });
        window.draw();
        let gone = Rc::new(Cell::new(0));
        for _ in 0..2 {
            let gone = gone.clone();
            window.update(|_, w, cx| leave(w, cx, true, move |_, _| gone.set(gone.get() + 1)));
        }
        assert_eq!((app.windows().len(), gone.get()), (1, 0), "still fading");
        app.advance_clock(Duration::from_millis(200));
        app.run_until_parked();
        assert_eq!((app.windows().len(), gone.get()), (0, 1));
    }

    struct Notes {
        rows: Vec<u64>,
        note: bool,
    }

    impl Render for Notes {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let note = self.note.then(|| arrive(div().h(px(7.)).w(px(50.)).bg(rgb(0xffffff)), "note", Tween::Enter, 0.));
            let rows = self.rows.iter().map(|&id| {
                let badge = arrive(div().size(px(3.)).bg(rgb(0xffffff)), "badge", Tween::Enter, 0.);
                glide(("row", id), div().h(px(20.)).w(px(50.)).bg(rgb(0xffffff)).child(badge))
            });
            glide_scope("notes", div().flex().flex_col().children(rows).children(note))
        }
    }

    /// Opacities of everything drawn with this height.
    fn alphas(window: &mut gpui::TestAppWindow<Notes>, height: f32) -> Vec<f32> {
        window.update(|_, w, _| {
            let scale = w.scale_factor();
            let quads = w.painted_quads();
            let of_height = quads.iter().filter(|q| (q.bounds.size.height.as_f32() / scale - height).abs() < 0.1);
            of_height.filter_map(|q| q.background.as_solid()).map(|c| c.alpha).collect()
        })
    }

    /// Removed rows and notes fade evenly from their last look to nothing, once, and then stop.
    #[test]
    fn removed_things_fade_out() {
        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| Notes { rows: vec![1, 2], note: true });
        let frame = |app: &mut TestApp, window: &mut gpui::TestAppWindow<Notes>| {
            app.advance_clock(Duration::from_millis(17));
            let handle: gpui::AnyWindowHandle = window.handle().into();
            let asked = app.update(|cx| handle.update(cx, |_, w, cx| w.simulate_next_frame(cx)).unwrap());
            window.draw();
            asked
        };
        window.draw();
        (0..40).for_each(|_| _ = frame(&mut app, &mut window));
        assert_eq!((alphas(&mut window, 20.), alphas(&mut window, 7.)), (vec![1., 1.], vec![1.]));
        window.update(|n, _, cx| {
            (n.rows, n.note) = (vec![2], false);
            cx.notify();
        });
        window.draw();
        let (mut row, mut note) = (1.0, 1.0);
        for _ in 0..9 {
            frame(&mut app, &mut window);
            let (rows, notes, badges) = (alphas(&mut window, 20.), alphas(&mut window, 7.), alphas(&mut window, 3.));
            assert_eq!((rows.len(), notes.len(), badges.len()), (2, 1, 2), "each once: {rows:?} {notes:?} {badges:?}");
            let now = rows.iter().copied().fold(1.0, f32::min);
            assert!(now < row && row - now < 0.15 && notes[0] < note, "{row} -> {now}, {note} -> {notes:?}");
            (row, note) = (now, notes[0]);
        }
        (0..4).for_each(|_| _ = frame(&mut app, &mut window));
        assert_eq!((alphas(&mut window, 20.), alphas(&mut window, 7.)), (vec![1.], vec![]));
        (0..30).for_each(|_| _ = frame(&mut app, &mut window));
        assert_eq!(frame(&mut app, &mut window), 0, "nothing left to draw");
    }

    struct Scroller;

    impl Render for Scroller {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().id("s").size(px(100.)).overflow_y_scroll().child(div().h(px(1000.)).w(px(10.)).bg(rgb(0xffffff)))
        }
    }

    /// A wheel step is spread over several frames, ends where it always did, turns back at once and
    /// stops at the end of the list. With motion off it is immediate.
    #[test]
    fn the_mouse_wheel_glides() {
        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| Scroller);
        crate::theme_util::set_tokens(tok(|t| t.clone()));
        window.draw();
        let top = |window: &mut gpui::TestAppWindow<Scroller>| {
            window.update(|_, w, _| f32::from(w.painted_quads()[0].bounds.origin.y.as_f32()) / w.scale_factor())
        };
        let wheel = |window: &mut gpui::TestAppWindow<Scroller>, lines: f32| {
            window.simulate_event(gpui::ScrollWheelEvent {
                position: point(px(50.), px(50.)),
                delta: gpui::ScrollDelta::Lines(point(0., lines)),
                ..Default::default()
            });
        };
        let play = |app: &mut TestApp, window: &mut gpui::TestAppWindow<Scroller>, n: usize| -> Vec<f32> {
            (0..n)
                .map(|_| {
                    app.advance_clock(Duration::from_millis(8));
                    let handle: gpui::AnyWindowHandle = window.handle().into();
                    app.update(|cx| handle.update(cx, |_, w, cx| w.simulate_next_frame(cx)).unwrap());
                    window.draw();
                    top(window)
                })
                .collect()
        };
        wheel(&mut window, -5.);
        let path = play(&mut app, &mut window, 60);
        let end = *path.last().unwrap();
        assert!(end < -50., "it scrolls: {end}");
        assert!(path.windows(2).all(|p| p[1] <= p[0]), "one way: {path:?}");
        assert!(path.iter().filter(|y| **y > end + 1.).count() > 8, "over several frames: {path:?}");

        wheel(&mut window, -5.);
        let on = play(&mut app, &mut window, 3)[2];
        wheel(&mut window, 1.);
        assert!(play(&mut app, &mut window, 2)[1] > on, "turns back at once");

        wheel(&mut window, 100.);
        assert_eq!(*play(&mut app, &mut window, 120).last().unwrap(), 0., "stops at the top");
        with_motion_off(|| {
            wheel(&mut window, -5.);
            window.draw();
            assert!((top(&mut window) - end).abs() < 0.5, "at once");
        });
    }

    /// Clickable or hoverable elements that must not ease, and why.
    const EXEMPT: &[(&str, &str)] = &[
        ("overlays.rs", "(id)"), // the dimmed backdrop behind a panel, not a button
        ("tabs.rs", "sb-scroll-tabs"), // the list itself, for double click on empty space
    ];

    /// Every element built with `div()` that reacts to clicks or hover goes through the shared part.
    #[test]
    fn everything_clickable_or_hoverable_eases() {
        let mut bad = Vec::new();
        let mut checked = 0;
        for c in ["arona_ui_kit", "arona_state", "arona_pages", "arona_ui"] {
            let mut dirs = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(c).join("src")];
            while let Some(dir) = dirs.pop() {
                for path in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
                    if path.is_dir() {
                        dirs.push(path);
                        continue;
                    }
                    let src = std::fs::read_to_string(&path).unwrap();
                    let code = src.split("#[cfg(test)]").next().unwrap();
                    for (at, _) in code.match_indices("div()") {
                        let calls = chain(&code[at + 5..]);
                        let has = |names: &[&str]| calls.iter().any(|(n, _)| names.contains(n));
                        if !has(&["on_click", "hover", "cursor_pointer"]) {
                            continue;
                        }
                        checked += 1;
                        let id = calls.iter().find(|(n, _)| *n == "id").map_or("", |(_, args)| args);
                        let name = path.file_name().unwrap().to_string_lossy();
                        if !has(&["tactile", "eased", "with_spring"])
                            && !EXEMPT.iter().any(|(f, part)| *f == name && id.contains(part))
                        {
                            bad.push(format!("{}:{} {id}", path.display(), code[..at].matches('\n').count() + 1));
                        }
                    }
                }
            }
        }
        assert!(checked > 60, "the scan still finds elements: {checked}");
        assert!(bad.is_empty(), "call .tactile() or .eased():\n{}", bad.join("\n"));
    }

    /// The method calls chained at the start of `s`, with their arguments.
    fn chain(s: &str) -> Vec<(&str, &str)> {
        let (b, mut i, mut calls) = (s.as_bytes(), 0, Vec::new());
        loop {
            loop {
                while i < b.len() && b[i].is_ascii_whitespace() {
                    i += 1;
                }
                if !s[i..].starts_with("//") {
                    break;
                }
                i += s[i..].find('\n').unwrap_or(s.len() - i);
            }
            if b.get(i) != Some(&b'.') {
                return calls;
            }
            let name = i + 1;
            let Some(open) = s[name..].find('(').map(|o| name + o) else { return calls };
            let (mut depth, mut j) = (0, open);
            loop {
                match b[j] {
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth -= 1,
                    b'"' => {
                        j += 1;
                        while b[j] != b'"' {
                            j += if b[j] == b'\\' { 2 } else { 1 };
                        }
                    }
                    b'\'' if b[j + 1] != b'\\' && b.get(j + 2) == Some(&b'\'') => j += 2,
                    b'/' if b[j + 1] == b'/' => j += s[j..].find('\n').unwrap(),
                    _ => {}
                }
                j += 1;
                if depth == 0 {
                    break;
                }
            }
            calls.push((s[name..open].split("::").next().unwrap().trim(), &s[open..j]));
            i = j;
        }
    }
}
