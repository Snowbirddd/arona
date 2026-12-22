//! Reusable pure-GPUI single-line and multi-line text input field.

use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Hsla, InspectorElementId, InteractiveElement, IntoElement, KeyDownEvent,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad,
    ParentElement, Pixels, Point, Render, ScrollHandle, ShapedLine, SharedString, Style, Styled, Subscription,
    TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, div, point, prelude::*, px,
    relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme_util::{hex_rgba, lighten_rgb, spx};

/// Events emitted by [`TextField`] so parents can react without polling.
#[derive(Debug, Clone)]
pub enum TextFieldEvent {
    Changed(String),
    Submit(String),
    SubmitSplit(String),
    SubmitPeek(String),
    Cancel,
    MoveUp,
    MoveDown,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Whitespace,
    Punct,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else if ch.is_whitespace() {
        CharClass::Whitespace
    } else {
        CharClass::Punct
    }
}

fn sanitize_text(raw: &str, multiline: bool) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len());
    for ch in normalized.chars() {
        if ch == '\n' {
            if multiline {
                out.push('\n');
            } else {
                out.push(' ');
            }
        } else if ch == '\t' {
            if multiline {
                out.push_str("    ");
            } else {
                out.push(' ');
            }
        } else if !ch.is_control() {
            out.push(ch);
        }
    }
    out
}

fn line_byte_ranges(content: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for (idx, b) in content.bytes().enumerate() {
        if b == b'\n' {
            ranges.push(start..idx);
            start = idx + 1;
        }
    }
    ranges.push(start..content.len());
    ranges
}

struct ShapedTextLine {
    byte_range: Range<usize>,
    shaped: ShapedLine,
}

struct ShapeCacheKey {
    content: String,
    marked_range: Option<Range<usize>>,
    font_size: Pixels,
    text_rgb: u32,
    muted_rgb: u32,
    placeholder: String,
}

