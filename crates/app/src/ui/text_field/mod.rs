//! The one text input for every field outside the note editor: palette, find bar, Ask, chat, thread replies,
//! the chat summary, the tell card, folder names and the Customize and Mind dialog fields.
//!
//! A `TextField` is an entity that owns its [`Buffer`] and draws only the text, selection and caret. The owner
//! wraps it in its own box (border, padding, font, size, line height, text color), so the field inherits the
//! text style and keeps each surface's look. It implements [`EntityInputHandler`], so IME composition, typed
//! characters and the platform's text services arrive through `replace_text_in_range`; the keys it handles
//! itself are the editing ones of a native `<input>` / `<textarea>`. Keys it does not handle (Escape, Tab,
//! Up/Down in one line, Mod+Enter, app shortcuts) go on to the owner.
mod buffer;

use std::ops::Range;

use gpui_kit::*;

use crate::theme::{theme, Theme};
use crate::ui::CaretBlink;
pub use buffer::{utf16_len, Buffer, Dir};

const CONTEXT: &str = "TextField";

actions!(text_field, [CopySelection]);

/// Mod+C is bound in the field's key context, so it wins over the window root's copy of selected page text.
pub fn bind(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("ctrl-c", CopySelection, Some(CONTEXT)), KeyBinding::new("cmd-c", CopySelection, Some(CONTEXT))]);
}

/// What Enter does in a field. Enter with Mod or Alt is never the field's: it goes on to the owner.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EnterKey {
    /// Enter and Shift+Enter submit (`<input>` in a form).
    Submit,
    /// Enter submits, Shift+Enter breaks the line (thread replies).
    SubmitShiftNewline,
    /// Enter breaks the line (`<textarea>`).
    Newline,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextFieldEvent {
    /// The person changed the text (typing, deleting, pasting, cutting, composing). Not sent by `set_text`.
    Changed,
    Submit { shift: bool },
    Focus,
    Blur,
}

impl EventEmitter<TextFieldEvent> for TextField {}

pub struct TextField {
    focus: FocusHandle,
    buf: Buffer,
    enter: EnterKey,
    masked: bool,
    placeholder: SharedString,
    placeholder_color: fn(&Theme) -> Hsla,
    caret: CaretBlink,
    dragging: bool,
    /// How far a one-line field's text is scrolled left to keep the caret in view.
    scroll_x: Pixels,
    /// A field with fixed `rows` shows that many lines and scrolls the rest, as a `<textarea rows>` does.
    rows: Option<usize>,
    scroll_y: Pixels,
    /// The caret moved or the text changed since the last paint, so a fixed-rows field scrolls it into view.
    reveal: bool,
    frame: Option<Frame>,
    /// Focus and blur listeners, made on the first render, the first moment a window is at hand.
    focus_listeners: Option<[Subscription; 2]>,
}

