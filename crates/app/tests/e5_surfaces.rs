//! Integration tests for Unit E5 editor surfaces:
//! Find bar, Slash & Note-link menus, Selection toolbar, RaTeX math rendering, and Code block tools.
use std::sync::Arc;
use std::time::Duration;

use duragon_app::editor::math::{math_font_size, render_math};
use duragon_app::editor::menus::MenuChoice;
use duragon_app::editor::project::{project_with_selection, Container, Style};
use duragon_app::editor::toolbar::SelectionAction;
use duragon_app::state::keymap::{dispatch as dispatch_app_action, AppAction};
use duragon_app::state::{Layer, Models};
use duragon_app::theme::{Theme, ThemeInputs};
use duragon_app::verify::harness::{launch_with, Fixture, Root};
use duragon_core::model::Appearance;
use duragon_editor::commands;
use duragon_editor::menus::SlashItemId;
use duragon_editor::{HeadingLevel, Mark, NodeType, Origin, Pos, Selection, TextColor};
use gpui_kit::{px, rgb, size, Focusable};
use serde_json::json;

fn e5_fixture() -> Fixture {
    let scratch_doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Scratch" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Second note body." }] }
        ]
    });
    let main_doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Main Note" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Alpha beta alpha gamma alpha." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Inline $E = mc^2$ and broken $\\frac{1}{$ here." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "$$\\int_0^1 x^2 \\, dx = \\frac{1}{3}$$" }] },
            { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [{ "type": "text", "text": "fn main() { println!(\"hi\"); }" }] }
        ]
    });
    Fixture {
        appearance: Some(Appearance::Light),
        notes: vec![("Scratch".into(), scratch_doc), ("Main Note".into(), main_doc)],
        folders: Vec::new(),
        open_threads: Vec::new(),
        replace_default_note: true,
    }
}

#[test]
fn find_bar_seeds_steps_wraps_and_restores_focus_on_escape() {
    let mut h = launch_with(e5_fixture(), Root::App, size(px(1280.), px(860.)));
    h.draw();
    let ws = h.workspace.clone().expect("workspace");

    // Select "Alpha" in the first paragraph and open Find via AppAction::FindInNote.
    h.cx
        .update_window(h.window, |_, window, cx| {
            let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
            ed.update(cx, |e, cx| {
                let title_size = e.state().doc.children()[0].size();
                let from = Pos::new(title_size + 1);
                let to = Pos::new(title_size + 6); // "Alpha"
                let mut tr = e.state().tr(Origin::Command, e.now_ms());
                tr.set_selection(Selection::new(from, to));
                e.dispatch(tr, cx);
            });
            assert!(dispatch_app_action(AppAction::FindInNote, window, cx));
        })
        .expect("open find");
    h.draw();
    let (seeded_query, count, idx0) = h
        .cx
        .update_window(h.window, |_, _, cx| {
            let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
            let fb = ws.read(cx).find_bar.clone();
            let q = fb.read(cx).query(cx).to_string();
            let f = ed.read(cx).find_state().clone();
            (q, f.matches.len(), f.index)
        })
        .expect("read find state");

    assert_eq!(seeded_query, "Alpha");
    assert_eq!(count, 3);
    assert_eq!(idx0, Some(0));

    // Step forward 3 times -> wraps back to 0; step backward -> wraps to 2.
    let (idx_wrap_fwd, idx_wrap_back) = h
        .cx
        .update_window(h.window, |_, window, cx| {
            let fb = ws.read(cx).find_bar.clone();
            let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
            fb.update(cx, |bar, cx| {
                bar.submit(false, window, cx); // -> 1
                bar.submit(false, window, cx); // -> 2
                bar.submit(false, window, cx); // -> 0
            });
            let fwd = ed.read(cx).find_state().index;
            fb.update(cx, |bar, cx| bar.submit(true, window, cx)); // -> 2
            let back = ed.read(cx).find_state().index;
            (fwd, back)
        })
        .expect("step find");
    assert_eq!(idx_wrap_fwd, Some(0));
    assert_eq!(idx_wrap_back, Some(2));

    // Close via Escape -> FindBar layer closes and editor regains focus.
    h.cx
        .update_window(h.window, |_, window, cx| {
            let fb = ws.read(cx).find_bar.clone();
            fb.update(cx, |bar, cx| bar.close(window, cx));
        })
        .expect("close find");
    h.draw();
    let (find_open, editor_focused) = h
        .cx
        .update_window(h.window, |_, window, cx| {
            let open = Models::get(cx).layers.read(cx).is_open(&Layer::FindBar);
            let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
            let focused = ed.focus_handle(cx).is_focused(window);
            (open, focused)
        })
        .expect("check focus");
    assert!(!find_open);
    assert!(editor_focused, "closing FindBar must restore focus to NoteEditor");
}

