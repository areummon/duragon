//! IME and text input (`EntityInputHandler`) for `NoteEditor` (design 3.5).
//!
//! The IME text space is the textblock holding the selection head, in UTF-16 code units over its
//! rendered text (inline atoms as U+FFFC, 1 UTF-16 unit = 1 doc position).
use std::ops::Range;

use duragon_editor::{Node, Origin, Pos, Selection};
use gpui_kit::{Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window};

use super::view::NoteEditor;

/// Bidirectional UTF-16 ↔ document `Pos` mapping for one textblock.
struct TextblockSpace {
    text: String,
    /// `(utf16_offset, utf8_byte_offset, doc_pos)` at every character boundary plus the end.
    entries: Vec<(usize, usize, Pos)>,
}

impl TextblockSpace {
    fn for_doc(doc: &Node, head: Pos) -> Option<Self> {
        let r = doc.resolve(head).ok()?;
        let parent = r.parent();
        if !parent.is_textblock() {
            return None;
        }
        let mut text = String::new();
        let mut entries = Vec::new();
        let mut utf16 = 0usize;
        let mut pos = r.start(r.depth());
        for child in parent.children() {
            if let Some(t) = child.text() {
                for (bi, ch) in t.char_indices() {
                    entries.push((utf16, text.len(), Pos::new(pos + bi as u32)));
                    text.push(ch);
                    utf16 += ch.len_utf16();
                }
                pos += t.len() as u32;
            } else {
                entries.push((utf16, text.len(), Pos::new(pos)));
                text.push('\u{FFFC}');
                utf16 += 1;
                pos += child.size();
            }
        }
        entries.push((utf16, text.len(), Pos::new(pos)));
        Some(Self { text, entries })
    }

    fn utf16_len(&self) -> usize {
        self.entries.last().map_or(0, |e| e.0)
    }

    fn start_pos(&self) -> Pos {
        self.entries.first().map_or(Pos::new(0), |e| e.2)
    }

    fn end_pos(&self) -> Pos {
        self.entries.last().map_or(Pos::new(0), |e| e.2)
    }

    fn pos_to_utf16(&self, pos: Pos) -> usize {
        let clamped = pos.clamp(self.start_pos(), self.end_pos());
        match self.entries.binary_search_by_key(&clamped, |e| e.2) {
            Ok(i) => self.entries[i].0,
            Err(i) => self.entries.get(i).or_else(|| self.entries.last()).map_or(0, |e| e.0),
        }
    }

    fn utf16_to_pos(&self, utf16: usize) -> Pos {
        let clamped = utf16.min(self.utf16_len());
        match self.entries.binary_search_by_key(&clamped, |e| e.0) {
            Ok(i) => self.entries[i].2,
            Err(i) => {
                // Clamp to nearest lower char boundary if inside a surrogate pair.
                let idx = i.saturating_sub(1);
                self.entries.get(idx).map_or_else(|| self.end_pos(), |e| e.2)
            }
        }
    }

    fn utf16_to_utf8(&self, utf16: usize) -> (usize, usize) {
        let clamped = utf16.min(self.utf16_len());
        match self.entries.binary_search_by_key(&clamped, |e| e.0) {
            Ok(i) => (self.entries[i].0, self.entries[i].1),
            Err(i) => {
                let idx = i.saturating_sub(1);
                let e = self.entries.get(idx).or_else(|| self.entries.last());
                e.map_or((0, 0), |e| (e.0, e.1))
            }
        }
    }
}

fn utf16_offset_to_utf8(s: &str, utf16: usize) -> usize {
    let mut u16_acc = 0;
    for (bi, ch) in s.char_indices() {
        if u16_acc >= utf16 {
            return bi;
        }
        u16_acc += ch.len_utf16();
    }
    s.len()
}

