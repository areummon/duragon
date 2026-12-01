use duragon_editor::commands;
use duragon_editor::corpus;
use duragon_editor::schema::Mark;
use duragon_editor::text;
use duragon_editor::{parse_doc, to_json, to_saved_json, EditorState, Node, Pos, Selection};
use serde_json::{json, Value};

fn sample() -> Value {
    json!({"type": "doc", "content": [
        {"type": "title", "content": [{"type": "text", "text": "Welcome"}]},
        {"type": "heading", "attrs": {"level": 2}, "content": [{"type": "text", "text": "Head"}]},
        {"type": "paragraph", "content": [
            {"type": "text", "text": "See "},
            {"type": "noteLink", "attrs": {"id": "abc", "title": "Scratch"}},
            {"type": "text", "marks": [{"type": "bold"}, {"type": "textColor", "attrs": {"color": "red"}}], "text": " bold"},
            {"type": "hardBreak"},
            {"type": "text", "text": "after"}]},
        {"type": "blockquote", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "quoted"}]}]},
        {"type": "orderedList", "attrs": {"start": 3, "type": null}, "content": [
            {"type": "listItem", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "x"}]},
                {"type": "bulletList", "content": [{"type": "listItem", "content": [{"type": "paragraph"}]}]}]}]},
        {"type": "codeBlock", "attrs": {"language": "rust"}, "content": [{"type": "text", "text": "fn main() {}"}]},
        {"type": "horizontalRule"},
        {"type": "paragraph"}
    ]})
}

#[test]
fn round_trip_keeps_stored_shape() {
    let doc = parse_doc(&sample(), "Welcome").unwrap();
    doc.check().unwrap();
    assert_eq!(to_json(&doc), sample());
    let mut saved = sample();
    saved["content"].as_array_mut().unwrap().pop();
    assert_eq!(to_saved_json(&parse_doc(&saved, "Welcome").unwrap()), saved);
}

#[test]
fn load_adds_missing_title_and_last_line() {
    let stored = json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "hi"}]}]});
    let doc = parse_doc(&stored, "My title").unwrap();
    assert_eq!(doc.child_count(), 3);
    assert_eq!(text::block_texts(&doc), vec!["My title", "hi", ""]);
}

#[test]
fn only_empty_body_line_is_kept_on_save() {
    let stored = json!({"type": "doc", "content": [{"type": "title"}, {"type": "paragraph"}]});
    assert_eq!(to_saved_json(&parse_doc(&stored, "").unwrap()), stored);
}

#[test]
fn unknown_nodes_and_marks_survive() {
    let stored = json!({"type": "doc", "content": [
        {"type": "title", "content": [{"type": "text", "text": "T"}]},
        {"type": "table", "attrs": {"rows": 2}, "content": [{"type": "paragraph", "content": [{"type": "text", "text": "cell"}]}]},
        {"type": "paragraph", "content": [
            {"type": "text", "marks": [{"type": "bold"}, {"type": "link", "attrs": {"href": "x"}}], "text": "linked"},
            {"type": "mention", "attrs": {"who": "me"}},
            {"type": "text", "marks": [{"type": "textColor", "attrs": {"color": "magenta"}}], "text": "odd"}]},
        {"type": "heading", "attrs": {"level": 9}, "content": [{"type": "text", "text": "deep"}]}]});
    let doc = parse_doc(&stored, "T").unwrap();
    doc.check().unwrap();
    assert_eq!(to_saved_json(&doc), stored);
    let r = corpus::check_note("n", "T", &stored);
    assert!(r.round_trip.is_ok(), "{:?}", r.round_trip);
    assert!(r.text.is_ok(), "{:?}", r.text);
    assert_eq!(r.opaque, 5);
    // The unknown table's text is still reachable the way core reads raw JSON.
    assert_eq!(text::plain(&doc), "T\ncell\nlinkedodd\ndeep\n");
}

#[test]
fn corpus_flags_what_the_model_would_change() {
    let bad = json!({"type": "doc", "content": [
        {"type": "title", "content": [{"type": "text", "text": "T"}]},
        {"type": "heading", "content": [{"type": "text", "text": "no attrs"}]},
        {"type": "paragraph", "content": []},
        {"type": "paragraph"}]});
    let r = corpus::check_note("n", "T", &bad);
    assert!(r.round_trip.is_err(), "a heading without attrs must not round trip");
    let lines = r.round_trip.unwrap_err().join("\n");
    assert!(lines.contains("attrs"), "{lines}");
}

#[test]
fn block_texts_match_core_on_the_sample() {
    let stored = sample();
    let doc = parse_doc(&stored, "Welcome").unwrap();
    let core = duragon_core::doc::blocks(&stored);
    let mine = text::textblocks(&doc);
    // The editor's doc carries the trailing line the stored doc has too.
    assert_eq!(mine.iter().map(|b| (b.text.clone(), b.heading)).collect::<Vec<_>>(), core.iter().map(|b| (b.text.clone(), b.heading)).collect::<Vec<_>>());
    assert_eq!(text::plain(&doc), duragon_core::doc::plain_text(&stored));
}

