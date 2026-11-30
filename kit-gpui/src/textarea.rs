//! A multi-line text box: wrapping, the cursor and selection (also across
//! lines), up and down by visual line, word jumps, copy and paste, the input
//! method, and a scroll that follows the cursor.

use gpui::{
    actions, div, fill, point, prelude::*, px, relative, size, App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Rgba, ScrollDelta, ScrollWheelEvent, SharedString, Style,
    TextAlign, TextRun, UTF16Selection, UnderlineStyle, WrappedLine, Window,
};
use std::ops::Range;
use unicode_segmentation::*;

actions!(
    text_area,
    [
        Backspace, Delete, Left, Right, Up, Down, SelectLeft, SelectRight, SelectUp, SelectDown, WordLeft, WordRight, SelectWordLeft,
        SelectWordRight, Home, End, SelectHome, SelectEnd, DocStart, DocEnd, SelectAll, Newline, Paste, Cut, Copy, DeleteWord
    ]
);

pub enum AreaEvent {
    Change,
}

impl EventEmitter<AreaEvent> for TextArea {}

/// The keys the text areas answer to; once, at start-up.
pub fn bind_keys(cx: &mut App) {
    let c = Some("TextArea");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("ctrl-backspace", DeleteWord, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new("ctrl-left", WordLeft, c),
        KeyBinding::new("ctrl-right", WordRight, c),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, c),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("shift-home", SelectHome, c),
        KeyBinding::new("shift-end", SelectEnd, c),
        KeyBinding::new("ctrl-home", DocStart, c),
        KeyBinding::new("ctrl-end", DocEnd, c),
        KeyBinding::new("ctrl-a", SelectAll, c),
        KeyBinding::new("enter", Newline, c),
        KeyBinding::new("ctrl-v", Paste, c),
        KeyBinding::new("ctrl-c", Copy, c),
        KeyBinding::new("ctrl-x", Cut, c),
    ]);
}

struct LineInfo {
    start: usize,
    line: WrappedLine,
    y: Pixels,
}

struct Shaped {
    lines: Vec<LineInfo>,
    height: Pixels,
}

pub struct TextArea {
    pub focus_handle: FocusHandle,
    pub content: SharedString,
    pub placeholder: SharedString,
    pub ink: Rgba,
    pub hint: Rgba,
    pub accent: Rgba,
    pub font_px: f32,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    shaped: Option<Shaped>,
    bounds: Option<Bounds<Pixels>>,
    line_height: Pixels,
    preferred_x: Option<Pixels>,
    selecting: bool,
    scroll_y: Pixels,
    follow: bool,
}

impl TextArea {
    pub fn new(cx: &mut Context<Self>, placeholder: &str, ink: Rgba, hint: Rgba, accent: Rgba, font_px: f32) -> TextArea {
        TextArea {
            focus_handle: cx.focus_handle(),
            content: "".into(),
            placeholder: placeholder.to_string().into(),
            ink,
            hint,
            accent,
            font_px,
            selected: 0..0,
            reversed: false,
            marked: None,
            shaped: None,
            bounds: None,
            line_height: px(20.0),
            preferred_x: None,
            selecting: false,
            scroll_y: px(0.0),
            follow: false,
        }
    }

    pub fn text(&self) -> String {
        self.content.to_string()
    }

    /// Replace everything; the cursor goes to `cursor` (or the end).
    pub fn set_text(&mut self, t: &str, cursor: Option<usize>, cx: &mut Context<Self>) {
        self.content = t.to_string().into();
        let c = cursor.unwrap_or(t.len()).min(t.len());
        self.selected = c..c;
        self.reversed = false;
        self.marked = None;
        self.scroll_y = px(0.0);
        self.follow = true;
        cx.notify();
    }

