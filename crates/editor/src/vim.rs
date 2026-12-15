//! Pure Vim mode state machine (design 3.2, spec 7.10, `src/lib/editor/vim.svelte.ts`,
//! `src/lib/editor/vim-motions.ts`).
//!
//! No GPUI dependency. Vertical visual-line motions (`j`/`k`) go through [`VisualLines`], which
//! `FrameGeometry` implements in `duragon-app` and tests can stub with fixed-width geometry.
use std::cell::RefCell;

use crate::node::Node;
use crate::pos::{Pos, ResolvedPos};
use crate::schema::{Kind, MarkSet, NodeType};
use crate::state::{at_start, near, near_at, EditorState, Selection};
use crate::tx::{Origin, Transaction};

/// Geometry port for visual-line vertical motions (`j`/`k`).
pub trait VisualLines {
    /// Steps one visual line up from `pos`, returning `(target_pos, goal_x)`.
    fn up(&self, pos: Pos, goal_x: Option<f32>) -> Option<(Pos, f32)>;
    /// Steps one visual line down from `pos`, returning `(target_pos, goal_x)`.
    fn down(&self, pos: Pos, goal_x: Option<f32>) -> Option<(Pos, f32)>;
    /// Start of the visual line containing `pos`.
    fn line_start(&self, pos: Pos) -> Pos;
    /// End of the visual line containing `pos`.
    fn line_end(&self, pos: Pos) -> Pos;
}

/// Fallback [`VisualLines`] with no wrapped-line geometry (block-level `j`/`k`).
pub struct NoVisualLines;