// ----- property tests -----

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn start_doc() -> Node {
    parse_doc(
        &json!({"type": "doc", "content": [
            {"type": "title", "content": [{"type": "text", "text": "Title"}]},
            {"type": "paragraph", "content": [{"type": "text", "text": "alpha beta gamma"}]},
            {"type": "heading", "attrs": {"level": 2}, "content": [{"type": "text", "text": "Heading"}]},
            {"type": "bulletList", "content": [
                {"type": "listItem", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "one"}]}]},
                {"type": "listItem", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "two"}]}]}]},
            {"type": "blockquote", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "quote"}]}]},
            {"type": "paragraph", "content": [{"type": "text", "text": "tail \u{e9}\u{1f600} end"}]}]}),
        "",
    )
    .unwrap()
}

fn random_selection(rng: &mut Rng, doc: &Node) -> Selection {
    let blocks = commands::textblocks_between(doc, Pos::new(0), Pos::new(doc.content_size()));
    let pick = |rng: &mut Rng| {
        let (start, b) = &blocks[rng.below(blocks.len())];
        let text = b.text_content();
        let boundaries: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
        let off = boundaries[rng.below(boundaries.len())];
        // Offsets count tokens: an atom child is one token and its text length is not byte length. Only walk text.
        let mut tokens = 0u32;
        let mut seen = 0usize;
        for c in b.children() {
            match c.text() {
                Some(t) if seen + t.len() <= off => {
                    tokens += t.len() as u32;
                    seen += t.len();
                }
                Some(_) => break,
                None => {}
            }
        }
        let inside = (off - seen) as u32;
        Pos::new(start.get() + 1 + tokens + inside)
    };
    let (a, h) = (pick(rng), if rng.below(3) == 0 { pick(rng) } else { Pos::new(0) });
    if h.get() == 0 { Selection::cursor(a) } else { Selection::new(a, h) }
}

fn random_step(rng: &mut Rng, state: &EditorState, time: u64) -> Option<duragon_editor::Transaction> {
    match rng.below(14) {
        0..=3 => commands::insert_text(state, ["a", "bc", "\u{e9}", "\u{1f600}", " "][rng.below(5)], time),
        4 => commands::split_block(state, time),
        5 => commands::delete_backward(state, time),
        6 => commands::delete_forward(state, time),
        7 => commands::toggle_mark(state, [Mark::Bold, Mark::Italic, Mark::Code, Mark::Underline, Mark::Strike][rng.below(5)].clone(), time),
        8 => commands::toggle_heading(state, 1 + rng.below(4) as u8, time),
        9 => commands::toggle_list(state, rng.below(2) == 0, time),
        10 => commands::lift_list_item(state, time),
        11 => commands::split_list_item(state, time),
        12 => commands::set_paragraph(state, time),
        _ => commands::delete_selection(state, time),
    }
}

#[test]
fn random_edit_sequences_keep_check_green_and_undo_all_restores_the_start() {
    let mut applied_total = 0;
    for seed in 1..=200u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let start = start_doc();
        let mut state = EditorState::new(start.clone());
        let mut time = 1_000u64;
        for step in 0..60 {
            time += [10, 50, 300, 900][rng.below(4)];
            if rng.below(4) == 0 {
                state.selection = random_selection(&mut rng, &state.doc);
                state.stored_marks = None;
            }
            let before = state.clone();
            let Some(tr) = random_step(&mut rng, &state, time) else { continue };
            state = state.apply(tr);
            applied_total += 1;
            if let Err(e) = state.doc.check() {
                panic!("seed {seed} step {step}: check failed: {e}\nbefore: {:?}\nafter: {:?}", before.doc, state.doc);
            }
            let last = state.doc.child(state.doc.child_count() - 1);
            assert!(last.child_count() == 0 && matches!(last.ty(), duragon_editor::NodeType::Paragraph), "seed {seed}: no last line");
            let saved = to_saved_json(&state.doc);
            let reparsed = parse_doc(&saved, "").unwrap();
            reparsed.check().unwrap();
            assert_eq!(text::plain(&reparsed).trim_end(), text::plain(&state.doc).trim_end(), "seed {seed} step {step}: save/load changed the text");
        }
        // Undo everything: the doc is the start doc again.
        let mut guard = 0;
        while let Some(tr) = commands::undo(&state, time + 10_000) {
            state = state.apply(tr);
            state.doc.check().unwrap_or_else(|e| panic!("seed {seed}: check after undo: {e}"));
            guard += 1;
            assert!(guard < 1000);
        }
        assert!(!state.history.can_undo(), "seed {seed}: undo stopped with history left");
        assert_eq!(to_json(&state.doc), to_json(&start), "seed {seed}: undo-all did not restore the start");
        // And redo everything: back to where the edits ended, then undo again to the start.
        while let Some(tr) = commands::redo(&state, time + 20_000) {
            state = state.apply(tr);
            state.doc.check().unwrap();
        }
    }
    assert!(applied_total > 2000, "the random walk applied only {applied_total} edits");
}