impl TextField {
    /// A one-line field whose Enter submits.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            buf: Buffer::default(),
            enter: EnterKey::Submit,
            masked: false,
            placeholder: SharedString::default(),
            placeholder_color: |t| t.c.faint.into(),
            caret: CaretBlink::default(),
            dragging: false,
            scroll_x: Pixels::ZERO,
            rows: None,
            scroll_y: Pixels::ZERO,
            reveal: false,
            frame: None,
            focus_listeners: None,
        }
    }

    fn listen_for_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_listeners.is_some() {
            return;
        }
        self.focus_listeners = Some([
            cx.on_focus(&self.focus, window, |this, _, cx| {
                this.caret.reset(cx, |f| &mut f.caret);
                cx.emit(TextFieldEvent::Focus);
                cx.notify();
            }),
            cx.on_blur(&self.focus, window, |this, _, cx| {
                this.dragging = false;
                this.buf.set_marked(None);
                cx.emit(TextFieldEvent::Blur);
                cx.notify();
            }),
        ]);
    }

    pub fn multi_line(mut self, enter: EnterKey) -> Self {
        self.buf.multi_line = true;
        self.enter = enter;
        self
    }

    /// Shows `rows` lines and scrolls inside, instead of growing with the text (`<textarea rows>`).
    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = Some(rows);
        self
    }

    /// Draws dots for the text and refuses to copy it (`type="password"`).
    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    /// `maxlength`, in UTF-16 code units as the web counts them.
    pub fn max_len(mut self, units: usize) -> Self {
        self.buf.max_len = Some(units);
        self
    }

    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    pub fn placeholder_color(mut self, color: fn(&Theme) -> Hsla) -> Self {
        self.placeholder_color = color;
        self
    }

    pub fn set_placeholder(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        if self.placeholder != text {
            self.placeholder = text;
            cx.notify();
        }
    }

    pub fn text(&self) -> &str {
        self.buf.text()
    }

    pub fn selection(&self) -> Range<usize> {
        self.buf.selection()
    }

    /// Replaces the text without a `Changed` event, caret at the end.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.buf.text() != text || self.buf.marked().is_some() {
            self.buf.set_text(text);
            self.scroll_x = Pixels::ZERO;
            self.scroll_y = Pixels::ZERO;
            self.reveal = true;
            cx.notify();
        }
    }

    /// Empties the field and gives back what it held.
    pub fn take_text(&mut self, cx: &mut Context<Self>) -> String {
        let text = self.buf.text().to_string();
        self.set_text("", cx);
        text
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub fn focus(field: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let handle = field.read(cx).focus.clone();
        window.focus(&handle, cx);
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.buf.select_all();
        cx.notify();
    }

    pub fn move_to_end(&mut self, cx: &mut Context<Self>) {
        self.buf.select_to(self.buf.text().len(), false);
        cx.notify();
    }

    /// How far a fixed-rows field is scrolled, and the height it shows, once it has been painted.
    pub fn scrolled(&self) -> (Pixels, Option<Pixels>) {
        (self.scroll_y, self.frame.as_ref().map(|f| f.view_height))
    }

    pub fn caret_visible(&self) -> bool {
        self.caret.visible()
    }

    pub fn is_composing(&self) -> bool {
        self.buf.marked().is_some()
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.reveal = true;
        self.caret.reset(cx, |f| &mut f.caret);
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        self.reveal = true;
        self.caret.reset(cx, |f| &mut f.caret);
        if !self.dragging {
            self.publish_selection(cx);
        }
        cx.notify();
    }

    /// A selection becomes the primary selection, which a middle click pastes (Linux).
    fn publish_selection(&self, cx: &mut Context<Self>) {
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if !self.masked && !self.buf.selection().is_empty() {
            cx.write_to_primary(ClipboardItem::new_string(self.buf.selected_text().to_string()));
        }
        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
        let _ = cx;
    }

    fn on_middle_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        {
            let at = self.index_at(e.position);
            self.buf.select_to(at, false);
            if let Some(text) = cx.read_from_primary().and_then(|c| c.text()) {
                if self.buf.insert(None, &text) {
                    self.edited(cx);
                    return;
                }
            }
            self.moved(cx);
        }
        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
        let _ = e;
    }

    fn on_scroll(&mut self, e: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(frame) = &self.frame else { return };
        if self.rows.is_none() {
            return;
        }
        let line_height = frame.line_height;
        let view = frame.view_height;
        let max = (line_height * frame.rows.len() as f32 - view).max(Pixels::ZERO);
        if max == Pixels::ZERO {
            return;
        }
        let next = (self.scroll_y - e.delta.pixel_delta(line_height).y).clamp(Pixels::ZERO, max);
        if next != self.scroll_y {
            self.scroll_y = next;
            cx.notify();
        }
        cx.stop_propagation();
        let _ = window;
    }

    fn on_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = Key::of(&e.keystroke, self.buf.multi_line, self.enter) else { return };
        if self.is_composing() != (key == Key::Escape) {
            return;
        }
        cx.stop_propagation();
        self.apply(key, window, cx);
    }

    fn apply(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        let head = self.buf.head();
        match key {
            Key::Move { to, extend } => {
                let target = self.target(to, head);
                self.buf.step(target, to.dir(), extend, matches!(to, To::Char(_)));
                self.moved(cx);
            }
            Key::Delete(to) => {
                let target = self.target(to, head);
                if self.buf.delete_to(target) {
                    self.edited(cx);
                }
            }
            Key::SelectAll => {
                self.buf.select_all();
                self.moved(cx);
            }
            Key::Copy | Key::Cut => {
                if self.masked || self.buf.selection().is_empty() {
                    return;
                }
                cx.write_to_clipboard(ClipboardItem::new_string(self.buf.selected_text().to_string()));
                if key == Key::Cut && self.buf.delete_to(head) {
                    self.edited(cx);
                }
            }
            Key::Undo | Key::Redo => {
                if self.buf.undo(key == Key::Redo) {
                    self.edited(cx);
                }
            }
            Key::Paste => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    if self.buf.insert(None, &text) {
                        self.edited(cx);
                    }
                }
            }
            Key::Newline => {
                if self.buf.insert(None, "\n") {
                    self.edited(cx);
                }
            }
            Key::Submit { shift } => cx.emit(TextFieldEvent::Submit { shift }),
            Key::Escape => self.unmark_text(window, cx),
        }
    }

    /// Where a motion from `head` lands. Rows come from the last painted frame; before one exists, lines.
    fn target(&self, to: To, head: usize) -> usize {
        let text_len = self.buf.text().len();
        match to {
            To::Char(dir) => self.buf.grapheme_step(head, dir),
            To::Word(_) | To::RowEdge(_) if self.masked => match to.dir() {
                Dir::Back => 0,
                Dir::Forward => text_len,
            },
            To::Word(dir) => self.buf.word_step(head, dir),
            To::RowEdge(dir) => self
                .frame
                .as_ref()
                .and_then(|f| f.row_edge(self.display(head), dir))
                .map_or_else(|| self.buf.line_edge(head, dir), |d| self.real(d)),
            To::Row(dir) => {
                let fallback = match dir {
                    Dir::Back => 0,
                    Dir::Forward => text_len,
                };
                self.frame
                    .as_ref()
                    .and_then(|f| f.row_step(self.display(head), dir))
                    .map_or(fallback, |d| self.real(d))
            }
            To::DocEdge(Dir::Back) => 0,
            To::DocEdge(Dir::Forward) => text_len,
        }
    }

    /// The byte offset in the drawn text (dots when masked) of a byte offset in the text.
    fn display(&self, offset: usize) -> usize {
        if self.masked {
            self.buf.text()[..offset].chars().count() * MASK.len_utf8()
        } else {
            offset
        }
    }

    fn real(&self, display: usize) -> usize {
        if self.masked {
            let n = display / MASK.len_utf8();
            self.buf.text().char_indices().nth(n).map_or(self.buf.text().len(), |(i, _)| i)
        } else {
            self.buf.text().floor_char_boundary(display)
        }
    }

    fn display_text(&self) -> SharedString {
        if self.masked {
            MASK.to_string().repeat(self.buf.text().chars().count()).into()
        } else {
            SharedString::from(self.buf.text().to_string())
        }
    }

    fn index_at(&self, at: Point<Pixels>) -> usize {
        self.frame.as_ref().map_or(self.buf.text().len(), |f| {
            if self.buf.text().is_empty() { 0 } else { self.real(f.index_at(at)) }
        })
    }

    fn on_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if !self.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        let at = self.index_at(e.position);
        match e.click_count {
            2 if !self.masked => {
                let start = self.buf.word_step(self.buf.word_step(at, Dir::Forward), Dir::Back).min(at);
                let end = self.buf.word_step(start, Dir::Forward).max(at);
                self.buf.select_range(start..end);
            }
            n if n >= 2 => {
                let (start, end) = (self.buf.line_edge(at, Dir::Back), self.buf.line_edge(at, Dir::Forward));
                self.buf.select_range(start..end);
            }
            _ => {
                self.buf.select_to(at, e.modifiers.shift);
                self.dragging = true;
            }
        }
        self.moved(cx);
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.dragging) {
            self.publish_selection(cx);
        }
    }

    fn on_mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.dragging && e.pressed_button == Some(MouseButton::Left) {
            let at = self.index_at(e.position);
            if at != self.buf.head() {
                self.buf.select_to(at, true);
                self.moved(cx);
            }
        }
    }
}

