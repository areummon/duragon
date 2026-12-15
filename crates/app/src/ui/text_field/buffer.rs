//! The text, selection and composition of one [`super::TextField`], with the editing rules of a native
//! `<input>` / `<textarea>`: grapheme steps, word steps, `maxlength` in UTF-16 units, and newline stripping
//! for single-line fields. Offsets are UTF-8 byte offsets on character boundaries.
use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Back,
    Forward,
}

/// What the last undo step was, so the next edit knows whether it continues it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Typing,
    Deleting(Dir),
    Other,
}

/// The text and selection as they were before an edit.
#[derive(Clone, Debug)]
struct Snapshot {
    text: String,
    selection: Range<usize>,
    reversed: bool,
}

const UNDO_DEPTH: usize = 200;

#[derive(Default, Clone, Debug)]
pub struct Buffer {
    text: String,
    /// Always `start <= end`; `reversed` says the caret (head) is at `start`.
    selection: Range<usize>,
    reversed: bool,
    /// The IME composition, a range of `text`.
    marked: Option<Range<usize>>,
    pub multi_line: bool,
    /// Like `maxlength`: the most UTF-16 code units the text may hold.
    pub max_len: Option<usize>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// The last edit and where it left the caret: a typed character or a Backspace that starts there joins it.
    last: Option<(Step, usize)>,
}

impl Buffer {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    pub fn reversed(&self) -> bool {
        self.reversed
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    pub fn head(&self) -> usize {
        if self.reversed { self.selection.start } else { self.selection.end }
    }

    fn anchor(&self) -> usize {
        if self.reversed { self.selection.end } else { self.selection.start }
    }

    /// Replaces everything, caret at the end. The cap does not apply: like setting `value`, it is not typing.
    pub fn set_text(&mut self, text: &str) {
        self.text = self.clean(text);
        self.undo.clear();
        self.redo.clear();
        self.last = None;
        let end = self.text.len();
        self.selection = end..end;
        self.reversed = false;
        self.marked = None;
    }

    pub fn set_marked(&mut self, marked: Option<Range<usize>>) {
        self.marked = marked.filter(|r| !r.is_empty());
    }

    fn clean(&self, text: &str) -> String {
        if self.multi_line {
            text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            text.chars().filter(|c| *c != '\n' && *c != '\r').collect()
        }
    }

    /// Puts the caret at `offset`, or extends the selection to it.
    pub fn select_to(&mut self, offset: usize, extend: bool) {
        let offset = self.boundary(offset);
        let anchor = if extend { self.anchor() } else { offset };
        self.reversed = offset < anchor;
        self.selection = anchor.min(offset)..anchor.max(offset);
    }

    pub fn select_range(&mut self, range: Range<usize>) {
        let (a, b) = (self.boundary(range.start), self.boundary(range.end));
        self.selection = a.min(b)..a.max(b);
        self.reversed = false;
    }

    pub fn select_all(&mut self) {
        self.selection = 0..self.text.len();
        self.reversed = false;
    }

    fn boundary(&self, offset: usize) -> usize {
        let mut o = offset.min(self.text.len());
        while !self.text.is_char_boundary(o) {
            o -= 1;
        }
        o
    }

    pub fn grapheme_step(&self, from: usize, dir: Dir) -> usize {
        match dir {
            Dir::Back => self.text[..from].grapheme_indices(true).next_back().map_or(0, |(i, _)| i),
            Dir::Forward => self.text[from..].graphemes(true).next().map_or(from, |g| from + g.len()),
        }
    }

