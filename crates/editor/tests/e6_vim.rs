//! Table tests for `duragon_editor::vim` covering every motion, operator, mode transition,
//! edit, visual command, Duragon intent, and Escape rule in spec 7.10 (`src/lib/editor/vim.svelte.ts`).
use duragon_editor::node::Node;
use duragon_editor::pos::Pos;
use duragon_editor::schema::{MarkSet, NodeType};
use duragon_editor::state::{EditorState, Selection};
use duragon_editor::text::block_texts;
use duragon_editor::vim::{AppIntent, NoVisualLines, Pending, Vim, VimEnv, VimKey, VimMode, VimOutcome, VisualLines};
use duragon_editor::Origin;

fn para(text: &str) -> Node {
    if text.is_empty() {
        Node::branch(NodeType::Paragraph, Vec::new())
    } else {
        Node::branch(NodeType::Paragraph, vec![Node::new_text(text, MarkSet::default())])
    }
}

fn title(text: &str) -> Node {
    if text.is_empty() {
        Node::branch(NodeType::Title, Vec::new())
    } else {
        Node::branch(NodeType::Title, vec![Node::new_text(text, MarkSet::default())])
    }
}

fn doc(blocks: Vec<Node>) -> Node {
    Node::branch(NodeType::Doc, blocks)
}

fn make_state(blocks: Vec<Node>, cursor: u32) -> EditorState {
    EditorState::load(doc(blocks), Selection::cursor(Pos::new(cursor)))
}

struct Driver {
    state: EditorState,
    vim: Vim,
    time_ms: u64,
    last_yank: Option<String>,
    last_intent: Option<AppIntent>,
}

impl Driver {
    fn new(blocks: Vec<Node>, cursor: u32) -> Self {
        Self {
            state: make_state(blocks, cursor),
            vim: Vim::new(),
            time_ms: 1000,
            last_yank: None,
            last_intent: None,
        }
    }

    fn key(&mut self, k: VimKey) -> &'static str {
        self.key_with(k, &NoVisualLines, false, false)
    }

    fn key_with(
        &mut self,
        k: VimKey,
        lines: &dyn VisualLines,
        find_open: bool,
        has_find_query: bool,
    ) -> &'static str {
        self.time_ms += 600;
        let mut env = VimEnv::new(self.time_ms, lines);
        env.find_open = find_open;
        env.has_find_query = has_find_query;
        match self.vim.key(&k, &self.state, &env) {
            VimOutcome::Edit { tr, yank } => {
                if let Some(y) = yank {
                    self.last_yank = Some(y);
                }
                let applied = self.state.apply(*tr);
                self.state = applied.state;
                "edit"
            }
            VimOutcome::App(intent) => {
                if let AppIntent::Yank(ref y) = intent {
                    self.last_yank = Some(y.clone());
                }
                self.last_intent = Some(intent);
                "app"
            }
            VimOutcome::Handled => "handled",
            VimOutcome::Pass => "pass",
        }
    }

    fn press(&mut self, k: &str) -> &'static str {
        self.key(VimKey::plain(k))
    }

    fn type_insert(&mut self, text: &str) {
        assert_eq!(self.vim.mode, VimMode::Insert);
        self.time_ms += 600;
        let mut tr = self.state.tr(Origin::Input, self.time_ms);
        tr.insert_text(text, None).expect("insert text");
        self.state = self.state.apply(tr).state;
    }

    fn pos(&self) -> u32 {
        self.state.selection.head(&self.state.doc).get()
    }

    fn sel_range(&self) -> (u32, u32) {
        (self.state.selection.from(&self.state.doc).get(), self.state.selection.to(&self.state.doc).get())
    }

    fn texts(&self) -> Vec<String> {
        block_texts(&self.state.doc)
    }
}

/// Fixed-width wrapped-line stub: wraps every textblock at `wrap_cols` bytes.
struct FixedWrapLines {
    block_start: u32,
    block_len: u32,
    wrap_cols: u32,
}