    /// Put `text` where the cursor is (over the selection, if there is one).
    pub fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        let r = self.selected.clone();
        self.content = (self.content[0..r.start].to_owned() + text + &self.content[r.end..]).into();
        self.selected = r.start + text.len()..r.start + text.len();
        self.reversed = false;
        self.follow = true;
        cx.emit(AreaEvent::Change);
        cx.notify();
    }

    fn cursor(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }

    fn move_to(&mut self, offset: usize, keep_x: bool, cx: &mut Context<Self>) {
        self.selected = offset..offset;
        self.reversed = false;
        if !keep_x {
            self.preferred_x = None;
        }
        self.follow = true;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, keep_x: bool, cx: &mut Context<Self>) {
        if self.reversed { self.selected.start = offset } else { self.selected.end = offset }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        if !keep_x {
            self.preferred_x = None;
        }
        self.follow = true;
        cx.notify();
    }

    fn prev_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).rev().find_map(|(i, _)| (i < offset).then_some(i)).unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).find_map(|(i, _)| (i > offset).then_some(i)).unwrap_or(self.content.len())
    }

    fn prev_word(&self, offset: usize) -> usize {
        let mut best = 0;
        for (i, w) in self.content.split_word_bound_indices() {
            if i >= offset {
                break;
            }
            if w.chars().any(|c| c.is_alphanumeric()) {
                best = i;
            }
        }
        best
    }

    fn next_word(&self, offset: usize) -> usize {
        for (i, w) in self.content.split_word_bound_indices() {
            let end = i + w.len();
            if end > offset && w.chars().any(|c| c.is_alphanumeric()) {
                return end;
            }
        }
        self.content.len()
    }

    // ── layout: lines of the text, where each is ─────────────────────────
    fn shape(&self, window: &mut Window, wrap: Pixels, font_size: Pixels, line_height: Pixels, base: &gpui::TextStyle) -> Shaped {
        let (text, color): (SharedString, gpui::Hsla) = if self.content.is_empty() { (self.placeholder.clone(), self.hint.into()) } else { (self.content.clone(), self.ink.into()) };
        let run = TextRun { len: text.len(), font: base.font(), color, background_color: None, underline: None, strikethrough: None };
        let runs = match &self.marked {
            Some(m) if !self.content.is_empty() => vec![
                TextRun { len: m.start, ..run.clone() },
                TextRun { len: m.end - m.start, underline: Some(UnderlineStyle { color: Some(run.color), thickness: px(1.0), wavy: false }), ..run.clone() },
                TextRun { len: text.len() - m.end, ..run.clone() },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect(),
            _ => vec![run],
        };
        let wrapped = window.text_system().shape_text(text, font_size, &runs, Some(wrap), None).unwrap_or_default();
        let mut lines = Vec::new();
        let (mut start, mut y) = (0usize, px(0.0));
        for l in wrapped {
            let h = line_height * (l.wrap_boundaries().len() + 1);
            let len = l.len();
            lines.push(LineInfo { start, line: l, y });
            y += h;
            start += len + 1;
        }
        Shaped { lines, height: y }
    }

    /// Where the byte `index` is, from the top left of the text.
    fn point_for_index(&self, index: usize) -> Point<Pixels> {
        let Some(s) = &self.shaped else { return point(px(0.0), px(0.0)) };
        for l in &s.lines {
            if index <= l.start + l.line.len() {
                let p = l.line.position_for_index(index - l.start, self.line_height).unwrap_or(point(px(0.0), px(0.0)));
                return point(p.x, p.y + l.y);
            }
        }
        point(px(0.0), s.height)
    }

    /// The byte nearest a point, from the top left of the text.
    fn index_for_point(&self, p: Point<Pixels>) -> usize {
        let Some(s) = &self.shaped else { return 0 };
        if self.content.is_empty() || s.lines.is_empty() {
            return 0;
        }
        let mut chosen = &s.lines[s.lines.len() - 1];
        for l in &s.lines {
            let h = self.line_height * (l.line.wrap_boundaries().len() + 1);
            if p.y < l.y + h {
                chosen = l;
                break;
            }
        }
        let local = point(p.x, (p.y - chosen.y).max(px(0.0)));
        let i = chosen.line.closest_index_for_position(local, self.line_height).unwrap_or_else(|e| e);
        chosen.start + i.min(chosen.line.len())
    }

    fn mouse_index(&self, position: Point<Pixels>) -> usize {
        let Some(b) = self.bounds else { return 0 };
        self.index_for_point(point(position.x - b.left(), position.y - b.top() + self.scroll_y))
    }

    fn vertical(&mut self, dir: i32, select: bool, cx: &mut Context<Self>) {
        let cur = self.point_for_index(self.cursor());
        let x = self.preferred_x.unwrap_or(cur.x);
        self.preferred_x = Some(x);
        let target_y = cur.y + self.line_height * dir as f32 + self.line_height * 0.5;
        let idx = if target_y < px(0.0) {
            0
        } else if self.shaped.as_ref().is_some_and(|s| target_y >= s.height) {
            self.content.len()
        } else {
            self.index_for_point(point(x, target_y))
        };
        if select { self.select_to(idx, true, cx) } else { self.move_to(idx, true, cx) }
    }

    fn row_edge(&self, end: bool) -> usize {
        let cur = self.point_for_index(self.cursor());
        let x = if end { px(100000.0) } else { px(0.0) };
        self.index_for_point(point(x, cur.y + self.line_height * 0.5))
    }

    // ── actions ──────────────────────────────────────────────────────────
    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() { self.move_to(self.prev_boundary(self.cursor()), false, cx) } else { self.move_to(self.selected.start, false, cx) }
    }
    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() { self.move_to(self.next_boundary(self.selected.end), false, cx) } else { self.move_to(self.selected.end, false, cx) }
    }
    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, false, cx)
    }
    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, false, cx)
    }
    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.prev_boundary(self.cursor()), false, cx)
    }
    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor()), false, cx)
    }
    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, true, cx)
    }
    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, true, cx)
    }
    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.prev_word(self.cursor()), false, cx)
    }
    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.next_word(self.cursor()), false, cx)
    }
    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.prev_word(self.cursor()), false, cx)
    }
    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_word(self.cursor()), false, cx)
    }
    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.row_edge(false), false, cx)
    }
    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.row_edge(true), false, cx)
    }
    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.row_edge(false), false, cx)
    }
    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.row_edge(true), false, cx)
    }
    fn doc_start(&mut self, _: &DocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, false, cx)
    }
    fn doc_end(&mut self, _: &DocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), false, cx)
    }
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, false, cx);
        self.select_to(self.content.len(), false, cx)
    }
    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.prev_boundary(self.cursor()), false, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }
    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.next_boundary(self.cursor()), false, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }
    fn delete_word(&mut self, _: &DeleteWord, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.prev_word(self.cursor()), false, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }
    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, "\n", window, cx)
    }
    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = cx.read_from_clipboard().and_then(|i| i.text()) {
            self.replace_text_in_range(None, &t.replace("\r\n", "\n"), window, cx);
        }
    }
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected.clone()].to_string()));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected.clone()].to_string()));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn on_mouse_down(&mut self, e: &MouseDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.selecting = true;
        let i = self.mouse_index(e.position);
        if e.modifiers.shift {
            self.select_to(i, false, cx)
        } else if e.click_count >= 2 {
            // A word, or with three clicks the line.
            let (s, en) = if e.click_count >= 3 {
                let a = self.content[..i].rfind('\n').map(|p| p + 1).unwrap_or(0);
                let b = self.content[i..].find('\n').map(|p| i + p).unwrap_or(self.content.len());
                (a, b)
            } else {
                let mut r = (i, i);
                for (st, w) in self.content.split_word_bound_indices() {
                    if st <= i && i <= st + w.len() {
                        r = (st, st + w.len());
                        break;
                    }
                }
                r
            };
            self.selected = s..en;
            self.reversed = false;
            cx.notify();
        } else {
            self.move_to(i, false, cx)
        }
    }
    fn on_mouse_up(&mut self, _: &MouseUpEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        self.selecting = false;
    }
    fn on_mouse_move(&mut self, e: &MouseMoveEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            let i = self.mouse_index(e.position);
            self.select_to(i, false, cx);
        }
    }
    fn on_scroll(&mut self, e: &ScrollWheelEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let dy = match e.delta {
            ScrollDelta::Lines(l) => f32::from(self.line_height) * l.y * 3.0 / 3.0 * 1.0,
            ScrollDelta::Pixels(p) => f32::from(p.y),
        };
        let max = self.shaped.as_ref().zip(self.bounds).map(|(s, b)| (s.height - b.size.height).max(px(0.0))).unwrap_or(px(0.0));
        self.scroll_y = (self.scroll_y - px(dy)).clamp(px(0.0), max);
        cx.notify();
        cx.stop_propagation();
    }

    // ── utf-16 for the input method ──────────────────────────────────────
    fn offset_from_utf16(&self, offset: usize) -> usize {
        let (mut u8o, mut u16c) = (0, 0);
        for ch in self.content.chars() {
            if u16c >= offset {
                break;
            }
            u16c += ch.len_utf16();
            u8o += ch.len_utf8();
        }
        u8o
    }
    fn offset_to_utf16(&self, offset: usize) -> usize {
        let (mut u16o, mut u8c) = (0, 0);
        for ch in self.content.chars() {
            if u8c >= offset {
                break;
            }
            u8c += ch.len_utf8();
            u16o += ch.len_utf16();
        }
        u16o
    }
    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(r.start)..self.offset_to_utf16(r.end)
    }
    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(r.start)..self.offset_from_utf16(r.end)
    }
}