impl VisualLines for NoVisualLines {
    fn up(&self, _: Pos, _: Option<f32>) -> Option<(Pos, f32)> {
        None
    }
    fn down(&self, _: Pos, _: Option<f32>) -> Option<(Pos, f32)> {
        None
    }
    fn line_start(&self, pos: Pos) -> Pos {
        pos
    }
    fn line_end(&self, pos: Pos) -> Pos {
        pos
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum VimMode {
    #[default]
    Normal,
    Insert,
    Visual,
}

impl VimMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Insert => "INSERT",
            Self::Visual => "VISUAL",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Pending {
    #[default]
    None,
    G,
    D,
    C,
    Y,
    Z,
}

impl Pending {
    pub const fn label(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::G => Some("g"),
            Self::D => Some("d"),
            Self::C => Some("c"),
            Self::Y => Some("y"),
            Self::Z => Some("z"),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Yank {
    pub text: String,
    pub linewise: bool,
}

/// Normalized key event fed into [`Vim::key`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VimKey {
    /// Case-sensitive single printable char (e.g. `"g"`, `"G"`, `"$"`, `"/"`, `"["`) or
    /// standard named key (`"Escape"`, `"Backspace"`, `"Delete"`, `"Enter"`, `"Tab"`,
    /// `"ArrowLeft"`, `"ArrowRight"`, `"ArrowUp"`, `"ArrowDown"`, `"Home"`, `"End"`,
    /// `"PageUp"`, `"PageDown"`, `"Shift"`, `"Control"`, `"Alt"`, `"Meta"`, `"CapsLock"`, `"Dead"`).
    pub key: String,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

impl VimKey {
    pub fn plain(key: impl Into<String>) -> Self {
        Self { key: key.into(), ctrl: false, alt: false, meta: false }
    }

    pub fn ctrl(key: impl Into<String>) -> Self {
        Self { key: key.into(), ctrl: true, alt: false, meta: false }
    }
}

/// Context surrounding a Vim key event.
pub struct VimEnv<'a> {
    pub time_ms: u64,
    pub lines: &'a dyn VisualLines,
    pub composing: bool,
    pub inline_menu_open: bool,
    pub find_open: bool,
    pub has_find_query: bool,
}

impl<'a> VimEnv<'a> {
    pub fn new(time_ms: u64, lines: &'a dyn VisualLines) -> Self {
        Self {
            time_ms,
            lines,
            composing: false,
            inline_menu_open: false,
            find_open: false,
            has_find_query: false,
        }
    }
}

/// App-level intents triggered by Duragon Vim bindings (`spec 7.10`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum AppIntent {
    OpenFind,
    FindNext,
    FindPrev,
    ClearFindHighlights,
    ToggleChat,
    OpenCustomize,
    ToggleWeb,
    ToggleVoice,
    ToggleReading,
    ToggleJustMyWords,
    Yank(String),
}

/// Result of processing one keystroke through [`Vim::key`].
#[derive(Debug)]
pub enum VimOutcome {
    /// Apply `tr` to the editor state; if `yank` is `Some`, also write it to the system clipboard.
    Edit { tr: Box<Transaction>, yank: Option<String> },
    /// Dispatch an app-level intent (e.g. `gc`, `/`, `za`, `yy` clipboard write).
    App(AppIntent),
    /// Key was consumed with no document transaction (mode switch, pending key, swallowed key).
    Handled,
    /// Key was not handled by Vim; pass through to standard editor / app handlers.
    Pass,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operator {
    Delete,
    Change,
    Yank,
}

thread_local! {
    /// One register for every note, like `yankRegister` in `vim.svelte.ts`.
    static REGISTER: RefCell<Option<Yank>> = const { RefCell::new(None) };
}

#[derive(Clone, Debug, Default)]
pub struct Vim {
    pub mode: VimMode,
    pub pending: Pending,
}

impl Vim {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self, mode: VimMode) {
        self.mode = mode;
        self.pending = Pending::None;
    }

    pub fn register(&self) -> Option<Yank> {
        REGISTER.with_borrow(Clone::clone)
    }

    fn set_register(&mut self, text: String, linewise: bool) -> String {
        let clip = text.clone();
        REGISTER.with_borrow_mut(|r| *r = Some(Yank { text, linewise }));
        clip
    }

    /// Processes a single key event against `state` and `env`.
    pub fn key(&mut self, key: &VimKey, state: &EditorState, env: &VimEnv<'_>) -> VimOutcome {
        if env.composing || env.inline_menu_open {
            return VimOutcome::Pass;
        }
        let k = key.key.as_str();
        if is_modifier_key(k) {
            return VimOutcome::Pass;
        }

        if key.meta || key.ctrl || key.alt {
            if key.ctrl && !key.meta && !key.alt {
                if k == "r" && self.mode == VimMode::Normal {
                    self.pending = Pending::None;
                    return match state.redo_tr(env.time_ms) {
                        Some(tr) => VimOutcome::Edit { tr: Box::new(tr), yank: None },
                        None => VimOutcome::Handled,
                    };
                }
                if k == "[" && matches!(self.mode, VimMode::Insert | VimMode::Visual) {
                    return self.exit_to_normal(state, env.time_ms);
                }
            }
            return VimOutcome::Pass;
        }

        if k == "Escape" {
            if matches!(self.mode, VimMode::Insert | VimMode::Visual) {
                return self.exit_to_normal(state, env.time_ms);
            }
            if self.pending != Pending::None {
                self.pending = Pending::None;
                return VimOutcome::Handled;
            }
            if !env.find_open && env.has_find_query {
                return VimOutcome::App(AppIntent::ClearFindHighlights);
            }
            return VimOutcome::Pass;
        }

        match self.mode {
            VimMode::Insert => VimOutcome::Pass,
            VimMode::Visual => self.handle_visual(k, state, env),
            VimMode::Normal => self.handle_normal(k, state, env),
        }
    }

    fn exit_to_normal(&mut self, state: &EditorState, time_ms: u64) -> VimOutcome {
        let prev = self.mode;
        self.mode = VimMode::Normal;
        self.pending = Pending::None;
        let doc = &state.doc;
        let sel = state.selection;
        let target = match prev {
            VimMode::Insert => {
                let from = sel.from(doc);
                match doc.resolve(from) {
                    Ok(r) if r.depth() > 0 && r.parent_offset > 0 => prev_char_pos(&r),
                    _ => from,
                }
            }
            VimMode::Visual => sel.head(doc),
            VimMode::Normal => return VimOutcome::Handled,
        };
        move_cursor_outcome(state, target, time_ms)
    }

    fn handle_visual(&mut self, k: &str, state: &EditorState, env: &VimEnv<'_>) -> VimOutcome {
        if self.pending == Pending::G {
            self.pending = Pending::None;
            if k == "g" {
                return extend_visual_outcome(state, top_of_doc(&state.doc), env.time_ms);
            }
            return VimOutcome::Handled;
        }
        if k == "g" {
            self.pending = Pending::G;
            return VimOutcome::Handled;
        }
        if k == "v" {
            return self.exit_to_normal(state, env.time_ms);
        }

        let head = state.selection.head(&state.doc);
        if let Some(target) = resolve_motion(state, head, k, env.lines) {
            return extend_visual_outcome(state, target, env.time_ms);
        }

        let op = match k {
            "d" | "x" => Some(Operator::Delete),
            "c" => Some(Operator::Change),
            "y" => Some(Operator::Yank),
            _ => None,
        };
        if let Some(op) = op {
            let from = state.selection.from(&state.doc);
            let to = state.selection.to(&state.doc);
            return self.apply_operator(state, op, from, to, env.time_ms);
        }

        if is_pass_through_key(k) {
            return VimOutcome::Pass;
        }
        if is_swallowed_key(k) {
            return VimOutcome::Handled;
        }
        VimOutcome::Pass
    }

    fn handle_normal(&mut self, k: &str, state: &EditorState, env: &VimEnv<'_>) -> VimOutcome {
        if self.pending != Pending::None {
            let pending = self.pending;
            self.pending = Pending::None;
            return self.handle_pending(pending, k, state, env.time_ms);
        }

        match k {
            "g" => {
                self.pending = Pending::G;
                return VimOutcome::Handled;
            }
            "d" => {
                self.pending = Pending::D;
                return VimOutcome::Handled;
            }
            "c" => {
                self.pending = Pending::C;
                return VimOutcome::Handled;
            }
            "y" => {
                self.pending = Pending::Y;
                return VimOutcome::Handled;
            }
            "z" => {
                self.pending = Pending::Z;
                return VimOutcome::Handled;
            }
            _ => {}
        }

        let doc = &state.doc;
        let sel = state.selection;
        let from = sel.from(doc);
        let to = sel.to(doc);
        let Ok(r) = doc.resolve(from) else {
            return VimOutcome::Handled;
        };
        let end = Pos::new(r.end(r.depth()));

        match k {
            "i" => {
                if r.depth() == 0 {
                    let Some(target) = nearest_textblock_pos(doc, from, -1) else {
                        return VimOutcome::Handled;
                    };
                    self.mode = VimMode::Insert;
                    return move_cursor_outcome(state, target, env.time_ms);
                }
                self.mode = VimMode::Insert;
                return VimOutcome::Handled;
            }
            "a" => {
                let target = if r.depth() == 0 {
                    let Some(t) = nearest_textblock_pos(doc, to, 1) else {
                        return VimOutcome::Handled;
                    };
                    t
                } else {
                    next_char_pos(&r).min(end)
                };
                self.mode = VimMode::Insert;
                return move_cursor_outcome(state, target, env.time_ms);
            }
            "I" => {
                let target = if r.depth() == 0 {
                    let Some(t) = nearest_textblock_pos(doc, from, -1) else {
                        return VimOutcome::Handled;
                    };
                    doc.resolve(t).map(|rr| first_non_space_pos(&rr)).unwrap_or(t)
                } else {
                    first_non_space_pos(&r)
                };
                self.mode = VimMode::Insert;
                return move_cursor_outcome(state, target, env.time_ms);
            }
            "A" => {
                let target = if r.depth() == 0 {
                    let Some(t) = nearest_textblock_pos(doc, to, 1) else {
                        return VimOutcome::Handled;
                    };
                    doc.resolve(t).map(|rr| Pos::new(rr.end(rr.depth()))).unwrap_or(t)
                } else {
                    end
                };
                self.mode = VimMode::Insert;
                return move_cursor_outcome(state, target, env.time_ms);
            }
            "o" => return self.open_line(state, true, env.time_ms),
            "O" => return self.open_line(state, false, env.time_ms),
            "v" => {
                let target = if r.depth() == 0 {
                    let Some(t) = nearest_textblock_pos(doc, from, 1) else {
                        return VimOutcome::Handled;
                    };
                    t
                } else {
                    from
                };
                self.mode = VimMode::Visual;
                self.pending = Pending::None;
                return move_cursor_outcome(state, target, env.time_ms);
            }
            "x" => {
                if r.depth() == 0 {
                    return self.delete_depth_zero_node(state, env.time_ms);
                }
                if from < end {
                    let next = next_char_pos(&r);
                    return self.apply_operator(state, Operator::Delete, from, next, env.time_ms);
                }
                return VimOutcome::Handled;
            }
            "D" => {
                if r.depth() == 0 {
                    return VimOutcome::Handled;
                }
                return self.apply_operator(state, Operator::Delete, from, end, env.time_ms);
            }
            "C" => {
                if r.depth() == 0 {
                    return VimOutcome::Handled;
                }
                return self.apply_operator(state, Operator::Change, from, end, env.time_ms);
            }
            "p" => return self.paste_register(state, false, env.time_ms),
            "P" => return self.paste_register(state, true, env.time_ms),
            "u" => {
                return match state.undo_tr(env.time_ms) {
                    Some(tr) => VimOutcome::Edit { tr: Box::new(tr), yank: None },
                    None => VimOutcome::Handled,
                };
            }
            "/" => return VimOutcome::App(AppIntent::OpenFind),
            "n" => return VimOutcome::App(AppIntent::FindNext),
            "N" => return VimOutcome::App(AppIntent::FindPrev),
            _ => {}
        }

        if let Some(target) = resolve_motion(state, from, k, env.lines) {
            return move_cursor_outcome(state, target, env.time_ms);
        }

        if is_pass_through_key(k) {
            return VimOutcome::Pass;
        }
        if is_swallowed_key(k) {
            self.pending = Pending::None;
            return VimOutcome::Handled;
        }
        VimOutcome::Pass
    }

    fn handle_pending(&mut self, pending: Pending, k: &str, state: &EditorState, time_ms: u64) -> VimOutcome {
        let doc = &state.doc;
        let from = state.selection.from(doc);
        let Ok(r) = doc.resolve(from) else {
            return VimOutcome::Handled;
        };
        let end = Pos::new(r.end(r.depth()));

        match (pending, k) {
            (Pending::G, "g") => move_cursor_outcome(state, top_of_doc(doc), time_ms),
            (Pending::G, "c") => VimOutcome::App(AppIntent::ToggleChat),
            (Pending::G, "s") => VimOutcome::App(AppIntent::OpenCustomize),
            (Pending::G, "w") => VimOutcome::App(AppIntent::ToggleWeb),
            (Pending::G, "v") => VimOutcome::App(AppIntent::ToggleVoice),
            (Pending::G, "m") => VimOutcome::App(AppIntent::ToggleReading),
            (Pending::D, "d") => self.delete_current_block(state, time_ms),
            (Pending::D, "w") => {
                if r.depth() == 0 {
                    return VimOutcome::Handled;
                }
                let to = next_word_start(doc, from, false);
                self.apply_operator(state, Operator::Delete, from, to, time_ms)
            }
            (Pending::D, "$") => {
                if r.depth() == 0 {
                    return VimOutcome::Handled;
                }
                self.apply_operator(state, Operator::Delete, from, end, time_ms)
            }
            (Pending::C, "c") => self.change_current_block(state, time_ms),
            (Pending::C, "w") => {
                if r.depth() == 0 {
                    return VimOutcome::Handled;
                }
                let to = change_word_end(doc, from);
                self.apply_operator(state, Operator::Change, from, to, time_ms)
            }
            (Pending::C, "$") => {
                if r.depth() == 0 {
                    return VimOutcome::Handled;
                }
                self.apply_operator(state, Operator::Change, from, end, time_ms)
            }
            (Pending::Y, "y") => {
                if r.depth() == 0 {
                    return VimOutcome::Handled;
                }
                let clip = self.set_register(block_text_for_yank(r.parent()), true);
                VimOutcome::App(AppIntent::Yank(clip))
            }
            (Pending::Z, "a") => VimOutcome::App(AppIntent::ToggleJustMyWords),
            _ => VimOutcome::Handled,
        }
    }

    fn open_line(&mut self, state: &EditorState, below: bool, time_ms: u64) -> VimOutcome {
        let doc = &state.doc;
        let sel = state.selection;
        let from = sel.from(doc);
        let to = sel.to(doc);
        let Ok(r) = doc.resolve(from) else {
            return VimOutcome::Handled;
        };
        let in_title = r.depth() > 0 && matches!(r.parent().ty(), NodeType::Title);

        if !below && in_title {
            self.mode = VimMode::Insert;
            self.pending = Pending::None;
            return move_cursor_outcome(state, Pos::new(r.start(r.depth())), time_ms);
        }

        let title_size = doc.first_child().map_or(0, Node::size);
        let insert_pos = if r.depth() == 0 {
            title_size.max(if below { to.get() } else { from.get() })
        } else if below {
            if in_title { title_size } else { r.after(1) }
        } else {
            r.before(1)
        };

        let mut tr = state.tr(Origin::Vim, time_ms);
        let para = Node::branch(NodeType::Paragraph, Vec::new());
        if tr.insert(Pos::new(insert_pos), vec![para]).is_err() {
            return VimOutcome::Handled;
        }
        tr.set_selection(Selection::cursor(Pos::new(insert_pos + 1)));
        self.mode = VimMode::Insert;
        self.pending = Pending::None;
        VimOutcome::Edit { tr: Box::new(tr), yank: None }
    }

    fn delete_depth_zero_node(&mut self, state: &EditorState, time_ms: u64) -> VimOutcome {
        let doc = &state.doc;
        let from = state.selection.from(doc);
        let to = state.selection.to(doc);
        if to <= from {
            return VimOutcome::Handled;
        }
        let clip = self.set_register(text_between_for_yank(doc, from, to), true);
        let mut tr = state.tr(Origin::Vim, time_ms);
        if doc.child_count() <= 2 {
            let para = Node::branch(NodeType::Paragraph, Vec::new());
            if tr.replace_with(from, to, vec![para]).is_err() {
                return VimOutcome::Handled;
            }
            tr.set_selection(Selection::cursor(Pos::new(from.get() + 1)));
            return VimOutcome::Edit { tr: Box::new(tr), yank: Some(clip) };
        }
        if tr.delete(from, to).is_err() {
            return VimOutcome::Handled;
        }
        let target = Pos::new(from.get().min(tr.doc().content_size()));
        let sel = near_at(tr.doc(), target, 1);
        tr.set_selection(sel);
        VimOutcome::Edit { tr: Box::new(tr), yank: Some(clip) }
    }

    fn delete_current_block(&mut self, state: &EditorState, time_ms: u64) -> VimOutcome {
        let doc = &state.doc;
        let from = state.selection.from(doc);
        let Ok(r) = doc.resolve(from) else {
            return VimOutcome::Handled;
        };
        if r.depth() == 0 {
            return self.delete_depth_zero_node(state, time_ms);
        }
        let start = Pos::new(r.start(r.depth()));
        let end = Pos::new(r.end(r.depth()));
        let clip = self.set_register(block_text_for_yank(r.parent()), true);

        // Never delete the Title node; clear its text instead.
        if matches!(r.parent().ty(), NodeType::Title) {
            if end > start {
                let mut tr = state.tr(Origin::Vim, time_ms);
                if tr.delete(start, end).is_ok() {
                    return VimOutcome::Edit { tr: Box::new(tr), yank: Some(clip) };
                }
            }
            return VimOutcome::App(AppIntent::Yank(clip));
        }

        // Keep `title block+` invariant and Duragon's trailing LastLine valid.
        let is_trailing_last_line =
            r.depth() == 1 && r.index(0) + 1 == doc.child_count() && is_empty_line(r.parent());
        if is_trailing_last_line {
            return VimOutcome::App(AppIntent::Yank(clip));
        }

        let delete_depth = find_delete_depth(&r);
        if delete_depth == 1 && doc.child_count() <= 2 {
            if end > start {
                let mut tr = state.tr(Origin::Vim, time_ms);
                if tr.delete(start, end).is_ok() {
                    return VimOutcome::Edit { tr: Box::new(tr), yank: Some(clip) };
                }
            }
            return VimOutcome::App(AppIntent::Yank(clip));
        }

        let del_from = Pos::new(r.before(delete_depth));
        let del_to = Pos::new(r.after(delete_depth));
        let mut tr = state.tr(Origin::Vim, time_ms);
        if tr.delete(del_from, del_to).is_err() {
            return VimOutcome::App(AppIntent::Yank(clip));
        }
        let target = Pos::new(del_from.get().min(tr.doc().content_size()));
        let sel = near_at(tr.doc(), target, 1);
        tr.set_selection(sel);
        VimOutcome::Edit { tr: Box::new(tr), yank: Some(clip) }
    }

    fn change_current_block(&mut self, state: &EditorState, time_ms: u64) -> VimOutcome {
        let doc = &state.doc;
        let from = state.selection.from(doc);
        let Ok(r) = doc.resolve(from) else {
            return VimOutcome::Handled;
        };
        if r.depth() == 0 {
            return VimOutcome::Handled;
        }
        let start = Pos::new(r.start(r.depth()));
        let end = Pos::new(r.end(r.depth()));
        let clip = self.set_register(block_text_for_yank(r.parent()), true);
        self.mode = VimMode::Insert;
        self.pending = Pending::None;
        if end > start {
            let mut tr = state.tr(Origin::Vim, time_ms);
            if tr.delete(start, end).is_ok() {
                return VimOutcome::Edit { tr: Box::new(tr), yank: Some(clip) };
            }
        }
        VimOutcome::App(AppIntent::Yank(clip))
    }

    fn apply_operator(
        &mut self,
        state: &EditorState,
        op: Operator,
        from: Pos,
        to: Pos,
        time_ms: u64,
    ) -> VimOutcome {
        self.mode = if op == Operator::Change { VimMode::Insert } else { VimMode::Normal };
        self.pending = Pending::None;

        if to > from {
            let text = text_between_for_yank(&state.doc, from, to);
            let clip = self.set_register(text, false);
            if op != Operator::Yank {
                let mut tr = state.tr(Origin::Vim, time_ms);
                if tr.delete(from, to).is_ok() {
                    return VimOutcome::Edit { tr: Box::new(tr), yank: Some(clip) };
                }
                return VimOutcome::App(AppIntent::Yank(clip));
            }
            let mut tr = state.tr(Origin::Vim, time_ms);
            let sel = cursor_selection(&state.doc, from);
            tr.set_selection(sel);
            return VimOutcome::Edit { tr: Box::new(tr), yank: Some(clip) };
        }
        if op == Operator::Yank {
            return move_cursor_outcome(state, from, time_ms);
        }
        VimOutcome::Handled
    }

    fn paste_register(&mut self, state: &EditorState, before: bool, time_ms: u64) -> VimOutcome {
        let Some(reg) = self.register() else {
            return VimOutcome::Handled;
        };
        if reg.text.is_empty() && !reg.linewise {
            return VimOutcome::Handled;
        }
        let doc = &state.doc;
        let sel = state.selection;
        let from = sel.from(doc);
        let to = sel.to(doc);
        let Ok(r) = doc.resolve(from) else {
            return VimOutcome::Handled;
        };

        if reg.linewise {
            let in_title = r.depth() > 0 && matches!(r.parent().ty(), NodeType::Title);
            if before && in_title {
                return VimOutcome::Handled;
            }
            let title_size = doc.first_child().map_or(0, Node::size);
            let insert_pos = if r.depth() == 0 {
                title_size.max(if before { from.get() } else { to.get() })
            } else if before {
                r.before(1)
            } else if in_title {
                title_size
            } else {
                r.after(1)
            };
            let children = if reg.text.is_empty() {
                Vec::new()
            } else {
                vec![Node::new_text(&reg.text, MarkSet::default())]
            };
            let para = Node::branch(NodeType::Paragraph, children);
            let mut tr = state.tr(Origin::Vim, time_ms);
            if tr.insert(Pos::new(insert_pos), vec![para]).is_err() {
                return VimOutcome::Handled;
            }
            tr.set_selection(Selection::cursor(Pos::new(insert_pos + 1)));
            return VimOutcome::Edit { tr: Box::new(tr), yank: None };
        }

        if r.depth() == 0 {
            return VimOutcome::Handled;
        }
        let end = Pos::new(r.end(r.depth()));
        let at = if before { from } else { next_char_pos(&r).min(end) };
        let mut tr = state.tr(Origin::Vim, time_ms);
        if tr.insert_text(&reg.text, Some((at, at))).is_err() {
            return VimOutcome::Handled;
        }
        let last_len = reg.text.chars().next_back().map_or(0, char::len_utf8) as u32;
        let caret = Pos::new(at.get() + (reg.text.len() as u32).saturating_sub(last_len));
        tr.set_selection(Selection::cursor(caret));
        VimOutcome::Edit { tr: Box::new(tr), yank: None }
    }
}

// ----- Helpers: key classification -----

fn is_modifier_key(k: &str) -> bool {
    matches!(k, "Shift" | "Control" | "Alt" | "Meta" | "CapsLock" | "Dead")
}

fn is_pass_through_key(k: &str) -> bool {
    matches!(
        k,
        "ArrowLeft"
            | "ArrowRight"
            | "ArrowUp"
            | "ArrowDown"
            | "Home"
            | "End"
            | "PageUp"
            | "PageDown"
            | "Tab"
    )
}

fn is_swallowed_key(k: &str) -> bool {
    k.chars().count() == 1 || matches!(k, "Backspace" | "Delete" | "Enter")
}

fn is_empty_line(n: &Node) -> bool {
    n.ty().kind() == Kind::Paragraph && n.child_count() == 0
}

// ----- Helpers: selection and block structure -----

fn cursor_selection(doc: &Node, target: Pos) -> Selection {
    match doc.resolve(target) {
        Ok(r) if r.parent().ty().inline_content() => Selection::cursor(target),
        Ok(r) => near(&r, 1),
        Err(_) => near_at(doc, target, 1),
    }
}

fn move_cursor_outcome(state: &EditorState, target: Pos, time_ms: u64) -> VimOutcome {
    let sel = cursor_selection(&state.doc, target);
    let mut tr = state.tr(Origin::Vim, time_ms);
    tr.set_selection(sel);
    VimOutcome::Edit { tr: Box::new(tr), yank: None }
}

fn extend_visual_outcome(state: &EditorState, target: Pos, time_ms: u64) -> VimOutcome {
    let anchor = state.selection.anchor();
    let mut tr = state.tr(Origin::Vim, time_ms);
    tr.set_selection(Selection::new(anchor, target));
    VimOutcome::Edit { tr: Box::new(tr), yank: None }
}

fn find_delete_depth(r: &ResolvedPos) -> u32 {
    for d in (2..=r.depth()).rev() {
        let node = r.node(d);
        let parent = r.node(d - 1);
        if matches!(node.ty(), NodeType::ListItem) {
            if parent.child_count() > 1 {
                return d;
            }
        } else if parent.child_count() > 1
            && (!matches!(parent.ty(), NodeType::ListItem) || r.index(d - 1) > 0)
        {
            return d;
        }
    }
    1
}

// ----- Helpers: text extraction for yank -----

fn block_text_for_yank(node: &Node) -> String {
    let mut out = String::new();
    for child in node.children() {
        if let Some(t) = child.text() {
            out.push_str(t);
        } else {
            match child.ty() {
                NodeType::HardBreak => out.push('\n'),
                NodeType::NoteLink { title, .. } => out.push_str(title),
                _ => out.push_str(&block_text_for_yank(child)),
            }
        }
    }
    out
}

fn text_between_for_yank(doc: &Node, from: Pos, to: Pos) -> String {
    let mut out = String::new();
    let mut first_block = true;
    doc.nodes_between(from.get(), to.get(), &mut |node, pos, _parent, _index| {
        if let Some(t) = node.text() {
            let start = from.get().saturating_sub(pos) as usize;
            let end = to.get().saturating_sub(pos).min(t.len() as u32) as usize;
            if start < end && end <= t.len() {
                out.push_str(&t[start..end]);
            }
            return false;
        }
        if node.is_leaf() {
            if let NodeType::NoteLink { title, .. } = node.ty() {
                out.push_str(title);
            }
            return false;
        }
        if node.is_textblock() {
            if !first_block {
                out.push('\n');
            }
            first_block = false;
        }
        true
    });
    out
}

// ----- Helpers: UTF-8 safe textblock scanning & motions (`vim-motions.ts`) -----

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Space,
    Word,
    Punct,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Space
    } else if ch.is_ascii_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

struct TextblockSpan {
    start: Pos,
    end: Pos,
    node: Node,
}

fn collect_textblocks(doc: &Node) -> Vec<TextblockSpan> {
    let mut out = Vec::new();
    collect_textblocks_walk(doc, 0, &mut out);
    out
}

fn collect_textblocks_walk(node: &Node, base: u32, out: &mut Vec<TextblockSpan>) {
    let mut pos = base;
    for child in node.children() {
        if child.is_textblock() {
            let start = pos + 1;
            let end = start + child.content_size();
            out.push(TextblockSpan { start: Pos::new(start), end: Pos::new(end), node: child.clone() });
        } else if !child.is_leaf() {
            collect_textblocks_walk(child, pos + 1, out);
        }
        pos += child.size();
    }
}

fn adjacent_textblock(doc: &Node, pos: Pos, dir: i32) -> Option<TextblockSpan> {
    let blocks = collect_textblocks(doc);
    let idx = blocks.iter().position(|b| pos >= b.start && pos <= b.end);
    match idx {
        None => blocks.into_iter().next(),
        Some(i) => {
            let next = i as isize + dir as isize;
            if next >= 0 && (next as usize) < blocks.len() {
                Some(blocks.into_iter().nth(next as usize).unwrap())
            } else {
                None
            }
        }
    }
}

/// Logical characters in a textblock, each with its document `Pos`.
/// Inline atoms (`HardBreak`, `NoteLink`) appear as `'\u{FFFC}'` with size 1.
struct BlockChars {
    start: Pos,
    end: Pos,
    items: Vec<(char, Pos)>,
}

impl BlockChars {
    fn from_node(node: &Node, start: Pos) -> Self {
        let mut items = Vec::new();
        let mut p = start.get();
        for child in node.children() {
            if let Some(t) = child.text() {
                for (bi, ch) in t.char_indices() {
                    items.push((ch, Pos::new(p + bi as u32)));
                }
                p += t.len() as u32;
            } else {
                items.push(('\u{FFFC}', Pos::new(p)));
                p += child.size();
            }
        }
        Self { start, end: Pos::new(p), items }
    }