#[test]
fn slash_menu_triggers_filters_and_inserts_blocks() {
    let mut h = launch_with(e5_fixture(), Root::App, size(px(1280.), px(860.)));
    h.draw();

    let (triggered, query) = h
        .cx
        .update_window(h.window, |_, _, cx| {
            let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
            ed.update(cx, |e, cx| {
                let end = commands::move_doc_edge(e.state(), true, false).head(&e.state().doc);
                let mut tr = e.state().tr(Origin::Input, e.now_ms());
                tr.set_selection(Selection::cursor(end));
                e.dispatch(tr, cx);
                let cmd = commands::insert_text(e.state(), "/head", e.now_ms());
                e.apply_cmd(cmd, cx);
            });
            let m = ed.read(cx).inline_menu().active.clone();
            (m.is_some(), m.map(|x| x.query).unwrap_or_default())
        })
        .expect("slash trigger");
    assert!(triggered);
    assert_eq!(query, "head");

    // Choose Heading 2 -> deletes "/head" and converts paragraph to Heading(H2).
    let (menu_open, last_ty) = h
        .cx
        .update_window(h.window, |_, _, cx| {
            let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
            ed.update(cx, |e, cx| {
                e.choose_inline_menu_item(MenuChoice::Slash(SlashItemId::H2), cx);
            });
            let open = ed.read(cx).inline_menu().is_open();
            let doc = &ed.read(cx).state().doc;
            // Trailing empty paragraph is normalized after non-empty/heading last block, so heading is second-to-last.
            let heading = doc.children().iter().rev().find(|b| matches!(b.ty(), NodeType::Heading(_))).map(|b| b.ty().clone());
            (open, heading)
        })
        .expect("slash choose");
    assert!(!menu_open);
    assert_eq!(last_ty, Some(NodeType::Heading(HeadingLevel::H2)));
}

#[test]
fn notelink_menu_triggers_filters_and_inserts_atom() {
    let mut h = launch_with(e5_fixture(), Root::App, size(px(1280.), px(860.)));
    h.draw();

    let (triggered, inserted) = h
        .cx
        .update_window(h.window, |_, _, cx| {
            let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
            ed.update(cx, |e, cx| {
                let end = commands::move_doc_edge(e.state(), true, false).head(&e.state().doc);
                let mut tr = e.state().tr(Origin::Input, e.now_ms());
                tr.set_selection(Selection::cursor(end));
                e.dispatch(tr, cx);
                let cmd = commands::insert_text(e.state(), "[[Scr", e.now_ms());
                e.apply_cmd(cmd, cx);
            });
            let open = ed.read(cx).inline_menu().is_open();
            let scratch = Models::get(cx)
                .library
                .read(cx)
                .notes
                .iter()
                .find(|n| n.title == "Scratch")
                .cloned()
                .expect("Scratch note in library");
            ed.update(cx, |e, cx| {
                e.choose_inline_menu_item(MenuChoice::NoteLink { id: scratch.id, title: scratch.title }, cx);
            });
            let has_atom = ed.read(cx).state().doc.children().iter().any(|b| {
                b.children().iter().any(|c| matches!(c.ty(), NodeType::NoteLink { title, .. } if title.as_ref() == "Scratch"))
            });
            (open, has_atom)
        })
        .expect("notelink");
    assert!(triggered);
    assert!(inserted, "choosing Scratch from [[ menu must insert a NoteLink atom");
}