impl EntityInputHandler for NoteEditor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let space = TextblockSpace::for_doc(&self.state.doc, self.state.selection.head(&self.state.doc))?;
        let (adj_start, b_start) = space.utf16_to_utf8(range.start);
        let (adj_end, b_end) = space.utf16_to_utf8(range.end);
        let (b_start, b_end) = (b_start.min(b_end), b_end.max(b_start));
        *adjusted_range = Some(adj_start.min(adj_end)..adj_start.max(adj_end));
        Some(space.text[b_start..b_end].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let doc = &self.state.doc;
        let sel = self.state.selection;
        let head = sel.head(doc);
        let space = TextblockSpace::for_doc(doc, head)?;
        let from = space.pos_to_utf16(sel.from(doc));
        let to = space.pos_to_utf16(sel.to(doc));
        let reversed = sel.anchor() > head;
        Some(UTF16Selection { range: from..to, reversed })
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        let marked = self.marked_range.as_ref()?;
        let space = TextblockSpace::for_doc(&self.state.doc, self.state.selection.head(&self.state.doc))?;
        let start = space.pos_to_utf16(marked.start);
        let end = space.pos_to_utf16(marked.end);
        Some(start..end)
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.take().is_some() {
            self.composition_id += 1;
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vim_blocks_text_input(cx) {
            return;
        }
        let doc = &self.state.doc;
        let sel = self.state.selection;
        let was_marked = self.marked_range.take();

        let (from, to) = if let Some(r) = range {
            if let Some(space) = TextblockSpace::for_doc(doc, sel.head(doc)) {
                (space.utf16_to_pos(r.start), space.utf16_to_pos(r.end))
            } else {
                (sel.from(doc), sel.to(doc))
            }
        } else if let Some(m) = was_marked.as_ref() {
            (m.start, m.end)
        } else {
            (sel.from(doc), sel.to(doc))
        };

        if was_marked.is_some() {
            let mut tr = self.state.tr(Origin::Composition, self.now_ms());
            tr.set_composition(self.composition_id);
            self.composition_id += 1;
            if tr.insert_text(text, Some((from, to))).is_ok() && (tr.doc_changed() || tr.selection_set()) {
                self.dispatch(tr, cx);
            } else {
                cx.notify();
            }
        } else if let Some(tr) = duragon_editor::input_rules::on_text(&self.state, text, Some((from, to)), self.now_ms()) {
            self.dispatch(tr, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vim_blocks_text_input(cx) {
            return;
        }
        let doc = &self.state.doc;
        let sel = self.state.selection;
        if self.marked_range.is_none() {
            self.composition_id += 1;
        }
        let (from, to) = if let Some(r) = range {
            if let Some(space) = TextblockSpace::for_doc(doc, sel.head(doc)) {
                (space.utf16_to_pos(r.start), space.utf16_to_pos(r.end))
            } else {
                (sel.from(doc), sel.to(doc))
            }
        } else if let Some(m) = self.marked_range.as_ref() {
            (m.start, m.end)
        } else {
            (sel.from(doc), sel.to(doc))
        };

        let mut tr = self.state.tr(Origin::Composition, self.now_ms());
        tr.set_composition(self.composition_id);
        if tr.insert_text(new_text, Some((from, to))).is_err() {
            return;
        }

        let new_end = Pos::new(from.get() + new_text.len() as u32);
        if new_text.is_empty() {
            self.marked_range = None;
        } else {
            self.marked_range = Some(from..new_end);
        }

        if let Some(rel) = new_selected_range {
            let a = Pos::new(from.get() + utf16_offset_to_utf8(new_text, rel.start) as u32);
            let h = Pos::new(from.get() + utf16_offset_to_utf8(new_text, rel.end) as u32);
            tr.set_selection(Selection::new(a, h));
        } else {
            tr.set_selection(Selection::cursor(new_end));
        }

        self.dispatch(tr, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let space = TextblockSpace::for_doc(&self.state.doc, self.state.selection.head(&self.state.doc))?;
        let start = space.utf16_to_pos(range_utf16.start);
        let end = space.utf16_to_pos(range_utf16.end);
        let geo = self.geometry.borrow();
        if start < end {
            geo.line_rects(start..end).into_iter().next().or_else(|| geo.caret(start))
        } else {
            geo.caret(start)
        }
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let pos = self.geometry.borrow().pos_at(point)?;
        let space = TextblockSpace::for_doc(&self.state.doc, self.state.selection.head(&self.state.doc))?;
        Some(space.pos_to_utf16(pos))
    }

    fn text_length_utf16(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        TextblockSpace::for_doc(&self.state.doc, self.state.selection.head(&self.state.doc))
            .map(|s| s.utf16_len())
    }
}