impl VisualLines for FixedWrapLines {
    fn up(&self, pos: Pos, _: Option<f32>) -> Option<(Pos, f32)> {
        let p = pos.get();
        if p < self.block_start || p > self.block_start + self.block_len {
            return None;
        }
        let off = p - self.block_start;
        if off < self.wrap_cols {
            return None;
        }
        Some((Pos::new(self.block_start + off - self.wrap_cols), (off % self.wrap_cols) as f32))
    }

    fn down(&self, pos: Pos, _: Option<f32>) -> Option<(Pos, f32)> {
        let p = pos.get();
        if p < self.block_start || p > self.block_start + self.block_len {
            return None;
        }
        let off = p - self.block_start;
        let last_row_start = (self.block_len.saturating_sub(1) / self.wrap_cols) * self.wrap_cols;
        if off >= last_row_start {
            return None;
        }
        let next = off + self.wrap_cols;
        Some((Pos::new(self.block_start + next.min(self.block_len)), (off % self.wrap_cols) as f32))
    }

    fn line_start(&self, pos: Pos) -> Pos {
        pos
    }

    fn line_end(&self, pos: Pos) -> Pos {
        pos
    }
}

#[test]
fn basic_motions_table() {
    // Doc layout:
    // Title("Hi"): start=1, end=3, size=4
    // Para("  foo, bar baz"): start=5, end=19, size=16
    // Para("next line"): start=21, end=30, size=11
    // Para(""): start=32, end=32, size=2 (trailing empty line)
    let blocks = || vec![title("Hi"), para("  foo, bar baz"), para("next line"), para("")];

    let cases: &[(&str, u32, &[&str], u32)] = &[
        ("h moves left within block", 7, &["h"], 6),
        ("h clamps at block start", 5, &["h"], 5),
        ("l moves right within block", 7, &["l"], 8),
        ("l clamps at block end", 19, &["l"], 19),
        ("0 goes to block start", 12, &["0"], 5),
        ("^ goes to first non-space", 5, &["^"], 7),
        ("$ goes to block end", 5, &["$"], 19),
        ("w skips spaces to word", 5, &["w"], 7),
        ("w word -> punct", 7, &["w"], 10),
        ("w punct -> next word", 10, &["w"], 12),
        ("w crosses into next block", 16, &["w"], 21),
        ("b moves to word start", 15, &["b"], 12),
        ("b crosses back to previous block", 21, &["b"], 16),
        ("e moves to word end", 7, &["e"], 9),
        ("e crosses to next block word end", 18, &["e"], 24),
        ("j moves to next block same col", 8, &["j"], 24),
        ("k moves to prev block clamped", 28, &["k"], 12),
        ("gg jumps to top of doc", 25, &["g", "g"], 1),
        ("G jumps to last non-empty body block", 1, &["G"], 21),
    ];

    for &(name, start, keys, expected) in cases {
        let mut d = Driver::new(blocks(), start);
        for &k in keys {
            d.press(k);
        }
        assert_eq!(d.pos(), expected, "case failed: {name}");
    }
}

#[test]
fn wrapped_visual_lines_j_and_k() {
    // Title("T"): size 3 (start=1, end=2)
    // Para("abcdefghij0123456789"): start=4, end=24 (len=20), wrapped at 10
    // Para("below"): start=26, end=31
    let blocks = vec![title("T"), para("abcdefghij0123456789"), para("below"), para("")];
    let lines = FixedWrapLines { block_start: 4, block_len: 20, wrap_cols: 10 };
    let mut d = Driver::new(blocks, 6); // offset 2 ('c') on row 0

    // j steps to row 1 at offset 12 ('2') inside the same block
    d.key_with(VimKey::plain("j"), &lines, false, false);
    assert_eq!(d.pos(), 16);

    // j from last visual row falls through to next block ("below")
    d.key_with(VimKey::plain("j"), &lines, false, false);
    assert_eq!(d.pos(), 31); // clamped to end of "below"

    // k from "below" goes back to wrapped block; then k steps up one visual row
    let mut d2 = Driver::new(vec![title("T"), para("abcdefghij0123456789"), para("below"), para("")], 16);
    d2.key_with(VimKey::plain("k"), &lines, false, false);
    assert_eq!(d2.pos(), 6);
}