    /// The editor's word step (`duragon_editor::commands::step_word_pos`): skip spaces, then one run of a class.
    pub fn word_step(&self, from: usize, dir: Dir) -> usize {
        match dir {
            Dir::Back => {
                let mut chars = self.text[..from].char_indices().rev().peekable();
                while chars.next_if(|(_, c)| class(*c) == Class::Space).is_some() {}
                let Some(&(_, first)) = chars.peek() else { return 0 };
                let cls = class(first);
                let mut at = from;
                while let Some((i, _)) = chars.next_if(|(_, c)| class(*c) == cls) {
                    at = i;
                }
                at.min(from)
            }
            Dir::Forward => {
                let rest = &self.text[from..];
                let mut chars = rest.char_indices().peekable();
                while chars.next_if(|(_, c)| class(*c) == Class::Space).is_some() {}
                if let Some(&(_, first)) = chars.peek() {
                    let cls = class(first);
                    while chars.next_if(|(_, c)| class(*c) == cls).is_some() {}
                }
                chars.peek().map_or(self.text.len(), |(i, _)| from + i)
            }
        }
    }

    /// The start or end of the logical line holding `from`.
    pub fn line_edge(&self, from: usize, dir: Dir) -> usize {
        match dir {
            Dir::Back => self.text[..from].rfind('\n').map_or(0, |i| i + 1),
            Dir::Forward => self.text[from..].find('\n').map_or(self.text.len(), |i| from + i),
        }
    }

    /// Collapses or moves the caret one step. A selection collapses to its edge on a plain character step.
    pub fn step(&mut self, target: usize, dir: Dir, extend: bool, by_char: bool) {
        if !extend && by_char && !self.selection.is_empty() {
            let edge = if dir == Dir::Back { self.selection.start } else { self.selection.end };
            self.select_to(edge, false);
        } else {
            self.select_to(target, extend);
        }
    }

    /// Deletes the selection, or from the caret to `target` when it is empty. Returns whether text changed.
    pub fn delete_to(&mut self, target: usize) -> bool {
        let range = if self.selection.is_empty() {
            let h = self.head();
            h.min(target)..h.max(target)
        } else {
            self.selection.clone()
        };
        if range.is_empty() {
            return false;
        }
        let by_char = self.selection.is_empty().then(|| if range.end == self.head() { Dir::Back } else { Dir::Forward });
        self.record(by_char.map_or(Step::Other, Step::Deleting), true);
        self.replace(range, "");
        true
    }

    /// Typing or pasting: replaces `range` (or the composition, or the selection) with `text`, cut to the cap.
    /// Returns whether text changed.
    pub fn insert(&mut self, range: Option<Range<usize>>, text: &str) -> bool {
        let composing = self.marked.is_some();
        let range = range.or_else(|| self.marked.clone()).unwrap_or_else(|| self.selection.clone());
        let text = self.fit(&range, &self.clean(text));
        self.marked = None;
        if range.is_empty() && text.is_empty() {
            return false;
        }
        if !composing {
            let mut chars = text.chars();
            let typed = chars.next().is_some_and(|c| chars.next().is_none() && c != '\n');
            let new_word = typed && !text.starts_with(char::is_whitespace) && self.text[..range.start].ends_with(char::is_whitespace);
            self.record(if typed { Step::Typing } else { Step::Other }, range.is_empty() && !new_word);
        }
        self.replace(range, &text);
        true
    }

    /// The IME's in-progress text: replaces the composition (or `range`, or the selection) and marks it.
    /// `selected` is relative to `text`, in UTF-16 units.
    pub fn compose(&mut self, range: Option<Range<usize>>, text: &str, selected: Option<Range<usize>>) {
        if self.marked.is_none() {
            self.record(Step::Other, false);
        }
        let range = range.or_else(|| self.marked.clone()).unwrap_or_else(|| self.selection.clone());
        let start = range.start;
        self.replace(range, text);
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        if let Some(sel) = selected {
            let a = start + utf8_of_utf16(text, sel.start);
            let b = start + utf8_of_utf16(text, sel.end);
            self.selection = a.min(b)..a.max(b);
            self.reversed = false;
        }
    }

    fn fit(&self, replacing: &Range<usize>, text: &str) -> String {
        let Some(max) = self.max_len else { return text.to_string() };
        let kept = utf16_len(&self.text) - utf16_len(&self.text[replacing.clone()]);
        let mut room = max.saturating_sub(kept);
        let mut out = String::new();
        for c in text.chars() {
            if c.len_utf16() > room {
                break;
            }
            room -= c.len_utf16();
            out.push(c);
        }
        out
    }