impl EntityInputHandler for TextArea {
    fn text_for_range(&mut self, range_utf16: Range<usize>, actual: &mut Option<Range<usize>>, _w: &mut Window, _cx: &mut Context<Self>) -> Option<String> {
        let r = self.range_from_utf16(&range_utf16);
        actual.replace(self.range_to_utf16(&r));
        Some(self.content[r].to_string())
    }

    fn selected_text_range(&mut self, _ignore: bool, _w: &mut Window, _cx: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected), reversed: self.reversed })
    }

    fn marked_text_range(&self, _w: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _w: &mut Window, _cx: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range_utf16: Option<Range<usize>>, new_text: &str, _w: &mut Window, cx: &mut Context<Self>) {
        let range = range_utf16.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        self.content = (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..]).into();
        self.selected = range.start + new_text.len()..range.start + new_text.len();
        self.reversed = false;
        self.marked.take();
        self.preferred_x = None;
        self.follow = true;
        cx.emit(AreaEvent::Change);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(&mut self, range_utf16: Option<Range<usize>>, new_text: &str, new_sel_utf16: Option<Range<usize>>, _w: &mut Window, cx: &mut Context<Self>) {
        let range = range_utf16.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        self.content = (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..]).into();
        self.marked = if new_text.is_empty() { None } else { Some(range.start..range.start + new_text.len()) };
        self.selected = new_sel_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .map(|n| n.start + range.start..n.end + range.end)
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        cx.emit(AreaEvent::Change);
        cx.notify();
    }

    fn bounds_for_range(&mut self, range_utf16: Range<usize>, bounds: Bounds<Pixels>, _w: &mut Window, _cx: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let r = self.range_from_utf16(&range_utf16);
        let (a, b) = (self.point_for_index(r.start), self.point_for_index(r.end));
        Some(Bounds::from_corners(
            point(bounds.left() + a.x, bounds.top() + a.y - self.scroll_y),
            point(bounds.left() + b.x, bounds.top() + b.y - self.scroll_y + self.line_height),
        ))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _w: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.offset_to_utf16(self.mouse_index(p)))
    }
}