#[test]
fn insert_entries_and_exit_to_normal() {
    // Title("T"): size=3; Para("  hello"): start=4, end=11
    let mut d = Driver::new(vec![title("T"), para("  hello"), para("")], 6); // at 'h'

    // i enters insert at current pos
    d.press("i");
    assert_eq!(d.vim.mode, VimMode::Insert);
    assert_eq!(d.pos(), 6);

    // Escape leaves insert and moves 1 char left
    d.press("Escape");
    assert_eq!(d.vim.mode, VimMode::Normal);
    assert_eq!(d.pos(), 5);

    // Ctrl+[ also leaves insert
    d.press("i");
    assert_eq!(d.vim.mode, VimMode::Insert);
    d.key(VimKey::ctrl("["));
    assert_eq!(d.vim.mode, VimMode::Normal);
    assert_eq!(d.pos(), 4);

    // Leaving insert at block start does not move past start
    d.press("i");
    d.press("Escape");
    assert_eq!(d.pos(), 4);

    // I jumps to first non-space and enters insert
    d.press("I");
    assert_eq!(d.vim.mode, VimMode::Insert);
    assert_eq!(d.pos(), 6);
    d.press("Escape");

    // A jumps to block end and enters insert
    d.press("A");
    assert_eq!(d.vim.mode, VimMode::Insert);
    assert_eq!(d.pos(), 11);
    d.press("Escape");
    assert_eq!(d.pos(), 10);

    // a moves 1 right and enters insert
    d.press("a");
    assert_eq!(d.vim.mode, VimMode::Insert);
    assert_eq!(d.pos(), 11);
}

#[test]
fn open_line_below_and_above_including_title() {
    // Title("Head"): size=6 (1..5); Para("body"): start=7..11
    let mut d = Driver::new(vec![title("Head"), para("body"), para("")], 2);

    // O in title goes to title start and enters insert (never inserts above title)
    d.press("O");
    assert_eq!(d.vim.mode, VimMode::Insert);
    assert_eq!(d.pos(), 1);
    assert_eq!(d.texts(), vec!["Head", "body", ""]);
    d.press("Escape");

    // o in title inserts an empty paragraph right below title
    d.press("o");
    assert_eq!(d.vim.mode, VimMode::Insert);
    d.type_insert("inserted");
    d.press("Escape");
    assert_eq!(d.texts(), vec!["Head", "inserted", "body", ""]);

    // O on body block inserts above it
    d.press("j");
    d.press("O");
    assert_eq!(d.vim.mode, VimMode::Insert);
    d.type_insert("above");
    d.press("Escape");
    assert_eq!(d.texts(), vec!["Head", "inserted", "above", "body", ""]);
}