/// Focused text editor widget supporting single-line and multiline editing directly in GPUI.
pub struct TextField {
    focus_handle: FocusHandle,
    placeholder: String,
    multiline: bool,
    borderless: bool,
    compact: bool,
    content: String,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    is_selecting: bool,
    /// Vertical scroll of multiline fields, which keep a fixed height.
    scroll_y: ScrollHandle,
    /// Caret offset the view last scrolled to; a change scrolls it into view.
    followed_caret: usize,
    scroll_offset_x: Pixels,
    preferred_x: Option<Pixels>,
    last_lines: Option<Arc<Vec<ShapedTextLine>>>,
    last_bounds: Option<Bounds<Pixels>>,
    last_line_height: Pixels,
    last_scroll_offset_x: Pixels,
    shape_cache: Option<ShapeCacheKey>,
    bg_rgb: u32,
    border_rgb: u32,
    accent_rgb: u32,
    text_rgb: u32,
    muted_rgb: u32,
    _blur_subscription: Subscription,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextField {
    pub fn new(
        placeholder: impl Into<String>,
        multiline: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let blur_subscription = cx.on_blur(&focus_handle, window, |this, _window, cx| {
            this.is_selecting = false;
            this.marked_range = None;
            this.preferred_x = None;
            cx.notify();
        });

        Self {
            focus_handle,
            placeholder: placeholder.into(),
            multiline,
            borderless: false,
            compact: false,
            content: String::new(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            is_selecting: false,
            scroll_y: ScrollHandle::new(),
            followed_caret: 0,
            scroll_offset_x: Pixels::ZERO,
            preferred_x: None,
            last_lines: None,
            last_bounds: None,
            last_line_height: Pixels::ZERO,
            last_scroll_offset_x: Pixels::ZERO,
            shape_cache: None,
            bg_rgb: 0x16192c,
            border_rgb: 0x2c345c,
            accent_rgb: 0x6c8cff,
            text_rgb: 0xf1f5ff,
            muted_rgb: 0x94a3c8,
            _blur_subscription: blur_subscription,
        }
    }

    pub fn borderless(mut self) -> Self {
        self.borderless = true;
        self
    }

    /// Drops (or restores) the field's own border/background so a parent can style it.
    pub fn set_borderless(&mut self, borderless: bool) {
        self.borderless = borderless;
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn with_colors(
        mut self,
        bg_rgb: u32,
        border_rgb: u32,
        accent_rgb: u32,
        text_rgb: u32,
        muted_rgb: u32,
    ) -> Self {
        self.bg_rgb = bg_rgb;
        self.border_rgb = border_rgb;
        self.accent_rgb = accent_rgb;
        self.text_rgb = text_rgb;
        self.muted_rgb = muted_rgb;
        self
    }

    pub fn set_colors(
        &mut self,
        bg_rgb: u32,
        border_rgb: u32,
        accent_rgb: u32,
        text_rgb: u32,
        muted_rgb: u32,
        cx: &mut Context<Self>,
    ) {
        if self.bg_rgb == bg_rgb
            && self.border_rgb == border_rgb
            && self.accent_rgb == accent_rgb
            && self.text_rgb == text_rgb
            && self.muted_rgb == muted_rgb
        {
            return;
        }
        self.bg_rgb = bg_rgb;
        self.border_rgb = border_rgb;
        self.accent_rgb = accent_rgb;
        self.text_rgb = text_rgb;
        self.muted_rgb = muted_rgb;
        cx.notify();
    }

    fn cached_lines(&self) -> &[ShapedTextLine] {
        self.last_lines.as_deref().map_or(&[], Vec::as_slice)
    }

    fn has_shaped_content(&self) -> bool {
        self.shape_cache
            .as_ref()
            .is_some_and(|key| key.content == self.content)
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn set_text(
        &mut self,
        next: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = sanitize_text(&next.into(), self.multiline);
        let len = value.len();
        self.content = value;
        self.selected_range = len..len;
        self.selection_reversed = false;
        self.marked_range = None;
        self.scroll_offset_x = Pixels::ZERO;
        self.scroll_y.set_offset(point(px(0.), px(0.)));
        self.followed_caret = self.cursor_offset();
        self.preferred_x = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    pub fn select_all_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        self.marked_range = None;
        self.preferred_x = None;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn snap_offset(&self, offset: usize) -> usize {
        let mut idx = offset.min(self.content.len());
        while idx > 0 && !self.content.is_char_boundary(idx) {
            idx -= 1;
        }
        idx
    }

    fn clamp_range(&self, range: Range<usize>) -> Range<usize> {
        let start = self.snap_offset(range.start);
        let end = self.snap_offset(range.end);
        start.min(end)..start.max(end)
    }

    /// Scrolls a multiline field just far enough to show the caret's line,
    /// only when the caret moved, so wheel scrolling is left alone.
    fn scroll_caret_into_view(&mut self) {
        let caret = self.cursor_offset();
        let view = self.scroll_y.bounds().size.height;
        if caret == self.followed_caret || view <= px(0.) {
            return;
        }
        self.followed_caret = caret;
        let row = self.content[..caret].matches('\n').count();
        let top = self.last_line_height * row as f32;
        let bottom = top + self.last_line_height;
        let mut offset = self.scroll_y.offset();
        if top < -offset.y {
            offset.y = -top;
        } else if bottom > view - offset.y {
            offset.y = view - bottom;
        }
        self.scroll_y.set_offset(offset);
    }

    fn move_to_internal(
        &mut self,
        offset: usize,
        clear_preferred_x: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.snap_offset(offset);
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        if clear_preferred_x {
            self.preferred_x = None;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.move_to_internal(offset, true, window, cx);
    }

    fn select_to_internal(
        &mut self,
        offset: usize,
        clear_preferred_x: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.snap_offset(offset);
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        if clear_preferred_x {
            self.preferred_x = None;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.select_to_internal(offset, true, window, cx);
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        let offset = self.snap_offset(offset);
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let offset = self.snap_offset(offset);
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    fn previous_word_boundary(&self, offset: usize) -> usize {
        let offset = self.snap_offset(offset);
        if offset == 0 {
            return 0;
        }
        let mut iter = self.content[..offset].char_indices().rev().peekable();
        if let Some(&(idx, '\n')) = iter.peek() {
            return idx;
        }
        while let Some(&(_, ch)) = iter.peek() {
            if ch.is_whitespace() && ch != '\n' {
                iter.next();
            } else {
                break;
            }
        }
        let Some(&(first_idx, first_ch)) = iter.peek() else {
            return 0;
        };
        if first_ch == '\n' {
            return first_idx + 1;
        }
        let target_class = char_class(first_ch);
        let mut boundary = first_idx;
        for (idx, ch) in iter {
            if ch == '\n' || char_class(ch) != target_class {
                break;
            }
            boundary = idx;
        }
        boundary
    }

    fn next_word_boundary(&self, offset: usize) -> usize {
        let offset = self.snap_offset(offset);
        let len = self.content.len();
        if offset >= len {
            return len;
        }
        let mut iter = self.content[offset..].char_indices().peekable();
        let Some(&(rel_idx, first_ch)) = iter.peek() else {
            return len;
        };
        if first_ch == '\n' {
            return offset + rel_idx + 1;
        }
        let first_class = char_class(first_ch);
        let mut boundary = offset;
        if first_class != CharClass::Whitespace {
            for (idx, ch) in iter.by_ref() {
                if ch == '\n' || char_class(ch) != first_class {
                    boundary = offset + idx;
                    break;
                }
                boundary = offset + idx + ch.len_utf8();
            }
            if boundary >= len {
                return len;
            }
        }
        for (idx, ch) in self.content[boundary..].char_indices() {
            if ch == '\n' || !ch.is_whitespace() {
                return boundary + idx;
            }
        }
        len
    }

    fn word_range_at(&self, offset: usize) -> Range<usize> {
        if self.content.is_empty() {
            return 0..0;
        }
        let mut idx = self.snap_offset(offset);
        if idx >= self.content.len() || self.content[idx..].starts_with('\n') {
            if idx == 0 {
                return 0..0;
            }
            idx = self.previous_boundary(idx);
        }
        let Some(ch) = self.content[idx..].chars().next() else {
            return 0..0;
        };
        if ch == '\n' {
            return idx..idx;
        }
        let cls = char_class(ch);
        let mut start = idx;
        for (prev_idx, prev_ch) in self.content[..idx].char_indices().rev() {
            if prev_ch == '\n' || char_class(prev_ch) != cls {
                break;
            }
            start = prev_idx;
        }
        let mut end = idx + ch.len_utf8();
        for (rel_idx, next_ch) in self.content[end..].char_indices() {
            if next_ch == '\n' || char_class(next_ch) != cls {
                break;
            }
            end = end + rel_idx + next_ch.len_utf8();
        }
        start..end
    }

    fn line_range_at(&self, offset: usize) -> (usize, Range<usize>) {
        let offset = self.snap_offset(offset);
        let ranges = line_byte_ranges(&self.content);
        for (idx, range) in ranges.iter().enumerate() {
            if range.start <= offset && offset <= range.end {
                return (idx, range.clone());
            }
        }
        let last_idx = ranges.len().saturating_sub(1);
        let last_range = ranges.into_iter().last().unwrap_or(0..0);
        (last_idx, last_range)
    }

    fn move_vertical(&mut self, delta: isize, select: bool, window: &Window, cx: &mut Context<Self>) {
        let cursor = self.cursor_offset();
        let ranges = line_byte_ranges(&self.content);
        if ranges.is_empty() {
            return;
        }

        let (line_idx, cur_range) = self.line_range_at(cursor);
        let has_shaped = self.has_shaped_content();
        let cached = self.last_lines.as_deref().map_or(&[][..], Vec::as_slice);
        let has_matching_layout = has_shaped && cached.len() == ranges.len();

        let target_x = if let Some(px_x) = self.preferred_x {
            px_x
        } else if has_matching_layout {
            let local = cursor.saturating_sub(cur_range.start);
            let x = line_x_for_index(&cached[line_idx].shaped, local);
            self.preferred_x = Some(x);
            x
        } else {
            let col_chars = self.content[cur_range.start..cursor].chars().count();
            let approx = px(col_chars as f32 * 7.5);
            self.preferred_x = Some(approx);
            approx
        };

        let target = if delta < 0 {
            if line_idx == 0 {
                0
            } else {
                let prev_idx = line_idx - 1;
                if has_matching_layout {
                    let line = &cached[prev_idx];
                    line.byte_range.start + line_closest_index_for_x(&line.shaped, target_x)
                } else {
                    let prev_range = &ranges[prev_idx];
                    let cur_col = self.content[cur_range.start..cursor].chars().count();
                    let rel = self.content[prev_range.clone()]
                        .char_indices()
                        .nth(cur_col)
                        .map(|(i, _)| i)
                        .unwrap_or(prev_range.end - prev_range.start);
                    prev_range.start + rel
                }
            }
        } else if line_idx + 1 >= ranges.len() {
            self.content.len()
        } else {
            let next_idx = line_idx + 1;
            if has_matching_layout {
                let line = &cached[next_idx];
                line.byte_range.start + line_closest_index_for_x(&line.shaped, target_x)
            } else {
                let next_range = &ranges[next_idx];
                let cur_col = self.content[cur_range.start..cursor].chars().count();
                let rel = self.content[next_range.clone()]
                    .char_indices()
                    .nth(cur_col)
                    .map(|(i, _)| i)
                    .unwrap_or(next_range.end - next_range.start);
                next_range.start + rel
            }
        };

        if select {
            self.select_to_internal(target, false, window, cx);
        } else {
            self.move_to_internal(target, false, window, cx);
        }
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let offset = self.snap_offset(offset);
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        let start = self.offset_from_utf16(range_utf16.start);
        let end = self.offset_from_utf16(range_utf16.end);
        start.min(end)..start.max(end)
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let Some(bounds) = self.last_bounds.as_ref() else {
            return 0;
        };
        let cached = self.cached_lines();
        if cached.is_empty() || !self.has_shaped_content() {
            return 0;
        }

        let line_idx = if !self.multiline {
            0
        } else if position.y <= bounds.top() {
            0
        } else {
            let line_h = if self.last_line_height > Pixels::ZERO {
                self.last_line_height
            } else {
                px(20.)
            };
            let rel_y = (position.y - bounds.top()).as_f32();
            ((rel_y / line_h.as_f32()).floor().max(0.0) as usize).min(cached.len() - 1)
        };

        let line = &cached[line_idx];
        let local_x = position.x - bounds.left() + self.last_scroll_offset_x;
        let local_idx = line_closest_index_for_x(&line.shaped, local_x);
        (line.byte_range.start + local_idx).min(self.content.len())
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::win_util::reclaim_win32_focus(window);
        window.focus(&self.focus_handle, cx);
        window.request_virtual_keyboard();

        let offset = self.index_for_mouse_position(event.position);
        if event.click_count >= 3 {
            self.is_selecting = false;
            if self.multiline {
                let (_, line_range) = self.line_range_at(offset);
                self.selected_range = line_range;
                self.selection_reversed = false;
                self.preferred_x = None;
                window.notify_text_selection_changed(&self.focus_handle);
                cx.notify();
            } else {
                self.select_all_text(window, cx);
            }
        } else if event.click_count == 2 {
            self.is_selecting = false;
            self.selected_range = self.word_range_at(offset);
            self.selection_reversed = false;
            self.preferred_x = None;
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        } else {
            self.is_selecting = true;
            if event.modifiers.shift {
                self.select_to(offset, window, cx);
            } else {
                self.move_to(offset, window, cx);
            }
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            let offset = self.index_for_mouse_position(event.position);
            self.select_to(offset, window, cx);
        }
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.to_ascii_lowercase();
        let m = ev.keystroke.modifiers;
        let ctrl_or_cmd = m.secondary();

        match key.as_str() {
            "escape" => {
                cx.emit(TextFieldEvent::Cancel);
                cx.stop_propagation();
            }
            "enter" => {
                if !self.multiline {
                    if m.alt && !m.control && !m.platform {
                        cx.emit(TextFieldEvent::SubmitPeek(self.content.clone()));
                        cx.stop_propagation();
                    } else if m.shift && !m.control && !m.alt && !m.platform {
                        cx.emit(TextFieldEvent::SubmitSplit(self.content.clone()));
                        cx.stop_propagation();
                    } else if !m.control && !m.alt && !m.shift && !m.platform {
                        cx.emit(TextFieldEvent::Submit(self.content.clone()));
                        cx.stop_propagation();
                    }
                } else if m.control && !m.alt && !m.platform {
                    cx.emit(TextFieldEvent::Submit(self.content.clone()));
                    cx.stop_propagation();
                } else if m.shift && !m.control && !m.alt && !m.platform {
                    cx.emit(TextFieldEvent::SubmitSplit(self.content.clone()));
                    cx.stop_propagation();
                } else if !m.control && !m.alt && !m.shift && !m.platform {
                    self.replace_text_in_range(None, "\n", window, cx);
                    cx.stop_propagation();
                }
            }
            "backspace" if !m.alt && !m.shift && !m.platform => {
                self.preferred_x = None;
                if !self.selected_range.is_empty() {
                    self.replace_text_in_range(None, "", window, cx);
                } else {
                    let cursor = self.cursor_offset();
                    let target = if m.control {
                        self.previous_word_boundary(cursor)
                    } else {
                        self.previous_boundary(cursor)
                    };
                    if target < cursor {
                        self.selected_range = target..cursor;
                        self.selection_reversed = false;
                        self.replace_text_in_range(None, "", window, cx);
                    }
                }
                cx.stop_propagation();
            }
            "delete" if !m.alt && !m.shift && !m.platform => {
                self.preferred_x = None;
                if !self.selected_range.is_empty() {
                    self.replace_text_in_range(None, "", window, cx);
                } else {
                    let cursor = self.cursor_offset();
                    let target = if m.control {
                        self.next_word_boundary(cursor)
                    } else {
                        self.next_boundary(cursor)
                    };
                    if target > cursor {
                        self.selected_range = cursor..target;
                        self.selection_reversed = false;
                        self.replace_text_in_range(None, "", window, cx);
                    }
                }
                cx.stop_propagation();
            }
            "left" if !m.alt && !m.platform => {
                if m.shift {
                    let cursor = self.cursor_offset();
                    let target = if m.control {
                        self.previous_word_boundary(cursor)
                    } else {
                        self.previous_boundary(cursor)
                    };
                    self.select_to(target, window, cx);
                } else if !m.control && !self.selected_range.is_empty() {
                    self.move_to(self.selected_range.start, window, cx);
                } else {
                    let cursor = self.cursor_offset();
                    let target = if m.control {
                        self.previous_word_boundary(cursor)
                    } else {
                        self.previous_boundary(cursor)
                    };
                    self.move_to(target, window, cx);
                }
                cx.stop_propagation();
            }
            "right" if !m.alt && !m.platform => {
                if m.shift {
                    let cursor = self.cursor_offset();
                    let target = if m.control {
                        self.next_word_boundary(cursor)
                    } else {
                        self.next_boundary(cursor)
                    };
                    self.select_to(target, window, cx);
                } else if !m.control && !self.selected_range.is_empty() {
                    self.move_to(self.selected_range.end, window, cx);
                } else {
                    let cursor = self.cursor_offset();
                    let target = if m.control {
                        self.next_word_boundary(cursor)
                    } else {
                        self.next_boundary(cursor)
                    };
                    self.move_to(target, window, cx);
                }
                cx.stop_propagation();
            }
            "home" if !m.alt && !m.platform => {
                let target = if self.multiline && !m.control {
                    let (_, line_range) = self.line_range_at(self.cursor_offset());
                    line_range.start
                } else {
                    0
                };
                if m.shift {
                    self.select_to(target, window, cx);
                } else {
                    self.move_to(target, window, cx);
                }
                cx.stop_propagation();
            }
            "end" if !m.alt && !m.platform => {
                let target = if self.multiline && !m.control {
                    let (_, line_range) = self.line_range_at(self.cursor_offset());
                    line_range.end
                } else {
                    self.content.len()
                };
                if m.shift {
                    self.select_to(target, window, cx);
                } else {
                    self.move_to(target, window, cx);
                }
                cx.stop_propagation();
            }
            "up" if !m.control && !m.alt && !m.platform => {
                if !self.multiline {
                    if !m.shift {
                        cx.emit(TextFieldEvent::MoveUp);
                        cx.stop_propagation();
                    }
                } else {
                    self.move_vertical(-1, m.shift, window, cx);
                    cx.stop_propagation();
                }
            }
            "down" if !m.control && !m.alt && !m.platform => {
                if !self.multiline {
                    if !m.shift {
                        cx.emit(TextFieldEvent::MoveDown);
                        cx.stop_propagation();
                    }
                } else {
                    self.move_vertical(1, m.shift, window, cx);
                    cx.stop_propagation();
                }
            }
            "a" if ctrl_or_cmd && !m.alt && !m.shift => {
                self.select_all_text(window, cx);
                cx.stop_propagation();
            }
            "c" if ctrl_or_cmd && !m.alt && !m.shift => {
                if !self.selected_range.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.content[self.selected_range.clone()].to_string(),
                    ));
                }
                cx.stop_propagation();
            }
            "x" if ctrl_or_cmd && !m.alt && !m.shift => {
                if !self.selected_range.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.content[self.selected_range.clone()].to_string(),
                    ));
                    self.replace_text_in_range(None, "", window, cx);
                }
                cx.stop_propagation();
            }
            "v" if ctrl_or_cmd && !m.alt && !m.shift => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.replace_text_in_range(None, &text, window, cx);
                }
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        self.preferred_x = None;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let range = self.clamp_range(range);

        let sanitized = sanitize_text(new_text, self.multiline);
        let had_marked = self.marked_range.take().is_some();

        if range.is_empty() && sanitized.is_empty() {
            if had_marked {
                window.notify_text_input_changed(&self.focus_handle);
                cx.notify();
            }
            return;
        }

        let mut next = String::with_capacity(
            self.content.len() - (range.end - range.start) + sanitized.len(),
        );
        next.push_str(&self.content[..range.start]);
        next.push_str(&sanitized);
        next.push_str(&self.content[range.end..]);

        let changed = next != self.content;
        self.content = next;
        let cursor = range.start + sanitized.len();
        self.selected_range = cursor..cursor;
        self.selection_reversed = false;
        self.preferred_x = None;

        window.notify_text_input_changed(&self.focus_handle);
        if changed {
            cx.emit(TextFieldEvent::Changed(self.content.clone()));
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let range = self.clamp_range(range);

        let sanitized = sanitize_text(new_text, self.multiline);
        let mut next = String::with_capacity(
            self.content.len() - (range.end - range.start) + sanitized.len(),
        );
        next.push_str(&self.content[..range.start]);
        next.push_str(&sanitized);
        next.push_str(&self.content[range.end..]);

        let changed = next != self.content;
        self.content = next;
        if !sanitized.is_empty() {
            self.marked_range = Some(range.start..range.start + sanitized.len());
        } else {
            self.marked_range = None;
        }

        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_len_utf16 = sanitized.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                let s = selected.start.min(inserted_len_utf16);
                let e = selected.end.min(inserted_len_utf16);
                let (s, e) = (s.min(e), s.max(e));
                self.range_from_utf16(&(insertion_start_utf16 + s..insertion_start_utf16 + e))
            })
            .unwrap_or_else(|| range.start + sanitized.len()..range.start + sanitized.len());
        self.selection_reversed = false;
        self.preferred_x = None;

        window.notify_text_input_changed(&self.focus_handle);
        if changed {
            cx.emit(TextFieldEvent::Changed(self.content.clone()));
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let cached = self.cached_lines();
        if !self.has_shaped_content() || cached.is_empty() {
            return None;
        }
        let line_h = if self.last_line_height > Pixels::ZERO {
            self.last_line_height
        } else {
            window.line_height()
        };
        let range = self.range_from_utf16(&range_utf16);
        if self.content.is_empty() {
            return Some(Bounds::new(bounds.origin, size(Pixels::ZERO, line_h)));
        }

        let (line_idx, line) = cached
            .iter()
            .enumerate()
            .find(|(_, line)| {
                line.byte_range.start <= range.start && range.start <= line.byte_range.end
            })
            .unwrap_or_else(|| (cached.len() - 1, &cached[cached.len() - 1]));

        let local_start = range.start.saturating_sub(line.byte_range.start);
        let local_end = range
            .end
            .min(line.byte_range.end)
            .saturating_sub(line.byte_range.start);
        let x0 = bounds.left() - self.last_scroll_offset_x + line_x_for_index(&line.shaped, local_start);
        let x1 = bounds.left() - self.last_scroll_offset_x + line_x_for_index(&line.shaped, local_end);
        let y0 = bounds.top() + line_h * line_idx;
        Some(Bounds::from_corners(point(x0, y0), point(x1, y0 + line_h)))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        let cached = self.cached_lines();
        if !self.has_shaped_content() || cached.is_empty() {
            return Vec::new();
        }
        let line_h = if self.last_line_height > Pixels::ZERO {
            self.last_line_height
        } else {
            window.line_height()
        };
        let range = self.range_from_utf16(&range_utf16);
        if self.content.is_empty() || range.is_empty() {
            return self
                .bounds_for_range(range_utf16, bounds, window, cx)
                .into_iter()
                .collect();
        }

        let mut rects = Vec::new();
        for (idx, line) in cached.iter().enumerate() {
            let line_start = line.byte_range.start;
            let line_end = line.byte_range.end;
            if range.end <= line_start || range.start > line_end {
                continue;
            }
            if range.start == line_end && range.end == line_end {
                continue;
            }
            let local_s = range.start.saturating_sub(line_start).min(line_end - line_start);
            let local_e = range.end.saturating_sub(line_start).min(line_end - line_start);
            let x0 = bounds.left() - self.last_scroll_offset_x + line_x_for_index(&line.shaped, local_s);
            let mut x1 =
                bounds.left() - self.last_scroll_offset_x + line_x_for_index(&line.shaped, local_e);
            if range.end > line_end {
                x1 += px(6.);
            }
            let y0 = bounds.top() + line_h * idx;
            rects.push(Bounds::from_corners(point(x0, y0), point(x1, y0 + line_h)));
        }
        rects
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        bounds.localize(&point)?;
        if !self.has_shaped_content() || self.cached_lines().is_empty() {
            return None;
        }
        if self.content.is_empty() {
            return Some(0);
        }
        let utf8_index = self.index_for_mouse_position(point);
        Some(self.offset_to_utf16(utf8_index))
    }
}

fn build_line_runs(
    line_len: usize,
    base_run: TextRun,
    line_byte_range: &Range<usize>,
    marked_range: Option<&Range<usize>>,
) -> Vec<TextRun> {
    let Some(marked) = marked_range else {
        return vec![TextRun {
            len: line_len,
            ..base_run
        }];
    };

    if marked.end <= line_byte_range.start || marked.start >= line_byte_range.end {
        return vec![TextRun {
            len: line_len,
            ..base_run
        }];
    }

    let mark_start = marked
        .start
        .max(line_byte_range.start)
        .saturating_sub(line_byte_range.start);
    let mark_end = marked
        .end
        .min(line_byte_range.end)
        .saturating_sub(line_byte_range.start);
    if mark_start >= mark_end || mark_end > line_len {
        return vec![TextRun {
            len: line_len,
            ..base_run
        }];
    }

    vec![
        TextRun {
            len: mark_start,
            ..base_run.clone()
        },
        TextRun {
            len: mark_end - mark_start,
            underline: Some(UnderlineStyle {
                color: Some(base_run.color),
                thickness: px(1.0),
                wavy: false,
            }),
            ..base_run.clone()
        },
        TextRun {
            len: line_len - mark_end,
            ..base_run
        },
    ]
    .into_iter()
    .filter(|r| r.len > 0)
    .collect()
}

fn line_x_for_index(line: &ShapedLine, idx: usize) -> Pixels {
    line.platform_layout
        .caret_bounds(gpui::CaretPosition::attached_to_next_cluster(idx.min(line.len())), px(16.))
        .map(|b| b.origin.x)
        .unwrap_or_else(|| line.width())
}

fn line_closest_index_for_x(line: &ShapedLine, x: Pixels) -> usize {
    match line.platform_layout.caret_from_pixel_point(point(x, px(8.)), px(16.)) {
        Ok(c) | Err(c) => c.index,
    }
}

struct TextElement {
    input: Entity<TextField>,
}

impl IntoElement for TextElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

struct PrepaintState {
    lines: Option<Arc<Vec<ShapedTextLine>>>,
    font_size: Pixels,
    reused_cache: bool,
    line_height: Pixels,
    scroll_offset_x: Pixels,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let input = self.input.read(cx);
        let line_height = window.line_height();
        let line_count = if input.multiline {
            input.content.bytes().filter(|&b| b == b'\n').count() + 1
        } else {
            1
        };

        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = (line_height * line_count).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let is_empty = input.content.is_empty();
        let cursor = input.cursor_offset();
        let selected_range = input.selected_range.clone();

        let cached_lines = input.last_lines.as_ref().filter(|lines| {
            !lines.is_empty()
                && input.shape_cache.as_ref().is_some_and(|key| {
                    key.content == input.content
                        && key.marked_range == input.marked_range
                        && key.font_size == font_size
                        && key.text_rgb == input.text_rgb
                        && key.muted_rgb == input.muted_rgb
                        && key.placeholder == input.placeholder
                })
        });

        let (shaped_lines, reused_cache) = if let Some(cached) = cached_lines {
            (Arc::clone(cached), true)
        } else {
            let text_color: Hsla = gpui::rgb_to_hsla(hex_rgba(input.text_rgb, 0.98));
            let muted_color: Hsla = gpui::rgb_to_hsla(hex_rgba(input.muted_rgb, 0.72));

            let base_run = TextRun {
                len: 0,
                font: style.font(),
                color: if is_empty { muted_color } else { text_color },
                background_color: None,
                underline: None,
                strikethrough: None,
                letter_spacing: None,
            };

            let built: Vec<ShapedTextLine> = if is_empty {
                let placeholder_clean = input.placeholder.replace(['\r', '\n'], " ");
                let runs = [TextRun {
                    len: placeholder_clean.len(),
                    ..base_run
                }];
                let shaped = window.text_system().shape_line(
                    SharedString::from(placeholder_clean),
                    font_size,
                    &runs,
                );
                vec![ShapedTextLine {
                    byte_range: 0..0,
                    shaped,
                }]
            } else if !input.multiline {
                let line_range = 0..input.content.len();
                let runs = build_line_runs(
                    input.content.len(),
                    base_run,
                    &line_range,
                    input.marked_range.as_ref(),
                );
                let shaped = window.text_system().shape_line(
                    SharedString::from(input.content.clone()),
                    font_size,
                    &runs,
                );
                vec![ShapedTextLine {
                    byte_range: line_range,
                    shaped,
                }]
            } else {
                line_byte_ranges(&input.content)
                    .into_iter()
                    .map(|range| {
                        let slice = &input.content[range.clone()];
                        let runs = build_line_runs(
                            slice.len(),
                            base_run.clone(),
                            &range,
                            input.marked_range.as_ref(),
                        );
                        let shaped = window.text_system().shape_line(
                            SharedString::from(slice.to_owned()),
                            font_size,
                            &runs,
                        );
                        ShapedTextLine {
                            byte_range: range,
                            shaped,
                        }
                    })
                    .collect()
            };
            (Arc::new(built), false)
        };

        let (cursor_line_idx, cursor_x, active_line_w) = if is_empty {
            (0, Pixels::ZERO, Pixels::ZERO)
        } else {
            let (idx, line) = shaped_lines
                .iter()
                .enumerate()
                .find(|(_, line)| line.byte_range.start <= cursor && cursor <= line.byte_range.end)
                .unwrap_or_else(|| {
                    (
                        shaped_lines.len() - 1,
                        &shaped_lines[shaped_lines.len() - 1],
                    )
                });
            let local = cursor.saturating_sub(line.byte_range.start);
            (idx, line_x_for_index(&line.shaped, local), line.shaped.width())
        };

        let visible_w = bounds.size.width;
        let caret_pad = px(2.0);
        let mut scroll_x = input.scroll_offset_x;
        if visible_w <= Pixels::ZERO || active_line_w + caret_pad <= visible_w {
            scroll_x = Pixels::ZERO;
        } else {
            let max_scroll = (active_line_w + caret_pad - visible_w).max(Pixels::ZERO);
            scroll_x = scroll_x.clamp(Pixels::ZERO, max_scroll);
            if cursor_x < scroll_x {
                scroll_x = cursor_x;
            } else if cursor_x > scroll_x + visible_w - caret_pad {
                scroll_x = (cursor_x - (visible_w - caret_pad)).max(Pixels::ZERO);
            }
        }

        let (selections, cursor_quad) = if selected_range.is_empty() || is_empty {
            let caret_y = bounds.top() + line_height * cursor_line_idx;
            let caret = PaintQuad::new(Bounds::new(
                point(bounds.left() - scroll_x + cursor_x, caret_y),
                size(px(1.5), line_height),
            ))
            .background(hex_rgba(input.accent_rgb, 0.95));
            (Vec::new(), Some(caret))
        } else {
            let sel_color = hex_rgba(input.accent_rgb, 0.32);
            let mut quads = Vec::new();
            for (idx, line) in shaped_lines.iter().enumerate() {
                let line_start = line.byte_range.start;
                let line_end = line.byte_range.end;
                if selected_range.end <= line_start || selected_range.start > line_end {
                    continue;
                }
                if selected_range.start == line_end && selected_range.end == line_end {
                    continue;
                }
                let local_s = selected_range
                    .start
                    .saturating_sub(line_start)
                    .min(line_end - line_start);
                let local_e = selected_range
                    .end
                    .saturating_sub(line_start)
                    .min(line_end - line_start);
                let x0 = line_x_for_index(&line.shaped, local_s);
                let mut x1 = line_x_for_index(&line.shaped, local_e);
                if selected_range.end > line_end {
                    x1 += px(6.);
                }
                if x1 > x0 {
                    let y0 = bounds.top() + line_height * idx;
                    quads.push(
                        PaintQuad::new(Bounds::from_corners(
                            point(bounds.left() - scroll_x + x0, y0),
                            point(bounds.left() - scroll_x + x1, y0 + line_height),
                        ))
                        .background(sel_color),
                    );
                }
            }
            (quads, None)
        };

        PrepaintState {
            lines: Some(shaped_lines),
            font_size,
            reused_cache,
            line_height,
            scroll_offset_x: scroll_x,
            cursor: cursor_quad,
            selections,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );

        let clip_bounds = Bounds::from_corners(
            point(bounds.left() - px(1.), bounds.top() - px(1.)),
            point(bounds.right() + px(1.), bounds.bottom() + px(1.)),
        );
        window.with_content_mask(Some(ContentMask { bounds: clip_bounds, fade_out: Default::default() }), |window| {
            for selection in prepaint.selections.drain(..) {
                window.paint_quad(selection);
            }

            if let Some(lines) = prepaint.lines.as_ref() {
                for (idx, line) in lines.iter().enumerate() {
                    let origin = point(
                        bounds.left() - prepaint.scroll_offset_x,
                        bounds.top() + prepaint.line_height * idx,
                    );
                    let _ = line.shaped.paint(
                        origin,
                        prepaint.line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
            }

            if focus_handle.is_focused(window) {
                if let Some(cursor) = prepaint.cursor.take() {
                    window.paint_quad(cursor);
                }
            }
        });

        let painted_lines = prepaint.lines.take();
        let font_size = prepaint.font_size;
        let reused_cache = prepaint.reused_cache;
        let line_height = prepaint.line_height;
        let scroll_offset_x = prepaint.scroll_offset_x;
        self.input.update(cx, |input, _cx| {
            if !reused_cache {
                input.last_lines = painted_lines;
                input.shape_cache = Some(ShapeCacheKey {
                    content: input.content.clone(),
                    marked_range: input.marked_range.clone(),
                    font_size,
                    text_rgb: input.text_rgb,
                    muted_rgb: input.muted_rgb,
                    placeholder: input.placeholder.clone(),
                });
            }
            input.last_bounds = Some(bounds);
            input.last_line_height = line_height;
            input.last_scroll_offset_x = scroll_offset_x;
            input.scroll_offset_x = scroll_offset_x;
        });
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let hover_bg = lighten_rgb(self.bg_rgb, 10);
        let hover_border = lighten_rgb(self.border_rgb, 18);
        let border_col = if is_focused {
            hex_rgba(self.accent_rgb, 0.95)
        } else {
            hex_rgba(self.border_rgb, 0.85)
        };

        let container = div()
            .flex()
            .w_full()
            .min_w_0()
            .when(self.compact, |d| d.text_xs())
            .when(!self.compact, |d| d.text_sm())
            .text_color(hex_rgba(self.text_rgb, 0.98))
            .cursor(CursorStyle::IBeam)
            .key_context("TextInput")
            .track_focus(&self.focus_handle)
            .when(!self.borderless, |this| {
                this.when(self.compact, |d| d.rounded(px(5.)).px(px(6.)))
                    .when(!self.compact, |d| d.rounded_lg().px(px(12.)))
                    .bg(hex_rgba(self.bg_rgb, 0.92))
                    .border_1()
                    .border_color(border_col)
                    .when(!is_focused, move |d| {
                        d.hover(move |s| {
                            s.bg(hex_rgba(hover_bg, 0.96))
                                .border_color(hex_rgba(hover_border, 0.9))
                        })
                    })
            })
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move));

        let inner = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .child(TextElement { input: cx.entity() });
        if self.multiline {
            self.scroll_caret_into_view();
        }

        if self.multiline {
            container
                .items_start()
                .h(px(84.))
                .flex_shrink_0()
                .py(px(6.))
                .child(
                    inner
                        .id("text-field-scroll")
                        .h_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll_y),
                )
        } else {
            let h = if self.compact { spx(22.) } else { spx(34.) };
            container.items_center().h(h).child(inner)
        }
    }
}
