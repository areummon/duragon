//! Integration tests for unit E6 in `duragon-app`:
//! - Headless `j`/`k` over wrapped lines with real `FrameGeometry` (`VisualLines`)
//! - Block vs bar caret mode switching & `EntityInputHandler` blocking in Normal/Visual mode
//! - `VimPill` state updates, pending keys, Duragon intents, and Escape propagation to `Layers`.
use duragon_app::editor::view::NoteEditor;
use duragon_app::state::Models;
use duragon_app::verify::harness::{launch, Fixture, Harness};
use duragon_editor::text::block_texts;
use duragon_editor::vim::{Pending, VimMode};
use gpui_kit::{Entity, Focusable};
use serde_json::json;

fn active_editor(h: &mut Harness) -> Entity<NoteEditor> {
    h.cx.update(|cx| {
        Models::get(cx)
            .session
            .read(cx)
            .scope()
            .and_then(|s| s.editor.clone())
            .expect("active NoteEditor")
    })
}

fn enable_vim(h: &mut Harness) {
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.vim_mode = true, cx));
    })
    .expect("enable vim");
    let ed = active_editor(h);
    h.cx.update_window(h.window, |_, window, cx| {
        let fh = ed.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
    })
    .expect("focus editor");
    h.settle();
    h.draw();
}

#[test]
fn wrapped_lines_j_and_k_use_real_frame_geometry() {
    let long = "This is a deliberately long paragraph that is guaranteed to wrap across multiple visual lines inside the default 690 pixel Duragon page width so that vim vertical motions j and k can step visually through wrapped rows using real CosmicTextSystem shaping and FrameGeometry measurements.";
    let mut h = launch(Fixture {
        notes: vec![(
            "Wrap Test".into(),
            json!({
                "type": "doc",
                "content": [
                    { "type": "title", "content": [{ "type": "text", "text": "Wrap Test" }] },
                    { "type": "paragraph", "content": [{ "type": "text", "text": long }] },
                    { "type": "paragraph", "content": [{ "type": "text", "text": "Second block" }] }
                ]
            }),
        )],
        replace_default_note: true,
        ..Fixture::default()
    });
    enable_vim(&mut h);
    let ed = active_editor(&mut h);

    // Move to top of doc (`gg`), then down to the wrapped paragraph (`j`), then start (`0`).
    h.keys("g").keys("g").keys("j").keys("0");
    h.draw();

    let (block_start, block_end, start_pos, start_y) = h.cx.update(|cx| {
        let e = ed.read(cx);
        let doc = &e.state().doc;
        let pos = e.state().selection.head(doc);
        let r = doc.resolve(pos).expect("resolve");
        let geo = e.geometry();
        let caret = geo.borrow().caret(pos).expect("caret bounds");
        (r.start(r.depth()), r.end(r.depth()), pos.get(), f32::from(caret.origin.y))
    });
    assert_eq!(start_pos, block_start);

    // Press `j`: must land on row 1 inside the SAME wrapped paragraph (not jump to "Second block").
    h.keys("j");
    h.draw();
    let (row1_pos, row1_y) = h.cx.update(|cx| {
        let e = ed.read(cx);
        let pos = e.state().selection.head(&e.state().doc);
        let geo = e.geometry();
        let caret = geo.borrow().caret(pos).expect("caret bounds row 1");
        (pos.get(), f32::from(caret.origin.y))
    });
    assert!(
        row1_pos > block_start && row1_pos < block_end,
        "j should stay inside wrapped paragraph [{block_start}..{block_end}], got {row1_pos}"
    );
    assert!(row1_y > start_y + 5.0, "j should advance to a lower visual y ({row1_y} > {start_y})");

    // Press `k`: must step back up to row 0 inside the same paragraph.
    h.keys("k");
    h.draw();
    let (back_pos, back_y) = h.cx.update(|cx| {
        let e = ed.read(cx);
        let pos = e.state().selection.head(&e.state().doc);
        let geo = e.geometry();
        let caret = geo.borrow().caret(pos).expect("caret bounds back");
        (pos.get(), f32::from(caret.origin.y))
    });
    assert!((back_y - start_y).abs() < 2.0, "k should return to row 0 y ({back_y} vs {start_y})");
    assert_eq!(back_pos, start_pos);
}

#[test]
fn mode_switching_caret_blocking_and_vim_pill_state() {
    let mut h = launch(Fixture {
        notes: vec![(
            "Vim Note".into(),
            json!({
                "type": "doc",
                "content": [
                    { "type": "title", "content": [{ "type": "text", "text": "Vim Note" }] },
                    { "type": "paragraph", "content": [{ "type": "text", "text": "hello world" }] }
                ]
            }),
        )],
        replace_default_note: true,
        ..Fixture::default()
    });
    enable_vim(&mut h);
    let ed = active_editor(&mut h);

    // Starts in Normal mode; plain text input is blocked; vim_mode is Normal.
    h.keys("g").keys("g").keys("j").keys("0");
    h.type_text("q"); // blocked in Normal mode (unhandled printable)
    h.draw();
    h.cx.update(|cx| {
        let e = ed.read(cx);
        assert_eq!(e.vim_mode(), VimMode::Normal);
        assert_eq!(e.vim_pending(), Pending::None);
        assert_eq!(block_texts(&e.state().doc)[1], "hello world");
    });

    // Pending key updates live state (for VimPill) and Escape clears pending without leaving Normal.
    h.keys("d");
    h.draw();
    h.cx.update(|cx| {
        assert_eq!(ed.read(cx).vim_pending(), Pending::D);
    });
    h.keys("escape");
    h.draw();
    h.cx.update(|cx| {
        assert_eq!(ed.read(cx).vim_pending(), Pending::None);
        assert_eq!(ed.read(cx).vim_mode(), VimMode::Normal);
    });

    // `i` enters Insert mode (bar caret) and accepts text input.
    h.keys("i");
    h.draw();
    h.cx.update(|cx| {
        assert_eq!(ed.read(cx).vim_mode(), VimMode::Insert);
    });
    h.type_text("hi ");
    h.draw();
    h.cx.update(|cx| {
        assert_eq!(block_texts(&ed.read(cx).state().doc)[1], "hi hello world");
    });

    // Escape exits Insert -> Normal (block caret).
    h.keys("escape");
    h.draw();
    h.cx.update(|cx| {
        assert_eq!(ed.read(cx).vim_mode(), VimMode::Normal);
    });

    // `v` enters Visual mode, `w` extends, `d` deletes and returns to Normal.
    h.keys("0").keys("v").keys("w").keys("d");
    h.draw();
    h.cx.update(|cx| {
        let e = ed.read(cx);
        assert_eq!(e.vim_mode(), VimMode::Normal);
        assert_eq!(block_texts(&e.state().doc)[1], "hello world");
    });

    // Duragon intents: `za` toggles Just my words, `gs` opens Customize, Escape in Normal closes Customize.
    assert!(!h.snapshot().just_my_words);
    h.keys("z").keys("a");
    h.settle();
    assert!(h.snapshot().just_my_words);

    h.keys("g").keys("s");
    h.settle();
    assert!(h.snapshot().layers.iter().any(|l| l.starts_with("modal:customize")));
    h.keys("escape");
    h.settle();
    assert!(h.snapshot().layers.is_empty());
}