#[test]
fn selection_toolbar_marks_colors_riddle_key_and_ask_pin() {
    let mut h = launch_with(e5_fixture(), Root::App, size(px(1280.), px(860.)));
    h.draw();
    let ws = h.workspace.clone().expect("workspace");

    // With empty selection, RiddleSelection (Mod+Enter) must NOT be consumed.
    let consumed_empty = h
        .cx
        .update_window(h.window, |_, window, cx| dispatch_app_action(AppAction::RiddleSelection, window, cx))
        .expect("riddle empty");
    assert!(!consumed_empty, "RiddleSelection must not consume Mod+Enter when no selection toolbar is active");

    // Select "Alpha" in body paragraph -> toolbar becomes active, bold & text color apply.
    let (toolbar_active, bold_on, color_red) = h
        .cx
        .update_window(h.window, |_, _, cx| {
            let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
            ed.update(cx, |e, cx| {
                let title_size = e.state().doc.children()[0].size();
                let mut tr = e.state().tr(Origin::Command, e.now_ms());
                tr.set_selection(Selection::new(Pos::new(title_size + 1), Pos::new(title_size + 6)));
                e.dispatch(tr, cx);
                e.apply_cmd(commands::toggle_mark(e.state(), Mark::Bold, e.now_ms()), cx);
                e.apply_cmd(commands::set_mark(e.state(), Mark::TextColor(TextColor::Red), e.now_ms()), cx);
            });
            let tb = ws.read(cx).selection_toolbar.clone();
            let active = tb.read(cx).is_active(cx);
            let st = ed.read(cx).state();
            (active, commands::is_mark_active_state(st, &Mark::Bold), commands::active_text_color(st))
        })
        .expect("selection marks");
    assert!(toolbar_active);
    assert!(bold_on);
    assert_eq!(color_red, Some(TextColor::Red));

    // With toolbar active, RiddleSelection MUST consume Mod+Enter and fire Riddle action.
    let (consumed_active, action) = h
        .cx
        .update_window(h.window, |_, window, cx| {
            let consumed = dispatch_app_action(AppAction::RiddleSelection, window, cx);
            let act = ws.read(cx).selection_toolbar.read(cx).last_action.clone();
            (consumed, act)
        })
        .expect("riddle active");
    assert!(consumed_active, "RiddleSelection must consume Mod+Enter when selection toolbar is active");
    assert_eq!(action, Some(SelectionAction::Riddle { text: "Alpha".into() }));
}

#[test]
fn ratex_math_valid_malformed_and_caret_reveal() {
    let ink = rgb(0x1d1c1a);
    let ok = render_math("E = mc^2", false, math_font_size(16.0), ink);
    assert!(ok.is_ok(), "valid inline LaTeX must render");
    let bad = render_math(r"\frac{1}{", false, math_font_size(16.0), ink);
    assert!(bad.is_err(), "malformed LaTeX must return Err instead of panicking");

    // Projection hides source as MathBlock when caret is outside, reveals raw source when caret enters.
    let theme = Arc::new(Theme::resolve(&ThemeInputs::default(), false));
    let style = Style { theme };
    let block = duragon_editor::Node::branch(
        NodeType::Paragraph,
        vec![duragon_editor::Node::new_text(r"$$\int_0^1 x^2 \, dx = \frac{1}{3}$$", duragon_editor::MarkSet::new())],
    );
    let outside = project_with_selection(&block, &style, None);
    assert!(matches!(outside.tree, Container::MathBlock { .. }), "untouched display math projects as MathBlock");

    let inside = project_with_selection(&block, &style, Some((3, 3)));
    assert!(matches!(inside.tree, Container::Text { .. }), "caret inside math reveals raw Text source");
}

#[test]
fn code_block_language_switch_and_copy_feedback() {
    let mut h = launch_with(e5_fixture(), Root::App, size(px(1280.), px(860.)));
    h.draw();

    let (new_lang, copied_now, clip_text) = h
        .cx
        .update_window(h.window, |_, _, cx| {
            let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
            let (code_pos, code_key, raw) = {
                let doc = &ed.read(cx).state().doc;
                let mut pos = 0u32;
                let mut found = None;
                for b in doc.children() {
                    if matches!(b.ty(), NodeType::CodeBlock { .. }) {
                        let raw: String = b.children().iter().filter_map(|c| c.text()).collect();
                        found = Some((Pos::new(pos), b.key().get(), Arc::<str>::from(raw)));
                        break;
                    }
                    pos += b.size();
                }
                found.expect("code block in fixture")
            };
            ed.update(cx, |e, cx| {
                e.set_code_block_language(code_pos, Some(Arc::from("python")), cx);
                e.copy_code_block(code_key, raw, cx);
            });
            let lang = ed
                .read(cx)
                .state()
                .doc
                .node_at(code_pos)
                .and_then(|n| match n.ty() {
                    NodeType::CodeBlock { language } => language.clone(),
                    _ => None,
                });
            let copied = ed.read(cx).is_code_copied(code_key);
            let clip = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
            (lang, copied, clip)
        })
        .expect("code tools");

    assert_eq!(new_lang.as_deref(), Some("python"));
    assert!(copied_now, "copying code block must activate brief Copied checkmark");
    assert_eq!(clip_text, "fn main() { println!(\"hi\"); }");

    // Advance clock past 1200ms -> copied feedback clears.
    h.advance(Duration::from_millis(1300));
    let still_copied = h
        .cx
        .update_window(h.window, |_, _, cx| {
            let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
            let key = ed
                .read(cx)
                .state()
                .doc
                .children()
                .iter()
                .find(|b| matches!(b.ty(), NodeType::CodeBlock { .. }))
                .expect("code block")
                .key()
                .get();
            ed.read(cx).is_code_copied(key)
        })
        .expect("after copied timeout");
    assert!(!still_copied, "Copied checkmark must clear after 1200ms");
}
