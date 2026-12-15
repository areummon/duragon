//! Renders notes through the real element and reads what came out.
mod common;

use std::collections::HashSet;

use common::*;
use duragon_app::editor::stage::launch_stage;
use duragon_app::verify::drive::DriveCommand;
use duragon_app::verify::harness::{launch, Fixture};
use duragon_editor::{text::textblocks, Node};
use gpui_kit::{px, size};
use serde_json::{json, Value};

fn out_dir() -> std::path::PathBuf {
    let d = std::env::var_os("E2_OUT").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn textblock_keys(n: &Node, out: &mut HashSet<u64>) {
    if n.ty().is_textblock() {
        out.insert(n.key().get());
    } else {
        n.children().iter().for_each(|c| textblock_keys(c, out));
    }
}

fn kitchen_sink() -> Node {
    use serde_json::json;
    let bold = json!([{ "type": "bold" }]);
    let italic = json!([{ "type": "italic" }]);
    let both = json!([{ "type": "bold" }, { "type": "italic" }]);
    let strike = json!([{ "type": "strike" }]);
    let under = json!([{ "type": "underline" }]);
    let code = json!([{ "type": "code" }]);
    let red = json!([{ "type": "textColor", "attrs": { "color": "red" } }]);
    let blue = json!([{ "type": "textColor", "attrs": { "color": "blue" } }]);
    let h = |level: u8, t: &str| json!({ "type": "heading", "attrs": { "level": level }, "content": [text(t)] });
    let item = |blocks: Vec<Value>| json!({ "type": "listItem", "content": blocks });
    doc(
        "A long title that has to wrap onto a second line because it is wider than the column allows it to be",
        vec![
            h(1, "Heading one"),
            h(2, "Heading two"),
            h(3, "Heading three"),
            h(4, "Heading four"),
            para(vec![
                text("Plain, "),
                marked("bold", bold.clone()),
                text(", "),
                marked("italic", italic),
                text(", "),
                marked("bold italic", both),
                text(", "),
                marked("struck", strike),
                text(", "),
                marked("underlined", under),
                text(", "),
                marked("inline code", code),
                text(", "),
                marked("red", red),
                text(" and "),
                marked("blue bold", json!([{ "type": "bold" }, { "type": "textColor", "attrs": { "color": "blue" } }])),
                text(". A note link: "),
                json!({ "type": "noteLink", "attrs": { "id": "x", "title": "Scratch" } }),
                text(" then a hard"),
                json!({ "type": "hardBreak" }),
                text("break, and enough text after it to wrap the paragraph across a second line of the column."),
            ]),
            json!({ "type": "bulletList", "content": [
                item(vec![p("one"), json!({ "type": "bulletList", "content": [item(vec![p("nested a")]), item(vec![p("nested b"), json!({ "type": "orderedList", "attrs": { "start": 3, "type": null }, "content": [item(vec![p("third")]), item(vec![p("fourth")])] })])] })]),
                item(vec![p("two"), p("a second paragraph in the item")]),
            ] }),
            json!({ "type": "blockquote", "content": [p("Quoted text in graphite"), json!({ "type": "bulletList", "content": [item(vec![para(vec![text("a list in a quote with a "), marked("blue", blue)])])] }), p("after the list")] }),
            json!({ "type": "codeBlock", "attrs": { "language": null }, "content": [text("no label, so plain text\n  second line")] }),
            json!({ "type": "codeBlock", "attrs": { "language": "typescript" }, "content": [text("// comment\nconst n: number = 3;\nfunction f(a: string): void { return; }")] }),
            json!({ "type": "horizontalRule" }),
            p("The end."),
        ],
    )
}

#[test]
fn kitchen_sink_picture() {
    for dark in [false, true] {
        let mut h = launch_stage(kitchen_sink(), size(px(1280.), px(1700.)), dark);
        let img = h.screenshot();
        img.save(out_dir().join(format!("sink-{}.png", if dark { "dark" } else { "light" }))).unwrap();
    }
}

#[test]
fn every_visible_leaf_reports_geometry() {
    let mut h = launch_stage(kitchen_sink(), size(px(1280.), px(1700.)), false);
    h.screenshot();
    let (stats, geometry, state) = h.cx.update(|cx| {
        let v = h.view.read(cx);
        (v.stats.borrow().clone(), v.geometry(), v.state().clone())
    });
    let blocks = &state.doc.children()[stats.rendered.first..stats.rendered.end];
    let mut expected = HashSet::new();
    blocks.iter().for_each(|b| textblock_keys(b, &mut expected));
    let frame = geometry.borrow();
    let got: HashSet<u64> = frame.leaves.keys().copied().collect();
    assert_eq!(got, expected, "each textblock of each rendered block has geometry");
    assert!(expected.len() >= 20, "the note has enough textblocks to mean something: {}", expected.len());
    for (key, leaf) in &frame.leaves {
        let b = leaf.geo.bounds();
        assert!(b.size.height > px(8.) && b.size.width > px(0.), "leaf {key} has an extent: {b:?}");
        let caret = frame.caret(leaf.map.start()).unwrap_or_else(|| panic!("leaf {key} places a caret at its start"));
        assert!(b.top() - px(3.) <= caret.top() && caret.bottom() <= b.bottom() + px(3.), "leaf {key} {:?}: the caret box {caret:?} lies in {b:?}", leaf.text);
        let hit = frame.pos_at(gpui_kit::point(b.left() + px(2.), b.top() + b.size.height / 2.)).expect("a hit");
        assert!(leaf.map.contains(hit), "leaf {key}: a click inside it lands in it");
    }
    let texts: Vec<String> = textblocks(&state.doc).into_iter().map(|b| b.text).collect();
    assert!(texts.iter().any(|t| t.contains("Scratch")));
}

#[test]
fn only_the_blocks_in_view_are_rendered() {
    let blocks: Vec<Value> = (0..2000).map(|i| p(&format!("Block {i}. {}", "lorem ipsum dolor sit amet ".repeat(6)))).collect();
    let mut h = launch_stage(doc("Generated", blocks), size(px(1280.), px(860.)), false);
    h.screenshot();
    let read = |h: &mut duragon_app::editor::stage::StageHarness| {
        h.cx.update(|cx| {
            let v = h.view.read(cx);
            let s = v.stats.borrow().clone();
            (s, v.geometry().borrow().leaves.len())
        })
    };
    let (s, leaves) = read(&mut h);
    assert_eq!(s.blocks, 2002, "title, 2000 paragraphs and the trailing line");
    assert!(s.rendered.end - s.rendered.first < 40, "{:?}", s.rendered);
    assert_eq!(leaves, s.rendered.end - s.rendered.first);
    assert!(s.projected < 40, "{} blocks were projected", s.projected);
    for y in [50_000.0, 120_000.0, 0.0] {
        h.scroll_to(y);
        h.screenshot();
        let (s, leaves) = read(&mut h);
        assert!(s.rendered.end - s.rendered.first < 40, "at {y}: {:?}", s.rendered);
        assert_eq!(leaves, s.rendered.end - s.rendered.first, "at {y}");
        assert!(s.projected < 120, "at {y}: {} blocks were projected in all", s.projected);
    }
}

#[test]
fn the_app_opens_a_note_read_only() {
    let stored = json!({ "type": "doc", "content": [
        { "type": "title", "content": [{ "type": "text", "text": "Opened" }] },
        p("A paragraph of the opened note."),
        { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [{ "type": "text", "text": "let x = 1;" }] },
    ] });
    let newest = json!({ "type": "doc", "content": [
        { "type": "title", "content": [{ "type": "text", "text": "Newest" }] },
        p("Auto-opened at boot."),
    ] });
    let mut h = launch(Fixture {
        notes: vec![("Opened".into(), stored), ("Newest".into(), newest)],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();
    let boot_snap = h.snapshot();
    let newest_id = boot_snap.notes.iter().find(|n| n.title == "Newest").expect("newest note").id.clone();
    let opened_id = boot_snap.notes.iter().find(|n| n.title == "Opened").expect("opened note").id.clone();
    let boot_editor = boot_snap.editor.expect("Workspace auto-opens the newest note in NoteEditor");
    assert_eq!(boot_editor.note_id, newest_id);
    assert_eq!(boot_editor.blocks, 3, "title, paragraph and trailing line");
    assert_eq!(boot_editor.leaves_with_geometry, 3, "{boot_editor:?}");

    let reply = h.drive(&DriveCommand::Action { name: "open_note".into(), data: Some(json!({ "id": opened_id })) });
    assert_eq!(reply["opening"], opened_id.as_str());
    h.settle();
    h.screenshot(&out_dir().join("opened-note.png")).unwrap();
    let snap = h.snapshot();
    let editor = snap.editor.expect("the switched note is open in NoteEditor");
    assert_eq!(editor.note_id, opened_id);
    assert_eq!(editor.blocks, 4, "title, paragraph, code and the trailing line");
    assert_eq!(editor.leaves_with_geometry, 4, "{editor:?}");
}

#[test]
fn code_block_honours_tab_size_two_and_scrolls_horizontally() {
    let long_line = format!("    for (x)\n\tletters\n\t    break;\n{}", "long_identifier_name_".repeat(12));
    let note = doc(
        "Code",
        vec![
            json!({ "type": "codeBlock", "attrs": { "language": null }, "content": [text(&long_line)] }),
            para(vec![json!({ "type": "noteLink", "attrs": { "id": "empty", "title": "" } })]),
        ],
    );
    let mut h = launch_stage(note, size(px(1280.), px(860.)), false);
    h.screenshot();

    let (code_key, max_x, left_before, x_for, x_letters, x_break, link_text) = h.cx.update(|cx| {
        let v = h.view.read(cx);
        let frame = v.geometry();
        let frame = frame.borrow();
        let code_block = &v.state().doc.children()[1];
        let code_key = code_block.key().get();
        let handle = v.code_scroll(code_key).expect("code scroll handle");
        let max_x = f32::from(handle.max_offset().x);
        let leaf = frame.leaves.get(&code_key).expect("code leaf geometry");
        let left_before = f32::from(leaf.geo.bounds().origin.x);
        // Verify tab-size 2 geometry: 'for' is at col 4, 'letters' at col 2, 'break;' at col 6.
        let x0 = f32::from(leaf.geo.position_for_index(0).x);
        let i_for = leaf.text.find("for").unwrap();
        let i_letters = leaf.text.find("letters").unwrap();
        let i_break = leaf.text.find("break;").unwrap();
        let x_for = f32::from(leaf.geo.position_for_index(i_for).x) - x0;
        let x_letters = f32::from(leaf.geo.position_for_index(i_letters).x) - x0;
        let x_break = f32::from(leaf.geo.position_for_index(i_break).x) - x0;
        let link_block = &v.state().doc.children()[2];
        let link_text = frame.leaves.get(&link_block.key().get()).expect("link leaf").text.to_string();
        (code_key, max_x, left_before, x_for, x_letters, x_break, link_text)
    });

    assert_eq!(link_text, "Untitled", "empty note link renders as Untitled");
    // 'for' is at 4 spaces, 'letters' at 2 spaces (ratio ~0.5), 'break;' at 6 spaces (ratio ~1.5).
    assert!(x_for > 20.0, "4 spaces should advance >20px, got {x_for}");
    assert!((x_letters - x_for * 0.5).abs() < 1.5, "tab at col 0 must sit at col 2 (half of 4 spaces): letters={x_letters}, for={x_for}");
    assert!((x_break - x_for * 1.5).abs() < 1.5, "tab + 4 spaces must sit at col 6 (1.5x of 4 spaces): break={x_break}, for={x_for}");
    assert!(max_x > 200.0, "long code line must overflow horizontally and be scrollable, max_x={max_x}");

    // Scroll horizontally by 120px and verify the leaf shifts left by ~120px.
    let view = h.view.clone();
    h.cx.update(|cx| {
        assert!(view.update(cx, |v, cx| v.scroll_code(0, 120.0, cx)));
    });
    h.screenshot();
    let left_after = h.cx.update(|cx| {
        let v = h.view.read(cx);
        let frame = v.geometry();
        let frame = frame.borrow();
        f32::from(frame.leaves.get(&code_key).expect("code leaf").geo.bounds().origin.x)
    });
    assert!((left_before - left_after - 120.0).abs() < 1.5, "code leaf should shift left by 120px: before={left_before}, after={left_after}");

    // Shift + vertical wheel over the code block scrolls it horizontally too.
    let code_bounds = h.cx.update(|cx| {
        let v = h.view.read(cx);
        v.code_scroll(code_key).unwrap().bounds()
    });
    let inside = gpui_kit::point(code_bounds.center().x, code_bounds.center().y);
    h.cx.update_window(h.window, |_, window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
                position: inside,
                pressed_button: None,
                modifiers: gpui_kit::Modifiers::default(),
            }),
            cx,
        );
        window.dispatch_event(
            gpui_kit::PlatformInput::Scroll(gpui_kit::ScrollEvent {
                position: inside,
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-80.))),
                modifiers: gpui_kit::Modifiers { shift: true, ..Default::default() },
                touch_phase: gpui_kit::TouchPhase::Moved,
                source: gpui_kit::ScrollSource::default(),
            }),
            cx,
        );
    })
    .expect("shift wheel");
    h.screenshot();
    let offset_after_shift = h.cx.update(|cx| {
        let v = h.view.read(cx);
        f32::from(v.code_scroll(code_key).unwrap().offset().x)
    });
    assert!(
        (offset_after_shift - (-200.0)).abs() < 2.0,
        "Shift+wheel should scroll code block horizontally from -120 to -200, got {offset_after_shift}"
    );

    // Platforms already turn Shift+wheel into an x delta; it must apply once, not twice.
    h.cx.update_window(h.window, |_, window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::Scroll(gpui_kit::ScrollEvent {
                position: inside,
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(-50.), px(0.))),
                modifiers: gpui_kit::Modifiers { shift: true, ..Default::default() },
                touch_phase: gpui_kit::TouchPhase::Moved,
                source: gpui_kit::ScrollSource::default(),
            }),
            cx,
        );
    })
    .expect("shift x wheel");
    let offset_after_x = h.cx.update(|cx| f32::from(h.view.read(cx).code_scroll(code_key).unwrap().offset().x));
    assert!(
        (offset_after_x - (-250.0)).abs() < 2.0,
        "Shift + x delta of 50 must scroll exactly once, from -200 to -250, got {offset_after_x}"
    );
}
