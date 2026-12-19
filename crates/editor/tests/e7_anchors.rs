//! Pure unit tests for E7: anchor placement, transaction mapping, `ChangeWatch` &
//! addressing, and `Decorations::compute`.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use duragon_editor::anchors::{
    doc_text_between, find_quote, index_text, locate, locate_line, locate_nearest, locate_normalized, AnchorKind,
    AnchorRequest, AnchorStatus, Anchors,
};
use duragon_editor::changes::{
    changed_blocks, is_addressed, is_request, line_occurrence, selection_occurrence, ChangeWatch, MindNames, Reaction,
};
use duragon_editor::decorations::{DecoInputs, Decorations, InlineStyle, Slot, WidgetKey, WidgetKind};
use duragon_editor::find::FindState;
use duragon_editor::keymap::{self, EditorAction, Outcome};
use duragon_editor::{parse_doc, EditorState, Origin, Pos, Selection};
use serde_json::json;

fn make_doc(title: &str, paragraphs: &[&str]) -> duragon_editor::Node {
    let mut content = vec![json!({
        "type": "title",
        "content": if title.is_empty() { vec![] } else { vec![json!({ "type": "text", "text": title })] }
    })];
    for p in paragraphs {
        content.push(json!({
            "type": "paragraph",
            "content": if p.is_empty() { vec![] } else { vec![json!({ "type": "text", "text": p })] }
        }));
    }
    parse_doc(&json!({ "type": "doc", "content": content }), title).expect("parse_doc")
}

fn req(id: &str, quote: &str, kind: AnchorKind) -> AnchorRequest {
    AnchorRequest {
        thread: Arc::from(id),
        quote: Arc::from(quote),
        context: Arc::from(""),
        kind,
        status: AnchorStatus::Open,
    }
}

#[test]
fn quote_index_and_locate_exact_and_utf8() {
    let doc = make_doc("Notes", &["Hello world", "Café — résumé", "Third line"]);
    let idx = index_text(&doc);
    assert!(idx.text.starts_with("Notes\nHello world\nCafé — résumé\nThird line"));

    let r = locate(&idx, "world").expect("locate world");
    assert_eq!(doc_text_between(&doc, r.start, r.end), "world");

    let r_utf8 = find_quote(&doc, "Café — résumé").expect("locate utf8");
    assert_eq!(doc_text_between(&doc, r_utf8.start, r_utf8.end), "Café — résumé");

    assert!(locate(&idx, "").is_none());
    assert!(locate(&idx, "missing").is_none());
}

#[test]
fn quote_locate_line_respects_taken_and_falls_back_to_last_copy() {
    let doc = make_doc("Title", &["repeat me", "middle", "repeat me", "  repeat me  "]);
    let idx = index_text(&doc);

    let mut taken = HashSet::new();
    let first = locate_line(&idx, "repeat me", &taken).expect("first copy");
    taken.insert(first.start);

    let second = locate_line(&idx, "repeat me", &taken).expect("second copy");
    assert!(second.start > first.start);
    taken.insert(second.start);

    let third = locate_line(&idx, "repeat me", &taken).expect("third copy with spaces");
    assert!(third.start > second.start);
    taken.insert(third.start);

    // Every copy is taken -> falls back to the last whole-line copy.
    let fallback = locate_line(&idx, "repeat me", &taken).expect("fallback to last");
    assert_eq!(fallback, third);
}

#[test]
fn quote_locate_normalized_handles_whitespace_differences() {
    let doc = make_doc("Title", &["The   quick\t brown  fox"]);
    let idx = index_text(&doc);
    assert!(locate(&idx, "quick brown fox").is_none());
    let r = locate_normalized(&idx, "quick brown fox").expect("normalized match");
    assert_eq!(doc_text_between(&doc, r.start, r.end), "quick\t brown  fox");
}

#[test]
fn quote_locate_nearest_disambiguates_repeated_substring() {
    let doc = make_doc("Title", &["alpha beta", "gamma", "alpha delta"]);
    let idx = index_text(&doc);
    let first = locate(&idx, "alpha").expect("first alpha");
    let near_end = Pos::new(doc.content_size().saturating_sub(2));
    let nearest = locate_nearest(&idx, "alpha", Some(near_end)).expect("nearest alpha");
    assert!(nearest.start > first.start);
    assert_eq!(doc_text_between(&doc, nearest.start, nearest.end), "alpha");
}