#[test]
fn normal_edits_x_d_c_y_paste_undo_redo() {
    // Title("T"): size=3; Para("alpha beta gamma"): start=4..20
    let mut d = Driver::new(vec![title("T"), para("alpha beta gamma"), para("")], 4);

    // x deletes one char and yanks charwise
    d.press("x");
    assert_eq!(d.texts()[1], "lpha beta gamma");
    assert_eq!(d.last_yank.as_deref(), Some("a"));

    // u undoes x
    d.press("u");
    assert_eq!(d.texts()[1], "alpha beta gamma");

    // Ctrl+R redoes x
    d.key(VimKey::ctrl("r"));
    assert_eq!(d.texts()[1], "lpha beta gamma");
    d.press("u");
    assert_eq!(d.texts()[1], "alpha beta gamma");
    d.press("0");

    // dw deletes word + trailing space
    d.press("d");
    assert_eq!(d.vim.pending, Pending::D);
    d.press("w");
    assert_eq!(d.vim.pending, Pending::None);
    assert_eq!(d.texts()[1], "beta gamma");
    assert_eq!(d.last_yank.as_deref(), Some("alpha "));

    // P pastes charwise before caret
    d.press("P");
    assert_eq!(d.texts()[1], "alpha beta gamma");

    // cw changes word only (keeps space), enters insert
    d.press("0");
    d.press("c");
    d.press("w");
    assert_eq!(d.vim.mode, VimMode::Insert);
    assert_eq!(d.texts()[1], " beta gamma");
    d.type_insert("one");
    d.press("Escape");
    assert_eq!(d.texts()[1], "one beta gamma");

    // D deletes to end of block
    d.press("w");
    d.press("D");
    assert_eq!(d.texts()[1], "one ");
    assert_eq!(d.last_yank.as_deref(), Some("beta gamma"));

    // p pastes charwise after caret
    d.press("0");
    d.press("p");
    assert_eq!(d.texts()[1], "obeta gammane ");

    // C changes to end of block and enters insert
    d.press("0");
    d.press("C");
    assert_eq!(d.vim.mode, VimMode::Insert);
    assert_eq!(d.texts()[1], "");
    d.type_insert("fresh");
    d.press("Escape");

    // yy yanks linewise, p pastes paragraph below, P pastes paragraph above
    d.press("y");
    d.press("y");
    assert_eq!(d.last_yank.as_deref(), Some("fresh"));
    d.press("p");
    assert_eq!(d.texts(), vec!["T", "fresh", "fresh", ""]);
    d.press("P");
    assert_eq!(d.texts(), vec!["T", "fresh", "fresh", "fresh", ""]);
}

#[test]
fn dd_and_cc_respect_title_last_line_and_list_items() {
    // dd on title clears text without deleting the title node
    let mut d = Driver::new(vec![title("My Title"), para("one"), para("two"), para("")], 2);
    d.press("d");
    d.press("d");
    assert_eq!(d.texts(), vec!["", "one", "two", ""]);
    assert_eq!(d.last_yank.as_deref(), Some("My Title"));

    // dd on body block deletes it
    d.press("j");
    d.press("d");
    d.press("d");
    assert_eq!(d.texts(), vec!["", "two", ""]);

    // dd on trailing empty line is a no-op
    d.press("j");
    d.press("d");
    d.press("d");
    assert_eq!(d.texts(), vec!["", "two", ""]);

    // cc clears block and enters insert
    d.press("k");
    d.press("c");
    d.press("c");
    assert_eq!(d.vim.mode, VimMode::Insert);
    assert_eq!(d.texts(), vec!["", "", ""]);
    assert_eq!(d.last_yank.as_deref(), Some("two"));

    // dd inside a multi-item bullet list deletes only that list item
    let li1 = Node::branch(NodeType::ListItem, vec![para("item one")]);
    let li2 = Node::branch(NodeType::ListItem, vec![para("item two")]);
    let list = Node::branch(NodeType::BulletList, vec![li1, li2]);
    // Title("T"): size 3; BulletList opens at 3, ListItem opens at 4, Para opens at 5, text at 6
    let mut dl = Driver::new(vec![title("T"), list, para("")], 6);
    dl.press("d");
    dl.press("d");
    assert_eq!(dl.texts(), vec!["T", "item two", ""]);
}

#[test]
fn visual_mode_motions_and_operators() {
    // Title("T"): size=3; Para("hello world"): start=4..15
    let mut d = Driver::new(vec![title("T"), para("hello world"), para("")], 4);

    // v enters visual mode, l/w extend selection
    d.press("v");
    assert_eq!(d.vim.mode, VimMode::Visual);
    d.press("w");
    assert_eq!(d.sel_range(), (4, 10)); // "hello "

    // y yanks selection and returns to normal at from
    d.press("y");
    assert_eq!(d.vim.mode, VimMode::Normal);
    assert_eq!(d.last_yank.as_deref(), Some("hello "));
    assert_eq!(d.pos(), 4);

    // v + e + l + d deletes selection
    d.press("v");
    d.press("e");
    d.press("l");
    d.press("d");
    assert_eq!(d.vim.mode, VimMode::Normal);
    assert_eq!(d.texts()[1], " world");

    // v + gg extends to top of doc; v exits visual
    d.press("v");
    d.press("g");
    d.press("g");
    assert_eq!(d.sel_range().0, 1);
    d.press("v");
    assert_eq!(d.vim.mode, VimMode::Normal);
    assert_eq!(d.pos(), 1);

    // v + l + c deletes and enters insert
    d.press("v");
    d.press("l");
    d.press("c");
    assert_eq!(d.vim.mode, VimMode::Insert);
    assert_eq!(d.texts()[0], "");
}