const MASK: char = '•';

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.listen_for_focus(window, cx);
        let focused = self.is_focused(window);
        let reduced = theme(cx).reduced_motion;
        self.caret.sync(focused && window.is_window_active() && self.buf.selection().is_empty(), reduced, cx, |f| &mut f.caret);
        div()
            .w_full()
            .min_w_0()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor_text()
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &CopySelection, window, cx| this.apply(Key::Copy, window, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_middle_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(TextElement { field: cx.entity() })
    }
}

/// A key the field handles itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Key {
    Move { to: To, extend: bool },
    Delete(To),
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    Newline,
    Submit { shift: bool },
    /// Only while composing: drops the composition.
    Escape,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum To {
    Char(Dir),
    Word(Dir),
    RowEdge(Dir),
    Row(Dir),
    DocEdge(Dir),
}

impl To {
    fn dir(self) -> Dir {
        match self {
            Self::Char(d) | Self::Word(d) | Self::RowEdge(d) | Self::Row(d) | Self::DocEdge(d) => d,
        }
    }
}

impl Key {
    /// The editing keys of a native field, on Linux and Windows (Ctrl) and on macOS (Cmd, Alt).
    fn of(k: &Keystroke, multi_line: bool, enter: EnterKey) -> Option<Self> {
        let m = k.modifiers;
        let word = m.control || m.alt;
        let cmd = m.platform;
        let extend = m.shift;
        let dir = |back: bool| if back { Dir::Back } else { Dir::Forward };
        let key = k.key.as_str();
        Some(match key {
            "left" | "right" => {
                let d = dir(key == "left");
                let to = if cmd { To::RowEdge(d) } else if word { To::Word(d) } else { To::Char(d) };
                Self::Move { to, extend }
            }
            "home" | "end" => {
                let d = dir(key == "home");
                Self::Move { to: if m.control { To::DocEdge(d) } else { To::RowEdge(d) }, extend }
            }
            "up" | "down" if multi_line => {
                let d = dir(key == "up");
                Self::Move { to: if cmd { To::DocEdge(d) } else { To::Row(d) }, extend }
            }
            "backspace" | "delete" => {
                let d = dir(key == "backspace");
                Self::Delete(if cmd { To::RowEdge(d) } else if word { To::Word(d) } else { To::Char(d) })
            }
            "z" if (m.control || cmd) && !m.alt => if extend { Self::Redo } else { Self::Undo },
            "y" if m.control && !m.alt && !extend => Self::Redo,
            "v" if (m.control || cmd) && !m.alt && extend => Self::Paste,
            "a" | "c" | "x" | "v" if (m.control || cmd) && !m.alt && !extend => match key {
                "a" => Self::SelectAll,
                "c" => Self::Copy,
                "x" => Self::Cut,
                _ => Self::Paste,
            },
            "enter" if !m.control && !cmd && !m.alt => match enter {
                EnterKey::Submit => Self::Submit { shift: extend },
                EnterKey::SubmitShiftNewline if extend => Self::Newline,
                EnterKey::SubmitShiftNewline => Self::Submit { shift: false },
                EnterKey::Newline => Self::Newline,
            },
            "escape" => Self::Escape,
            _ => return None,
        })
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (a, b) = (self.buf.from_utf16(range.start), self.buf.from_utf16(range.end));
        let (a, b) = (a.min(b), a.max(b));
        *adjusted = Some(self.buf.to_utf16(a)..self.buf.to_utf16(b));
        Some(self.buf.text()[a..b].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let sel = self.buf.selection();
        Some(UTF16Selection {
            range: self.buf.to_utf16(sel.start)..self.buf.to_utf16(sel.end),
            reversed: self.buf.reversed(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buf.marked().map(|r| self.buf.to_utf16(r.start)..self.buf.to_utf16(r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.buf.marked().is_some() {
            self.buf.set_marked(None);
            cx.notify();
        }
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let composing = self.buf.marked().is_some();
        if !composing && !text.is_empty() && text.chars().all(char::is_control) {
            return;
        }
        let range = range.map(|r| self.buf.from_utf16(r.start)..self.buf.from_utf16(r.end));
        if self.buf.insert(range, text) || composing {
            self.edited(cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|r| self.buf.from_utf16(r.start)..self.buf.from_utf16(r.end));
        self.buf.compose(range, text, selected);
        self.edited(cx);
    }

    fn bounds_for_range(&mut self, range: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let frame = self.frame.as_ref()?;
        let start = self.display(self.buf.from_utf16(range.start));
        let end = self.display(self.buf.from_utf16(range.end));
        let a = frame.caret(start);
        let b = frame.caret(end);
        Some(Bounds::from_corners(a.origin, point(b.right().max(a.right()), a.bottom())))
    }

    fn character_index_for_point(&mut self, at: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let frame = self.frame.as_ref()?;
        Some(self.buf.to_utf16(self.real(frame.index_at(at))))
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(utf16_len(self.buf.text()))
    }
}

/// One visual row of the drawn text, in display byte offsets.
#[derive(Clone, Debug)]
struct Row {
    line: usize,
    line_start: usize,
    start: usize,
    end: usize,
    /// The unwrapped x of `start` within its line.
    x0: Pixels,
    y: Pixels,
    last_in_line: bool,
}

/// What was painted last: the shaped lines and where they sit in the window.
struct Frame {
    lines: Vec<WrappedLine>,
    rows: Vec<Row>,
    origin: Point<Pixels>,
    line_height: Pixels,
    caret_height: Pixels,
    /// The painted height of the field, which a fixed-rows field scrolls within.
    view_height: Pixels,
}

impl Frame {
    fn new(lines: Vec<WrappedLine>, origin: Point<Pixels>, line_height: Pixels) -> Self {
        let mut rows = Vec::new();
        let mut line_start = 0;
        let mut y = Pixels::ZERO;
        let mut caret_height = Pixels::ZERO;
        for (line, wrapped) in lines.iter().enumerate() {
            let layout = &wrapped.unwrapped_layout;
            caret_height = caret_height.max(layout.ascent + layout.descent);
            let mut starts: Vec<(usize, Pixels)> = vec![(0, Pixels::ZERO)];
            for b in &wrapped.wrap_boundaries {
                let glyph = &layout.runs[b.run_ix].glyphs[b.glyph_ix];
                starts.push((glyph.index, glyph.position.x));
            }
            for (i, &(start, x0)) in starts.iter().enumerate() {
                let end = starts.get(i + 1).map_or(wrapped.len(), |s| s.0);
                rows.push(Row {
                    line,
                    line_start,
                    start: line_start + start,
                    end: line_start + end,
                    x0,
                    y,
                    last_in_line: i + 1 == starts.len(),
                });
                y += line_height;
            }
            line_start += wrapped.len() + 1;
        }
        if caret_height == Pixels::ZERO {
            caret_height = line_height;
        }
        Self { lines, rows, origin, line_height, caret_height, view_height: Pixels::ZERO }
    }

    fn x_of(&self, row: &Row, index: usize) -> Pixels {
        self.lines[row.line].unwrapped_layout.x_for_index(index - row.line_start) - row.x0
    }

    /// The row a caret at `index` sits on: the later row at a soft wrap.
    fn row_of(&self, index: usize) -> usize {
        self.rows
            .iter()
            .position(|r| r.start <= index && (index < r.end || (index == r.end && r.last_in_line)))
            .unwrap_or(self.rows.len().saturating_sub(1))
    }

    fn caret(&self, index: usize) -> Bounds<Pixels> {
        let Some(row) = self.rows.get(self.row_of(index)) else {
            return Bounds::new(
                point(self.origin.x.round(), self.origin.y.round()),
                size(px(2.0), self.caret_height.round()),
            );
        };
        let x = self.x_of(row, index.clamp(row.start, row.end));
        let y = row.y + (self.line_height - self.caret_height) / 2.;
        Bounds::new(
            point((self.origin.x + x).round(), (self.origin.y + y).round()),
            size(px(2.0), self.caret_height.round()),
        )
    }

    fn index_at(&self, at: Point<Pixels>) -> usize {
        let local = at - self.origin;
        let n = self.rows.len();
        if n == 0 {
            return 0;
        }
        let i = if local.y < Pixels::ZERO { 0 } else { ((local.y / self.line_height) as usize).min(n - 1) };
        let row = &self.rows[i];
        let layout = &self.lines[row.line].unwrapped_layout;
        let index = row.line_start + layout.closest_index_for_x(local.x + row.x0);
        let max = if row.last_in_line { row.end } else { row.end.saturating_sub(1).max(row.start) };
        index.clamp(row.start, max)
    }

    fn row_edge(&self, index: usize, dir: Dir) -> Option<usize> {
        let row = self.rows.get(self.row_of(index))?;
        Some(match dir {
            Dir::Back => row.start,
            Dir::Forward if row.last_in_line => row.end,
            Dir::Forward => row.end.saturating_sub(1).max(row.start),
        })
    }

    /// One row up or down at the same x; past the first or last row, the start or the end.
    fn row_step(&self, index: usize, dir: Dir) -> Option<usize> {
        let i = self.row_of(index);
        let target = match dir {
            Dir::Back => i.checked_sub(1)?,
            Dir::Forward if i + 1 < self.rows.len() => i + 1,
            Dir::Forward => return None,
        };
        let x = self.caret(index).origin.x;
        let y = self.origin.y + self.rows[target].y + self.line_height / 2.;
        Some(self.index_at(point(x, y)))
    }

    fn selection_rects(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        self.rows
            .iter()
            .filter_map(|row| {
                let a = range.start.max(row.start);
                let b = range.end.min(row.end);
                (a < b).then(|| {
                    let x0 = self.x_of(row, a);
                    let x1 = self.x_of(row, b);
                    Bounds::from_corners(self.origin + point(x0, row.y), self.origin + point(x1, row.y + self.line_height))
                })
            })
            .collect()
    }
}

struct TextElement {
    field: Entity<TextField>,
}

struct Shaped {
    lines: Vec<WrappedLine>,
    placeholder: bool,
}

/// Shapes what the field shows: its text (dots when masked) or, when empty, its placeholder.
fn shape(field: &TextField, wrap: Option<Pixels>, window: &mut Window, cx: &App) -> Shaped {
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let empty = field.buf.text().is_empty();
    let (text, color) = if empty {
        (field.placeholder.clone(), (field.placeholder_color)(&theme(cx)))
    } else {
        (field.display_text(), style.color)
    };
    let run = TextRun { len: text.len(), font: style.font(), color, background_color: None, underline: None, strikethrough: None };
    let runs = match field.buf.marked().filter(|_| !empty) {
        Some(m) => {
            let (a, b) = (field.display(m.start), field.display(m.end));
            let underline = UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false };
            vec![
                TextRun { len: a, ..run.clone() },
                TextRun { len: b - a, underline: Some(underline), ..run.clone() },
                TextRun { len: text.len() - b, ..run },
            ]
        }
        None => vec![run],
    };
    let lines = window
        .text_system()
        .shape_text(text, font_size, &runs, wrap, None)
        .map(|l| l.into_vec())
        .unwrap_or_default();
    Shaped { lines, placeholder: empty }
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<(Shaped, Pixels)>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let line_height = window.line_height();
        if !self.field.read(cx).buf.multi_line {
            style.size.height = line_height.into();
            return (window.request_layout(style, [], cx), ());
        }
        if let Some(rows) = self.field.read(cx).rows {
            style.size.height = (line_height * rows as f32).into();
            return (window.request_layout(style, [], cx), ());
        }
        let field = self.field.clone();
        let id = window.request_measured_layout(style, move |known, available, window, cx| {
            let wrap = known.width.or(match available.width {
                AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let shaped = shape(field.read(cx), wrap, window, cx);
            let rows: usize = shaped.lines.iter().map(|l| l.wrap_boundaries.len() + 1).sum();
            let widest = shaped.lines.iter().map(|l| l.unwrapped_layout.width).fold(Pixels::ZERO, |a, b| if b > a { b } else { a });
            size(wrap.unwrap_or(widest), line_height * rows.max(1) as f32)
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let field = self.field.read(cx);
        let wrap = field.buf.multi_line.then_some(bounds.size.width);
        Some((shape(field, wrap, window, cx), window.line_height()))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some((shaped, line_height)) = prepaint.take() else { return };
        let field = self.field.read(cx);
        let focus = field.focus.clone();
        let focused = focus.is_focused(window);
        let selection = field.buf.selection();
        let (sel_a, sel_b, head) = (field.display(selection.start), field.display(selection.end), field.display(field.buf.head()));
        let caret_on = focused && selection.is_empty() && field.caret.visible();
        let multi_line = field.buf.multi_line;

        let mut scroll_x = if multi_line { Pixels::ZERO } else { field.scroll_x };
        let mut frame = Frame::new(shaped.lines, bounds.origin, line_height);
        frame.view_height = bounds.size.height;
        let mut scroll_y = Pixels::ZERO;
        if field.rows.is_some() {
            let max = (line_height * frame.rows.len() as f32 - bounds.size.height).max(Pixels::ZERO);
            scroll_y = field.scroll_y.clamp(Pixels::ZERO, max);
            if field.reveal && !shaped.placeholder {
                let top = frame.rows[frame.row_of(head)].y;
                if top < scroll_y {
                    scroll_y = top;
                } else if top + line_height > scroll_y + bounds.size.height {
                    scroll_y = (top + line_height - bounds.size.height).clamp(Pixels::ZERO, max);
                }
            }
            frame.origin.y -= scroll_y;
        }
        if !multi_line {
            let caret_x = if shaped.placeholder { Pixels::ZERO } else { frame.caret(head).origin.x - bounds.origin.x };
            let width = frame.lines.first().map_or(Pixels::ZERO, |l| l.unwrapped_layout.width);
            let room = (bounds.size.width - px(1.5)).max(Pixels::ZERO);
            if caret_x - scroll_x > room {
                scroll_x = caret_x - room;
            } else if caret_x < scroll_x {
                scroll_x = caret_x;
            }
            scroll_x = scroll_x.min((width - room).max(Pixels::ZERO)).max(Pixels::ZERO);
            frame.origin.x -= scroll_x;
        }

        window.handle_input(&focus, ElementInputHandler::new(bounds, self.field.clone()), cx);
        let selection_color = theme(cx).mix.selection;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if focused && !shaped.placeholder {
                for rect in frame.selection_rects(sel_a..sel_b) {
                    window.paint_quad(fill(rect, selection_color));
                }
            }
            let mut y = frame.origin.y;
            for line in &frame.lines {
                let _ = line.paint(point(frame.origin.x, y), line_height, TextAlign::Left, None, window, cx);
                y += line_height * (line.wrap_boundaries.len() + 1) as f32;
            }
            if caret_on {
                let at = if shaped.placeholder { 0 } else { head };
                let caret = frame.caret(at);
                window.paint_quad(fill(caret, window.text_style().color));
            }
        });

        self.field.update(cx, |f, _| {
            f.scroll_x = scroll_x;
            f.scroll_y = scroll_y;
            f.reveal = false;
            f.frame = Some(frame);
        });
    }
}