#[test]
fn anchors_map_through_edits_and_stay_on_original_copy_of_repeated_line() {
    let doc = make_doc("Title", &["same line", "same line"]);
    let state = EditorState::new(doc);
    let requests = vec![
        req("t1", "same line", AnchorKind::Reply),
        req("t2", "same line", AnchorKind::Reply),
    ];

    let mut anchors = Anchors::new();
    anchors.sync(&state.doc, &requests);
    let r1 = anchors.range("t1").expect("t1");
    let r2 = anchors.range("t2").expect("t2");
    assert!(r1.start < r2.start);

    // Insert text into the title (before both anchors): both anchors must shift forward by 5 bytes
    // and stay on their respective lines.
    let mut tr = state.tr(Origin::Input, 100);
    tr.insert_text("12345", Some((Pos::new(1), Pos::new(1)))).expect("insert");
    let applied = state.apply(tr);
    anchors.update(&requests, &applied);

    let r1_after = anchors.range("t1").expect("t1 after");
    let r2_after = anchors.range("t2").expect("t2 after");
    assert_eq!(r1_after.start.get(), r1.start.get() + 5);
    assert_eq!(r2_after.start.get(), r2.start.get() + 5);
    assert_eq!(doc_text_between(&applied.state.doc, r1_after.start, r1_after.end), "same line");
    assert_eq!(doc_text_between(&applied.state.doc, r2_after.start, r2_after.end), "same line");

    // Edit inside the first copy so its text no longer matches: t1 loses its original copy and re-places
    // on the remaining copy (while t2 keeps its mapped position).
    let mut tr2 = applied.state.tr(Origin::Input, 200);
    let mid = Pos::new(r1_after.start.get() + 4);
    tr2.insert_text("X", Some((mid, mid))).expect("edit first copy");
    let applied2 = applied.state.apply(tr2);
    anchors.update(&requests, &applied2);

    let r1_replaced = anchors.range("t1").expect("t1 re-placed");
    let r2_kept = anchors.range("t2").expect("t2 kept");
    assert_eq!(r1_replaced, r2_kept);
}

#[test]
fn addressing_and_request_detection_cover_all_patterns() {
    let mind = MindNames::new("Socrates");

    // Standard addressing.
    assert!(is_addressed("Hey Duragon, what is a monad?", &mind));
    assert!(is_addressed("  duragon: explain this", &mind));
    assert!(is_addressed("Riddled, check my proof", &mind));
    assert!(is_addressed("Hey Socrates: is that true?", &mind));
    assert!(is_addressed("socrates, why?", &mind));

    // `@<mind>` addressing.
    assert!(is_addressed("@Duragon what is a monad?", &mind));
    assert!(is_addressed("@Socrates, explain this", &mind));
    assert!(is_addressed("  @riddled: check this", &mind));

    // Non-addressed lines.
    assert!(!is_addressed("Duragon is a cool name", &mind));
    assert!(!is_addressed("Hey there, friend", &mind));
    assert!(!is_addressed("Just a normal sentence.", &mind));
    assert!(!is_addressed("", &mind));

    // Request / question detection.
    assert!(is_request("Why?"));
    assert!(is_request("Explain monads"));
    assert!(is_request("draw a circle"));
    assert!(is_request("summarise this"));
    assert!(!is_request("This is a statement."));
    assert!(!is_request("Drawing is fun."));
}

#[test]
fn changed_blocks_ignores_title_blanks_and_unchanged_surroundings() {
    let before = vec!["Title".into(), "first".into(), "second".into(), "".into()];
    let after = vec!["Title edited".into(), "first".into(), "inserted".into(), "second".into(), "".into()];
    assert_eq!(changed_blocks(&before, &after), vec![2]);

    // Pasting a duplicate of an existing line marks the new copy as changed.
    let before2 = vec!["T".into(), "dup".into(), "".into()];
    let after2 = vec!["T".into(), "dup".into(), "dup".into(), "".into()];
    assert_eq!(changed_blocks(&before2, &after2), vec![2]);
}