#[test]
fn duragon_app_intents_and_escape_rules() {
    let mut d = Driver::new(vec![title("T"), para("hello"), para("")], 4);

    let intent_cases: &[(&[&str], AppIntent)] = &[
        (&["/"], AppIntent::OpenFind),
        (&["n"], AppIntent::FindNext),
        (&["N"], AppIntent::FindPrev),
        (&["g", "c"], AppIntent::ToggleChat),
        (&["g", "s"], AppIntent::OpenCustomize),
        (&["g", "w"], AppIntent::ToggleWeb),
        (&["g", "v"], AppIntent::ToggleVoice),
        (&["g", "m"], AppIntent::ToggleReading),
        (&["z", "a"], AppIntent::ToggleJustMyWords),
    ];

    for (keys, expected) in intent_cases {
        d.last_intent = None;
        for &k in *keys {
            d.press(k);
        }
        assert_eq!(d.last_intent.as_ref(), Some(expected), "keys: {keys:?}");
    }

    // Escape with pending key clears pending and stops propagation
    d.press("d");
    assert_eq!(d.vim.pending, Pending::D);
    assert_eq!(d.press("Escape"), "handled");
    assert_eq!(d.vim.pending, Pending::None);

    // Escape in normal with leftover find highlights clears them
    assert_eq!(d.key_with(VimKey::plain("Escape"), &NoVisualLines, false, true), "app");
    assert_eq!(d.last_intent, Some(AppIntent::ClearFindHighlights));

    // Escape in normal with no pending and no find highlights passes through to Layers
    assert_eq!(d.key_with(VimKey::plain("Escape"), &NoVisualLines, false, false), "pass");
}

#[test]
fn swallow_and_passthrough_and_utf8_safety() {
    // Multi-byte UTF-8 text ("café 日本語")
    let mut d = Driver::new(vec![title("T"), para("café 日本語"), para("")], 4);
    // Walk right across every char without panicking on multi-byte boundaries
    for _ in 0..10 {
        d.press("l");
    }
    for _ in 0..10 {
        d.press("h");
    }
    assert_eq!(d.pos(), 4);

    // Delete 'é' safely with x
    d.press("l");
    d.press("l");
    d.press("l");
    d.press("x");
    assert_eq!(d.texts()[1], "caf 日本語");
    assert_eq!(d.last_yank.as_deref(), Some("é"));

    // Unhandled printable, Backspace, Delete, Enter are swallowed in normal mode
    for k in ["q", "Backspace", "Delete", "Enter"] {
        assert_eq!(d.press(k), "handled", "should swallow {k}");
    }
    // Arrows, Home, End, PageUp, PageDown, Tab pass through
    for k in ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown", "Tab"] {
        assert_eq!(d.press(k), "pass", "should pass {k}");
    }
    // Composing and inline_menu_open pass through
    let mut env = VimEnv::new(9000, &NoVisualLines);
    env.composing = true;
    assert!(matches!(d.vim.key(&VimKey::plain("h"), &d.state, &env), VimOutcome::Pass));
    env.composing = false;
    env.inline_menu_open = true;
    assert!(matches!(d.vim.key(&VimKey::plain("h"), &d.state, &env), VimOutcome::Pass));
}

#[test]
fn yank_register_is_shared_across_notes() {
    let mut a = Driver::new(vec![title("T"), para("carry me")], 4);
    a.press("y");
    a.press("y");
    assert_eq!(a.last_yank.as_deref(), Some("carry me"));

    let mut b = Driver::new(vec![title("U"), para("other")], 4);
    b.press("p");
    assert_eq!(b.texts(), vec!["U", "other", "carry me", ""]);
}