    fn replace(&mut self, range: Range<usize>, text: &str) {
        self.text.replace_range(range.clone(), text);
        let caret = range.start + text.len();
        self.selection = caret..caret;
        self.reversed = false;
        if let Some((_, end)) = &mut self.last {
            *end = caret;
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { text: self.text.clone(), selection: self.selection.clone(), reversed: self.reversed }
    }

    /// Opens an undo step before an edit, unless the edit `joins` the previous one: the same kind, the caret where
    /// that left it. Typing joins by words, as in a browser's field.
    fn record(&mut self, step: Step, joins: bool) {
        let caret = self.selection.clone();
        if joins && self.last.is_some_and(|(s, end)| s == step && caret == (end..end)) {
            return;
        }
        let before = self.snapshot();
        self.undo.push(before);
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.last = Some((step, 0));
    }

    /// Steps back through the edits, or forward again. Returns whether the text or selection changed.
    pub fn undo(&mut self, forward: bool) -> bool {
        let Some(target) = (if forward { self.redo.pop() } else { self.undo.pop() }) else { return false };
        let now = self.snapshot();
        if forward { self.undo.push(now) } else { self.redo.push(now) }
        self.text = target.text;
        self.selection = target.selection;
        self.reversed = target.reversed;
        self.marked = None;
        self.last = None;
        true
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection.clone()]
    }

    pub fn to_utf16(&self, offset: usize) -> usize {
        utf16_len(&self.text[..offset.min(self.text.len())])
    }

    pub fn from_utf16(&self, units: usize) -> usize {
        utf8_of_utf16(&self.text, units)
    }
}

pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// The byte offset in `s` after `units` UTF-16 code units, clamped to a character boundary.
pub fn utf8_of_utf16(s: &str, units: usize) -> usize {
    let mut seen = 0;
    for (i, c) in s.char_indices() {
        if seen >= units {
            return i;
        }
        seen += c.len_utf16();
    }
    s.len()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Punct,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buf(text: &str) -> Buffer {
        let mut b = Buffer::default();
        b.set_text(text);
        b
    }

    #[test]
    fn word_steps_skip_spaces_then_one_run() {
        let b = buf("see the cat.");
        assert_eq!(b.word_step(12, Dir::Back), 11, "the period is its own run");
        assert_eq!(b.word_step(11, Dir::Back), 8);
        assert_eq!(b.word_step(8, Dir::Back), 4);
        assert_eq!(b.word_step(0, Dir::Forward), 3);
        assert_eq!(b.word_step(3, Dir::Forward), 7);
    }

    #[test]
    fn a_cap_cuts_typed_and_pasted_text_in_utf16_units() {
        let mut b = buf("ab");
        b.max_len = Some(4);
        assert!(b.insert(None, "🙂x"));
        assert_eq!(b.text(), "ab🙂", "the emoji is two units, the x does not fit");
        assert!(!b.insert(None, "y"));
        b.select_range(0..1);
        assert!(b.insert(None, "zz"));
        assert_eq!(b.text(), "zb🙂", "replacing frees only the selected unit");
    }

    #[test]
    fn single_line_drops_newlines_like_an_input() {
        let mut b = buf("");
        b.insert(None, "one\ntwo\r\n");
        assert_eq!(b.text(), "onetwo");
        let mut m = Buffer { multi_line: true, ..Buffer::default() };
        m.insert(None, "one\r\ntwo");
        assert_eq!(m.text(), "one\ntwo");
    }

    #[test]
    fn composition_replaces_itself_then_commits() {
        let mut b = buf("A");
        b.compose(None, "k", None);
        b.compose(None, "か", Some(1..1));
        assert_eq!((b.text(), b.marked()), ("Aか", Some(1..4)));
        b.insert(None, "漢");
        assert_eq!((b.text(), b.marked(), b.selection()), ("A漢", None, 4..4));
    }
}