#[test]
fn change_watch_enter_triggers_answer_and_settle_triggers_read_with_cancel() {
    let doc = make_doc("Title", &["Hey Duragon, what is 2+2?"]);
    let mut state = EditorState::new(doc);
    // Put caret at end of block 1 ("Hey Duragon, what is 2+2?").
    let end_b1 = Pos::new(state.doc.child(0).size() + state.doc.child(1).size() - 1);
    let mut tr = state.tr(Origin::Command, 10);
    tr.set_selection(Selection::cursor(end_b1));
    state = state.apply(tr).state;

    let mind = MindNames::default();
    let mut watch = ChangeWatch::new(&state);

    // Press Enter -> caret moves to block 2 -> immediate Reaction::Answer.
    let Outcome::Apply(enter_tr) = keymap::run(&EditorAction::Enter, &state, 20) else {
        panic!("expected enter transaction");
    };
    state = state.apply(*enter_tr).state;
    let reactions = watch.on_edit(&state, &mind, false, &HashMap::new());
    assert_eq!(
        reactions,
        vec![Reaction::Answer { line: "Hey Duragon, what is 2+2?".into(), nth: 0 }]
    );

    // Now type a regular paragraph and settle -> triggers Reaction::Read.
    let caret = state.selection.head(&state.doc);
    let mut tr_type = state.tr(Origin::Input, 30);
    tr_type.insert_text("Photosynthesis happens in mitochondria.", Some((caret, caret))).expect("type");
    state = state.apply(tr_type).state;
    let _ = watch.on_edit(&state, &mind, false, &HashMap::new());

    let settle_reactions = watch.settle(&state, &mind, true, false, &[], &HashMap::new());
    assert_eq!(
        settle_reactions,
        vec![Reaction::Read { target: "Photosynthesis happens in mitochondria.".into(), nth: 0 }]
    );
    assert_eq!(watch.read_target(), Some("Photosynthesis happens in mitochondria."));

    // Resume typing and edit that line away -> emits Reaction::CancelRead.
    let caret2 = state.selection.head(&state.doc);
    let mut tr_edit = state.tr(Origin::Input, 40);
    tr_edit.insert_text(" Wait!", Some((caret2, caret2))).expect("edit");
    state = state.apply(tr_edit).state;
    let cancel_reactions = watch.on_edit(&state, &mind, false, &HashMap::new());
    assert_eq!(cancel_reactions, vec![Reaction::CancelRead]);
    assert_eq!(watch.read_target(), None);
}

#[test]
fn line_and_selection_occurrence_count_non_overlapping_copies() {
    let doc = make_doc("T", &["foo bar", "foo bar", "foo bar"]);
    let texts = doc_blocks_vec(&doc);
    assert_eq!(line_occurrence(&texts, 1), 0);
    assert_eq!(line_occurrence(&texts, 2), 1);
    assert_eq!(line_occurrence(&texts, 3), 2);

    let b3_start = Pos::new(doc.child(0).size() + doc.child(1).size() + doc.child(2).size() + 1);
    assert_eq!(selection_occurrence(&doc, b3_start, "foo"), 2);
}

fn doc_blocks_vec(doc: &duragon_editor::Node) -> Vec<String> {
    duragon_editor::text::block_texts(doc)
}

#[test]
fn decorations_compute_inline_answer_marks_and_just_my_words() {
    let doc = make_doc("Title", &["Hey Duragon, explain monads?", "Normal paragraph"]);
    let state = EditorState::new(doc);
    let find = FindState::default();
    let threads = vec![
        req("reply-1", "Hey Duragon, explain monads?", AnchorKind::Reply),
        req("q-1", "Normal paragraph", AnchorKind::Question),
    ];
    let mut anchors = Anchors::new();
    anchors.sync(&state.doc, &threads);

    // Normal mode (marks_mode = false): reply gets InlineAnswer widget at AfterTopLevel(1), question has no widget.
    let decos = Decorations::compute(&DecoInputs {
        state: &state,
        find: &find,
        anchors: &anchors,
        threads: &threads,
        open_thread: None,
        hover_thread: None,
        fresh_threads: &[Arc::from("reply-1")],
        reading_targets: &[],
        marks_mode: false,
        just_my_words: false,
        sel_pin: None,
    });
    assert!(decos.inline.iter().any(|d| matches!(&d.style, InlineStyle::Anchor { thread, fresh: true, .. } if thread.as_ref() == "reply-1")));
    assert_eq!(decos.widgets.len(), 1);
    assert_eq!(decos.widgets[0].key, WidgetKey::InlineAnswer(Arc::from("reply-1")));
    assert_eq!(decos.widgets[0].slot, Slot::AfterTopLevel(1));

    // Marks mode with q-1 open: q-1 gets QMark (Inline) + ThreadCard (AfterTopLevel(2)), reply-1 keeps InlineAnswer.
    let decos_marks = Decorations::compute(&DecoInputs {
        state: &state,
        find: &find,
        anchors: &anchors,
        threads: &threads,
        open_thread: Some("q-1"),
        hover_thread: None,
        fresh_threads: &[],
        reading_targets: &[],
        marks_mode: true,
        just_my_words: false,
        sel_pin: None,
    });
    assert!(decos_marks.widgets.iter().any(|w| matches!(&w.kind, WidgetKind::QMark(id) if id.as_ref() == "q-1")));
    assert!(decos_marks.widgets.iter().any(|w| matches!(&w.kind, WidgetKind::ThreadCard(id) if id.as_ref() == "q-1") && w.slot == Slot::AfterTopLevel(2)));
    assert!(decos_marks.widgets.iter().any(|w| matches!(&w.kind, WidgetKind::InlineAnswer(id) if id.as_ref() == "reply-1")));

    // Just my words hides all AI anchors and widgets.
    let decos_hidden = Decorations::compute(&DecoInputs {
        state: &state,
        find: &find,
        anchors: &anchors,
        threads: &threads,
        open_thread: Some("q-1"),
        hover_thread: None,
        fresh_threads: &[],
        reading_targets: &[],
        marks_mode: true,
        just_my_words: true,
        sel_pin: None,
    });
    assert!(decos_hidden.widgets.is_empty());
    assert!(!decos_hidden.inline.iter().any(|d| matches!(d.style, InlineStyle::Anchor { .. })));
}