struct AreaElement {
    input: Entity<TextArea>,
}

struct Prepaint {
    selection: Vec<gpui::PaintQuad>,
    cursor: Option<gpui::PaintQuad>,
}

impl IntoElement for AreaElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for AreaElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _id: Option<&GlobalElementId>, _inspector: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _id: Option<&GlobalElementId>, _inspector: Option<&gpui::InspectorElementId>, bounds: Bounds<Pixels>, _rl: &mut (), window: &mut Window, cx: &mut App) -> Prepaint {
        let base = window.text_style();
        let font_size = base.font_size.to_pixels(window.rem_size());
        let lh = window.line_height();
        let pad = px(2.0);
        let wrap = (bounds.size.width - pad * 2.0).max(px(20.0));
        let focused = self.input.read(cx).focus_handle.is_focused(window);
        self.input.update(cx, |t, _| {
            let shaped = t.shape(window, wrap, font_size, lh, &base);
            t.line_height = lh;
            t.shaped = Some(shaped);
            t.bounds = Some(Bounds::new(point(bounds.left() + pad, bounds.top()), size(wrap, bounds.size.height)));
            // The cursor stays in view after what was typed or moved.
            let max = (t.shaped.as_ref().map(|s| s.height).unwrap_or(px(0.0)) - bounds.size.height).max(px(0.0));
            if t.follow {
                t.follow = false;
                let c = t.point_for_index(t.cursor());
                if c.y < t.scroll_y {
                    t.scroll_y = c.y;
                } else if c.y + lh > t.scroll_y + bounds.size.height {
                    t.scroll_y = c.y + lh - bounds.size.height;
                }
            }
            t.scroll_y = t.scroll_y.clamp(px(0.0), max);
        });
        let t = self.input.read(cx);
        let origin = point(bounds.left() + pad, bounds.top() - t.scroll_y);
        let mut selection = Vec::new();
        let mut cursor = None;
        if let Some(s) = &t.shaped {
            if t.selected.is_empty() {
                let c = t.point_for_index(t.cursor());
                if focused {
                    cursor = Some(fill(Bounds::new(point(origin.x + c.x, origin.y + c.y), size(px(2.0), lh)), t.accent));
                }
            } else {
                // One band per visual row the selection touches.
                for l in &s.lines {
                    let (ls, le) = (l.start, l.start + l.line.len());
                    if t.selected.end < ls || t.selected.start > le {
                        continue;
                    }
                    let a = t.selected.start.max(ls) - ls;
                    let b = t.selected.end.min(le) - ls;
                    let (pa, pb) = (l.line.position_for_index(a, lh).unwrap_or(point(px(0.0), px(0.0))), l.line.position_for_index(b, lh).unwrap_or(point(px(0.0), px(0.0))));
                    let rows = ((pb.y - pa.y) / lh).round() as i32;
                    for r in 0..=rows {
                        let y = pa.y + lh * r as f32;
                        let x0 = if r == 0 { pa.x } else { px(0.0) };
                        let x1 = if r == rows { pb.x } else { wrap };
                        selection.push(fill(Bounds::new(point(origin.x + x0, origin.y + l.y + y), size((x1 - x0).max(px(3.0)), lh)), Rgba { a: 0.3, ..t.accent }));
                    }
                }
            }
        }
        Prepaint { selection, cursor }
    }

    fn paint(&mut self, _id: Option<&GlobalElementId>, _inspector: Option<&gpui::InspectorElementId>, bounds: Bounds<Pixels>, _rl: &mut (), prepaint: &mut Prepaint, window: &mut Window, cx: &mut App) {
        let focus = self.input.read(cx).focus_handle.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.input.clone()), cx);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for q in prepaint.selection.drain(..) {
                window.paint_quad(q);
            }
            let (lh, scroll, shaped) = self.input.update(cx, |t, _| (t.line_height, t.scroll_y, t.shaped.take()));
            let origin = point(bounds.left() + px(2.0), bounds.top() - scroll);
            if let Some(s) = &shaped {
                for l in &s.lines {
                    let o = point(origin.x, origin.y + l.y);
                    if o.y + lh * (l.line.wrap_boundaries().len() + 1) < bounds.top() || o.y > bounds.bottom() {
                        continue;
                    }
                    let _ = l.line.paint(o, lh, TextAlign::Left, None, window, cx);
                }
            }
            self.input.update(cx, |t, _| t.shaped = shaped);
            if focus.is_focused(window) {
                if let Some(c) = prepaint.cursor.take() {
                    window.paint_quad(c);
                }
            }
        });
    }
}

impl Render for TextArea {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .key_context("TextArea")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::doc_start))
            .on_action(cx.listener(Self::doc_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .line_height(px(self.font_px * 1.5))
            .text_size(px(self.font_px))
            .child(AreaElement { input: cx.entity() })
    }
}

impl Focusable for TextArea {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