    fn from_resolved(r: &ResolvedPos) -> Self {
        Self::from_node(r.parent(), Pos::new(r.start(r.depth())))
    }

    fn index_of(&self, pos: Pos) -> usize {
        if pos >= self.end {
            return self.items.len();
        }
        match self.items.binary_search_by_key(&pos, |&(_, p)| p) {
            Ok(i) => i,
            Err(i) => i.min(self.items.len()),
        }
    }

    fn pos_at(&self, idx: usize) -> Pos {
        self.items.get(idx).map_or(self.end, |&(_, p)| p)
    }
}

fn prev_char_pos(r: &ResolvedPos) -> Pos {
    let bc = BlockChars::from_resolved(r);
    let idx = bc.index_of(r.pos);
    if idx == 0 { bc.start } else { bc.pos_at(idx - 1) }
}

fn next_char_pos(r: &ResolvedPos) -> Pos {
    let bc = BlockChars::from_resolved(r);
    let idx = bc.index_of(r.pos);
    if idx >= bc.items.len() { bc.end } else { bc.pos_at(idx + 1) }
}

fn first_non_space_pos(r: &ResolvedPos) -> Pos {
    if r.depth() == 0 {
        return r.pos;
    }
    let bc = BlockChars::from_resolved(r);
    bc.items.iter().find(|&&(ch, _)| !ch.is_whitespace()).map_or(bc.start, |&(_, p)| p)
}

fn nearest_textblock_pos(doc: &Node, pos: Pos, bias: i32) -> Option<Pos> {
    let near_sel = near_at(doc, pos, bias);
    if let Ok(r) = doc.resolve(near_sel.from(doc)) {
        if r.depth() > 0 {
            return Some(near_sel.from(doc));
        }
    }
    let blocks = collect_textblocks(doc);
    if blocks.is_empty() {
        return None;
    }
    if bias > 0 {
        return Some(blocks.iter().find(|b| b.start >= pos).unwrap_or(blocks.last().unwrap()).start);
    }
    for b in blocks.iter().rev() {
        if b.end <= pos {
            return Some(b.end);
        }
    }
    Some(blocks[0].start)
}

fn scan_word_in_block(bc: &BlockChars, start_idx: isize, dir: isize) -> Option<usize> {
    let len = bc.items.len() as isize;
    let in_bounds = |i: isize| i >= 0 && i < len;
    let mut i = start_idx;
    while in_bounds(i) && char_class(bc.items[i as usize].0) == CharClass::Space {
        i += dir;
    }
    if !in_bounds(i) {
        return None;
    }
    let cls = char_class(bc.items[i as usize].0);
    while in_bounds(i + dir) && char_class(bc.items[(i + dir) as usize].0) == cls {
        i += dir;
    }
    Some(i as usize)
}

fn scan_word(doc: &Node, pos: Pos, dir: i32) -> Pos {
    let Ok(r) = doc.resolve(pos) else {
        return pos;
    };
    if r.depth() == 0 {
        return nearest_textblock_pos(doc, pos, dir).unwrap_or(pos);
    }
    let bc = BlockChars::from_resolved(&r);
    let cur = bc.index_of(pos) as isize;
    if let Some(hit) = scan_word_in_block(&bc, cur + dir as isize, dir as isize) {
        return bc.pos_at(hit);
    }

    let Some(adj) = adjacent_textblock(doc, pos, dir) else {
        return if dir > 0 { bc.end } else { bc.start };
    };
    let adj_bc = BlockChars::from_node(&adj.node, adj.start);
    let adj_start = if dir > 0 { 0 } else { adj_bc.items.len() as isize - 1 };
    match scan_word_in_block(&adj_bc, adj_start, dir as isize) {
        Some(hit) => adj_bc.pos_at(hit),
        None => adj.start,
    }
}

fn next_word_start(doc: &Node, pos: Pos, cross_block: bool) -> Pos {
    let Ok(r) = doc.resolve(pos) else {
        return pos;
    };
    if r.depth() == 0 {
        return if cross_block { nearest_textblock_pos(doc, pos, 1).unwrap_or(pos) } else { pos };
    }
    let bc = BlockChars::from_resolved(&r);
    let mut i = bc.index_of(pos);
    let len = bc.items.len();

    if i < len {
        let cls = char_class(bc.items[i].0);
        if cls != CharClass::Space {
            while i < len && char_class(bc.items[i].0) == cls {
                i += 1;
            }
        }
        while i < len && char_class(bc.items[i].0) == CharClass::Space {
            i += 1;
        }
        if i < len {
            return bc.pos_at(i);
        }
    }

    if !cross_block {
        return bc.end;
    }
    let Some(next) = adjacent_textblock(doc, pos, 1) else {
        return bc.end;
    };
    let next_bc = BlockChars::from_node(&next.node, next.start);
    next_bc.items.iter().find(|&&(ch, _)| !ch.is_whitespace()).map_or(next.start, |&(_, p)| p)
}

fn change_word_end(doc: &Node, pos: Pos) -> Pos {
    let Ok(r) = doc.resolve(pos) else {
        return pos;
    };
    if r.depth() == 0 {
        return pos;
    }
    let bc = BlockChars::from_resolved(&r);
    let mut i = bc.index_of(pos);
    let len = bc.items.len();
    if i >= len {
        return bc.end;
    }
    let cls = char_class(bc.items[i].0);
    while i < len && char_class(bc.items[i].0) == cls {
        i += 1;
    }
    bc.pos_at(i)
}

fn vertical_move(doc: &Node, pos: Pos, dir: i32, lines: &dyn VisualLines) -> Pos {
    let Ok(r) = doc.resolve(pos) else {
        return pos;
    };
    if r.depth() == 0 {
        return nearest_textblock_pos(doc, pos, dir).unwrap_or(pos);
    }
    let block_start = Pos::new(r.start(r.depth()));
    let block_end = Pos::new(r.end(r.depth()));

    // Try stepping one visual line inside a wrapped textblock first.
    let stepped = if dir > 0 { lines.down(pos, None) } else { lines.up(pos, None) };
    if let Some((target, _)) = stepped {
        if target >= block_start && target <= block_end && target != pos {
            return target;
        }
    }

    let Some(adj) = adjacent_textblock(doc, pos, dir) else {
        return pos;
    };
    let cur_bc = BlockChars::from_resolved(&r);
    let char_col = cur_bc.index_of(pos);
    let adj_bc = BlockChars::from_node(&adj.node, adj.start);
    adj_bc.pos_at(char_col.min(adj_bc.items.len()))
}

fn top_of_doc(doc: &Node) -> Pos {
    at_start(doc).from(doc)
}

fn bottom_of_doc(doc: &Node) -> Pos {
    let blocks = collect_textblocks(doc);
    if blocks.is_empty() {
        return crate::state::at_end(doc).from(doc);
    }
    let mut last_idx = blocks.len() - 1;
    if last_idx > 1 && is_empty_line(&blocks[last_idx].node) {
        last_idx -= 1;
    }
    for b in blocks[1..=last_idx].iter().rev() {
        if b.node.content_size() > 0 {
            return b.start;
        }
    }
    blocks[last_idx].start
}

fn resolve_motion(state: &EditorState, pos: Pos, key: &str, lines: &dyn VisualLines) -> Option<Pos> {
    if !matches!(key, "h" | "l" | "j" | "k" | "w" | "b" | "e" | "0" | "^" | "$" | "G") {
        return None;
    }
    let doc = &state.doc;
    let r = doc.resolve(pos).ok()?;
    if r.depth() == 0 {
        if key == "G" {
            return Some(bottom_of_doc(doc));
        }
        let backward = matches!(key, "k" | "h" | "b" | "0" | "^");
        let anchor = if backward { state.selection.from(doc) } else { state.selection.to(doc) };
        return nearest_textblock_pos(doc, anchor, if backward { -1 } else { 1 });
    }
    let start = Pos::new(r.start(r.depth()));
    let end = Pos::new(r.end(r.depth()));
    let target = match key {
        "h" => prev_char_pos(&r),
        "l" => next_char_pos(&r),
        "j" => vertical_move(doc, pos, 1, lines),
        "k" => vertical_move(doc, pos, -1, lines),
        "w" => next_word_start(doc, pos, true),
        "b" => scan_word(doc, pos, -1),
        "e" => scan_word(doc, pos, 1),
        "0" => start,
        "^" => first_non_space_pos(&r),
        "$" => end,
        "G" => bottom_of_doc(doc),
        _ => return None,
    };
    Some(target)
}