fn doc_with_image(alt: &str) -> duragon_editor::Node {
    parse_doc(
        &json!({"type": "doc", "content": [
            {"type": "title", "content": [{"type": "text", "text": "T"}]},
            {"type": "paragraph", "content": [{"type": "text", "text": "Some words that were typed here."}]},
            {"type": "image", "attrs": {"alt": alt, "ext": "png", "height": 4, "id": "abc", "width": 4}},
            {"type": "paragraph"}]}),
        "T",
    )
    .unwrap()
}

#[test]
fn a_quote_never_anchors_inside_an_image_placeholder() {
    let doc = doc_with_image("a sunset over the sea");
    for quote in ["[image: a sunset over the sea]", "a sunset over the sea", "[image"] {
        assert_eq!(find_quote(&doc, quote), None, "{quote}");
    }
    // Real text next to the image still anchors.
    assert!(find_quote(&doc, "words that were typed").is_some());
}

#[test]
fn inserting_an_image_does_not_make_the_mind_read_along_with_its_placeholder() {
    let mut state = EditorState::new(parse_doc(
        &json!({"type": "doc", "content": [
            {"type": "title", "content": [{"type": "text", "text": "T"}]},
            {"type": "paragraph", "content": [{"type": "text", "text": "Some words that were typed here."}]},
            {"type": "paragraph"}]}),
        "T",
    ).unwrap());
    let mind = MindNames::default();
    let mut watch = ChangeWatch::new(&state);
    state = EditorState::new(doc_with_image("a long caption that would pass the reading length threshold"));
    let reactions = watch.settle(&state, &mind, true, false, &[], &HashMap::new());
    assert_eq!(reactions, Vec::<Reaction>::new());
}

fn nested_doc(container: &str, with_image: bool, text: &str) -> duragon_editor::Node {
    let mut inner = vec![json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})];
    if with_image {
        inner.push(json!({"type": "image", "attrs": {"alt": "a long caption that would pass the reading length threshold", "ext": "png", "height": 4, "id": "abc", "width": 4}}));
    }
    let wrapped = match container {
        "list" => json!({"type": "bulletList", "content": [{"type": "listItem", "content": inner}]}),
        _ => json!({"type": "blockquote", "content": inner}),
    };
    parse_doc(
        &json!({"type": "doc", "content": [{"type": "title", "content": [{"type": "text", "text": "T"}]}, wrapped, {"type": "paragraph"}]}),
        "T",
    )
    .unwrap()
}

#[test]
fn an_image_inside_a_list_item_or_quote_is_not_read_along_with() {
    for container in ["list", "quote"] {
        let text = "Some words that were typed here.";
        let mut watch = ChangeWatch::new(&EditorState::new(nested_doc(container, false, text)));
        let state = EditorState::new(nested_doc(container, true, text));
        let reactions = watch.settle(&state, &MindNames::default(), true, false, &[], &HashMap::new());
        assert_eq!(reactions, Vec::<Reaction>::new(), "{container}");
    }
}

#[test]
fn an_addressed_list_item_with_an_image_is_answered_once_under_its_own_words() {
    let line = "@Duragon what is a monad?";
    let mut watch = ChangeWatch::new(&EditorState::new(nested_doc("list", false, "")));
    let state = EditorState::new(nested_doc("list", true, line));
    let reactions = watch.settle(&state, &MindNames::default(), false, false, &[], &HashMap::new());
    assert_eq!(reactions, vec![Reaction::Answer { line: line.into(), nth: 0 }]);

    let existing = HashMap::from([(line.to_string(), 1)]);
    let mut watch = ChangeWatch::new(&EditorState::new(nested_doc("list", false, "")));
    assert_eq!(watch.settle(&state, &MindNames::default(), false, false, &[], &existing), Vec::<Reaction>::new());
}
