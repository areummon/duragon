//! The named states `bin/parity` renders. A state is a window size, a stored appearance, a fixture,
//! and the steps that put the app in it. Every entry in [`ALL`] maps 1:1 to `<name>.png` in `baseline/`.
use std::time::Duration;

use duragon_core::model::{AiTask, Appearance, Author, DeleteMode, DrawingState, Message, Symbol, Thread, ThreadKind, ThreadStatus};
use gpui_kit::{px, size, Focusable};
use serde_json::json;

use super::harness::{launch_with, Fixture, Harness, Root};
use super::parity::Rect;
use crate::state::{CustomizePage, DragSide, Layer, MindTarget, Modal, Models, VoiceMode};
use crate::views::customize::providers::JobKind;
use crate::views::note_header::HeaderMenu;
use crate::views::sidebar::NoteMenuView;

pub struct State {
    pub name: &'static str,
    pub root: Root,
    pub size: (f32, f32),
    pub appearance: Appearance,
    /// Per-state masks skipped during parity comparison (e.g. surfaces owned by a later unit).
    pub masks: &'static [Rect],
    pub fixture: fn(Appearance) -> Fixture,
    /// Runs after boot, before the screenshot.
    pub prepare: fn(&mut Harness),
}

const QUOTE: &str = "Photosynthesis happens in the mitochondria.";

/// Baseline mock fixture (`Welcome to Duragon` + `Scratch`).
fn mock_fixture(appearance: Appearance) -> Fixture {
    let scratch_doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Scratch" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "A second note, to fill the list." }] }
        ]
    });
    let welcome_doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Welcome to Duragon" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Duragon is a quiet notebook. You write, and Claude reads along. When something is worth a second look, it asks a question in the margin instead of interrupting." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Address it by name and it answers right under your line. When a picture would help, it sketches one. You can also open the chat to talk about the whole note." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": format!("Your notes live on this machine. Try writing something wrong on purpose. {QUOTE} Then see what comes back.") }] }
        ]
    });
    Fixture {
        appearance: Some(appearance),
        notes: vec![("Scratch".into(), scratch_doc), ("Welcome to Duragon".into(), welcome_doc)],
        folders: Vec::new(),
        open_threads: vec![("Welcome to Duragon".into(), QUOTE.into())],
        replace_default_note: true,
    }
}

fn mock_fixture_with_biology(appearance: Appearance) -> Fixture {
    let mut f = mock_fixture(appearance);
    f.folders.push("Biology".into());
    f
}

fn default_fixture(appearance: Appearance) -> Fixture {
    Fixture { appearance: Some(appearance), ..Fixture::default() }
}

fn settle_shell(h: &mut Harness) {
    h.draw().advance(Duration::from_millis(600));
}

fn prep_scrolled(h: &mut Harness) {
    h.draw();
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let page = ws.read(cx).page.clone();
        page.update(cx, |p, cx| p.set_scroll_y(260.0, cx));
    })
    .expect("scroll");
    h.draw().advance(Duration::from_millis(400));
}

fn prep_page_width_drag(h: &mut Harness) {
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let page = ws.read(cx).page.clone();
        page.update(cx, |p, cx| {
            p.start_width_drag(DragSide::Right, 985.0, 690.0, cx);
            p.update_width_drag(1060.0, cx);
        });
    })
    .expect("drag");
    h.draw().advance(Duration::from_millis(300));
}

fn open_sidebar_and_settle(h: &mut Harness) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    h.draw().advance(Duration::from_millis(700));
}

fn prep_sidebar_note_menu(h: &mut Harness) {
    open_sidebar_and_settle(h);
    let ws = h.workspace.clone().expect("workspace");
    let first_id = h.snapshot().notes[0].id.clone();
    h.cx.update_window(h.window, |_, window, cx| {
        let sb = ws.read(cx).sidebar.clone();
        sb.update(cx, |sb, cx| sb.open_note_menu_for(&first_id, window, cx));
    })
    .expect("note menu");
    h.draw().advance(Duration::from_millis(350));
}

fn prep_sidebar_note_menu_move(h: &mut Harness) {
    prep_sidebar_note_menu(h);
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let sb = ws.read(cx).sidebar.clone();
        sb.update(cx, |sb, cx| sb.set_note_menu_view(NoteMenuView::Move, cx));
    })
    .expect("move view");
    h.draw().advance(Duration::from_millis(350));
}

fn prep_sidebar_settings_menu(h: &mut Harness) {
    open_sidebar_and_settle(h);
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, window, cx| {
        let sb = ws.read(cx).sidebar.clone();
        sb.update(cx, |sb, cx| sb.open_settings_menu(true, window, cx));
    })
    .expect("settings menu");
    h.draw().advance(Duration::from_millis(350));
}

fn prep_toast_undo(h: &mut Harness) {
    open_sidebar_and_settle(h);
    let first_id = h.snapshot().notes[0].id.clone();
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.delete_note(first_id, DeleteMode::Duragon, cx));
    })
    .expect("delete");
    h.settle();
    h.draw().advance(Duration::from_millis(400));
}

fn prep_palette_open(h: &mut Harness) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Palette), window, cx));
    })
    .expect("open palette");
    h.settle();
    h.draw().advance(Duration::from_millis(200));
}

fn prep_palette_query(h: &mut Harness) {
    prep_palette_open(h);
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let p = ws.read(cx).palette.clone();
        p.update(cx, |p, cx| p.set_query("Scr", cx));
    })
    .expect("palette query");
    h.settle();
    h.draw().advance(Duration::from_millis(200));
}

fn prep_palette_create(h: &mut Harness) {
    prep_palette_open(h);
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let p = ws.read(cx).palette.clone();
        p.update(cx, |p, cx| p.set_query("Brand new idea", cx));
    })
    .expect("palette create");
    h.settle();
    h.draw().advance(Duration::from_millis(200));
}

fn prep_trash_dialog(h: &mut Harness) {
    prep_toast_undo(h);
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Trash), window, cx));
    })
    .expect("open trash");
    h.settle();
    h.draw().advance(Duration::from_millis(350));
}

fn prep_trash_dialog_confirm(h: &mut Harness) {
    prep_trash_dialog(h);
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let trash = ws.read(cx).trash.clone();
        if let Some(first) = trash.read(cx).notes().first().map(|n| n.id) {
            trash.update(cx, |t, cx| t.ask_row(first, cx));
        }
    })
    .expect("trash confirm");
    h.draw().advance(Duration::from_millis(250));
}

fn prep_history_dialog(h: &mut Harness) {
    let note_id = h.snapshot().open_note_id.expect("open note id");
    let rev_doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Welcome to Duragon" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Duragon is a quiet notebook. You write, and Claude reads along in the margin." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Your notes live on this machine. Open History whenever you want to look back at an earlier draft." }] }
        ]
    });
    let rev_plain = "Welcome to Duragon\nDuragon is a quiet notebook. You write, and Claude reads along in the margin.\nYour notes live on this machine. Open History whenever you want to look back at an earlier draft.";
    let now = crate::views::time_fmt::now_ms();
    h.db()
        .maybe_snapshot(&note_id, "Welcome to Duragon", &rev_doc.to_string(), rev_plain, now)
        .expect("seed revision");

    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::History), window, cx));
    })
    .expect("open history");
    h.settle();
    h.draw().advance(Duration::from_millis(350));
}

fn prep_header_menu(h: &mut Harness, menu: HeaderMenu) {
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let header = ws.read(cx).page.read(cx).header.clone();
        header.update(cx, |hdr, cx| hdr.set_menu(Some(menu), cx));
    })
    .expect("header menu");
    h.draw().advance(Duration::from_millis(350));
}

fn prep_header_mind_menu(h: &mut Harness) {
    prep_header_menu(h, HeaderMenu::Mind);
}

fn prep_header_mode_menu(h: &mut Harness) {
    prep_header_menu(h, HeaderMenu::Mode);
}

fn prep_header_export_menu(h: &mut Harness) {
    prep_header_menu(h, HeaderMenu::Export);
}

fn prep_tell_card(h: &mut Harness) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::TellCard, window, cx));
    })
    .expect("open tell card");
    h.draw().advance(Duration::from_millis(500));
}

fn prep_tell_card_typed(h: &mut Harness) {
    prep_tell_card(h);
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let tc = ws.read(cx).page.read(cx).tell_card.clone();
        tc.update(cx, |t, cx| t.set_draft("Prep for an exam. Be tough on hand-waving.", cx));
    })
    .expect("type tell card");
    h.draw().advance(Duration::from_millis(200));
}

fn prep_brief_saved(h: &mut Harness) {
    prep_tell_card_typed(h);
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, window, cx| {
        let tc = ws.read(cx).page.read(cx).tell_card.clone();
        tc.update(cx, |t, cx| t.save(window, cx));
    })
    .expect("save tell card");
    h.settle();
    h.draw().advance(Duration::from_millis(500));
}

fn prep_customize_page(h: &mut Harness, page: CustomizePage) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::Customize(page)), window, cx));
    })
    .expect("open customize");
    h.settle();
    h.draw().advance(Duration::from_millis(500));
}

fn prep_customize_general(h: &mut Harness) {
    prep_customize_page(h, CustomizePage::General);
}
fn prep_customize_appearance(h: &mut Harness) {
    prep_customize_page(h, CustomizePage::Appearance);
}
fn prep_customize_keyboard(h: &mut Harness) {
    prep_customize_page(h, CustomizePage::Keyboard);
}
fn prep_customize_keyboard_vim(h: &mut Harness) {
    prep_customize_page(h, CustomizePage::Keyboard);
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx)
            .settings
            .update(cx, |s, cx| s.update(|v| v.vim_mode = true, cx));
    })
    .expect("enable vim");
    h.settle();
    h.draw().advance(Duration::from_millis(600));
}
fn prep_customize_providers(h: &mut Harness) {
    prep_customize_page(h, CustomizePage::Providers);
}
fn prep_customize_providers_model_picker(h: &mut Harness) {
    prep_customize_page(h, CustomizePage::Providers);
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, window, cx| {
        let cust = ws.read(cx).customize.clone();
        cust.update(cx, |c, cx| c.open_model_picker(JobKind::Read, window, cx));
    })
    .expect("open model picker");
    h.draw().advance(Duration::from_millis(600));
}
fn prep_customize_minds(h: &mut Harness) {
    prep_customize_page(h, CustomizePage::Minds);
}
fn prep_customize_about(h: &mut Harness) {
    prep_customize_page(h, CustomizePage::About);
}
fn prep_customize_voice(h: &mut Harness) {
    prep_customize_page(h, CustomizePage::Voice);
}
fn prep_customize_help(h: &mut Harness) {
    prep_customize_page(h, CustomizePage::Help);
}

fn prep_mind_dialog(h: &mut Harness) {
    prep_customize_page(h, CustomizePage::Minds);
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::Mind(MindTarget::New { assign: false })), window, cx));
    })
    .expect("open mind dialog");
    h.draw().advance(Duration::from_millis(500));
}

fn prep_mind_dialog_preset(h: &mut Harness) {
    prep_mind_dialog(h);
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let md = ws.read(cx).mind_dialog.clone();
        md.update(cx, |d, cx| d.select_preset(Some("Staff engineer"), cx));
    })
    .expect("select staff engineer preset");
    h.draw().advance(Duration::from_millis(400));
}

fn rich_fixture(appearance: Appearance) -> Fixture {
    let scratch_doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Scratch" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "A second note, to fill the list." }] }
        ]
    });
    let welcome_doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Welcome to Duragon" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Duragon is a quiet notebook. You write, and Claude reads along. When something is worth a second look, it asks a question in the margin instead of interrupting." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Address it by name and it answers right under your line. When a picture would help, it sketches one. You can also open the chat to talk about the whole note." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": format!("Your notes live on this machine. Try writing something wrong on purpose. {QUOTE} Then see what comes back.") }] },
            { "type": "paragraph", "content": [{ "type": "noteLink", "attrs": { "id": "scratch", "title": "Scratch" } }, { "type": "text", "text": " " }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Energy is $E = mc^2$ here." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "$$\\int_0^1 x^2 \\, dx = \\frac{1}{3}$$" }] },
            { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [{ "type": "text", "text": "fn main() { let x = 42; println!(\"{}\", x); }" }] },
            { "type": "blockquote", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "A quote line" }] }] },
            { "type": "bulletList", "content": [
                { "type": "listItem", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "first item" }] }] },
                { "type": "listItem", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "second item" }] }] }
            ] },
            { "type": "orderedList", "attrs": { "start": 1, "type": null }, "content": [
                { "type": "listItem", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "numbered" }] }] }
            ] },
            { "type": "heading", "attrs": { "level": 2 }, "content": [{ "type": "text", "text": "A heading" }] },
            { "type": "horizontalRule" }
        ]
    });
    Fixture {
        appearance: Some(appearance),
        notes: vec![("Scratch".into(), scratch_doc), ("Welcome to Duragon".into(), welcome_doc)],
        folders: Vec::new(),
        open_threads: vec![("Welcome to Duragon".into(), QUOTE.into())],
        replace_default_note: true,
    }
}

fn prep_find_bar(h: &mut Harness) {
    h.draw();
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::FindBar, window, cx));
        let fb = ws.read(cx).find_bar.clone();
        fb.update(cx, |bar, cx| bar.set_query("he", cx));
    })
    .expect("find bar");
    h.draw().advance(Duration::from_millis(300));
}

fn type_in_last_paragraph(h: &mut Harness, text: &str) {
    h.draw();
    h.cx.update_window(h.window, |_, window, cx| {
        let Some(editor) = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()) else { return };
        let fh = editor.focus_handle(cx);
        window.focus(&fh, cx);
        editor.update(cx, |ed, cx| {
            let end = duragon_editor::commands::move_doc_edge(ed.state(), true, false).head(&ed.state().doc);
            let mut tr = ed.state().tr(duragon_editor::Origin::Input, ed.now_ms());
            tr.set_selection(duragon_editor::Selection::cursor(end));
            ed.dispatch(tr, cx);
            let cmd = duragon_editor::commands::insert_text(ed.state(), text, ed.now_ms());
            ed.apply_cmd(cmd, cx);
        });
    })
    .expect("type in last paragraph");
    h.draw().advance(Duration::from_millis(300));
}

fn prep_slash_menu(h: &mut Harness) {
    type_in_last_paragraph(h, "/");
}

fn prep_slash_menu_filtered(h: &mut Harness) {
    type_in_last_paragraph(h, "/head");
}

fn prep_notelink_menu(h: &mut Harness) {
    type_in_last_paragraph(h, "[[");
}

fn prep_notelink_inserted(h: &mut Harness) {
    type_in_last_paragraph(h, "[[");
    h.cx.update_window(h.window, |_, _, cx| {
        let Some(editor) = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()) else { return };
        let scratch = Models::get(cx)
            .library
            .read(cx)
            .notes
            .iter()
            .find(|n| n.title == "Scratch")
            .cloned();
        if let Some(n) = scratch {
            editor.update(cx, |ed, cx| {
                ed.choose_inline_menu_item(
                    crate::editor::menus::MenuChoice::NoteLink { id: n.id, title: n.title },
                    cx,
                );
            });
        }
    })
    .expect("choose notelink");
    h.draw().advance(Duration::from_millis(300));
}

fn prep_selection_menu(h: &mut Harness) {
    h.draw();
    h.cx.update_window(h.window, |_, window, cx| {
        let Some(editor) = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()) else { return };
        let fh = editor.focus_handle(cx);
        window.focus(&fh, cx);
        editor.update(cx, |ed, cx| {
            // Select "Duragon is a quiet notebook. You writ" at start of first body paragraph.
            let title_size = ed.state().doc.children()[0].size();
            let from = duragon_editor::Pos::new(title_size + 1);
            let to = duragon_editor::Pos::new(title_size + 1 + 37);
            let mut tr = ed.state().tr(duragon_editor::Origin::Command, ed.now_ms());
            tr.set_selection(duragon_editor::Selection::new(from, to));
            ed.dispatch(tr, cx);
        });
    })
    .expect("select text");
    h.draw().advance(Duration::from_millis(300));
}

fn prep_selection_ask(h: &mut Harness) {
    prep_selection_menu(h);
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, window, cx| {
        let tb = ws.read(cx).selection_toolbar.clone();
        tb.update(cx, |t, cx| t.start_ask(window, cx));
    })
    .expect("start ask");
    h.draw().advance(Duration::from_millis(300));
}

/// Lets the gallery's entrances finish, so the screenshot shows each surface open.
fn let_motion_finish(h: &mut Harness) {
    h.draw().advance(Duration::from_millis(800));
}

fn prep_vim_pill_normal(h: &mut Harness) {
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.vim_mode = true, cx));
    })
    .expect("enable vim");
    h.settle();
    h.draw().advance(Duration::from_millis(600));
}

fn prep_vim_pill_insert(h: &mut Harness) {
    prep_vim_pill_normal(h);
    h.cx.update_window(h.window, |_, _, cx| {
        if let Some(ed) = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()) {
            ed.update(cx, |e, cx| e.set_vim_mode(duragon_editor::vim::VimMode::Insert, cx));
        }
    })
    .expect("vim insert mode");
    h.draw().advance(Duration::from_millis(200));
}

const SAMPLE_DRAWING_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 170" style="fill:none;stroke-linecap:round;stroke-linejoin:round">
<g data-step="1" data-caption="Light comes in">
<path d="M20 30 Q40 52 62 74" stroke="var(--ink)" stroke-width="1.3" marker-end="url(#arrow)"/>
<path d="M30 20 Q52 44 74 66" stroke="var(--ink)" stroke-width="1.6"/>
<text x="10" y="14" font-size="12" fill="var(--graphite)" style="font-family:var(--font-sans)">sunlight</text>
</g>
<g data-step="2" data-caption="The chloroplast catches it">
<path d="M110 100 Q112 70 160 68 Q208 70 210 100 Q208 130 160 132 Q112 130 110 100 Z" stroke="var(--ink)" stroke-width="1.6" style="fill:var(--riddle-wash)"/>
<path d="M135 100 Q160 88 186 100" stroke="var(--faint)" stroke-width="1.2"/>
<text x="124" y="156" font-size="14" fill="var(--ink)" style="font-family:var(--font-voice)">chloroplast</text>
</g>
<g data-step="3" data-caption="Sugar and oxygen come out">
<path d="M214 98 Q250 94 288 98" stroke="var(--ink)" stroke-width="1.3" marker-end="url(#arrow)"/>
<text x="232" y="86" font-size="12" fill="var(--graphite)" style="font-family:var(--font-sans)">sugar + O2</text>
</g>
</svg>"#;

const RICH_CHAT_PROMPT: &str = "Show me the formula and some code for it";

fn rich_chat_answer() -> String {
    [
        "The area grows with the square of the radius, $A = \\pi r^2$, so doubling $r$ quadruples it. Summed over thin rings it is",
        "$$A = \\int_0^r 2\\pi s\\,ds = \\pi r^2$$",
        "In code, `area(r)` is one line:",
        "```python\nimport math\n\ndef area(r: float) -> float:\n    return math.pi * r ** 2  # square of the radius\n```",
        "What happens to $A$ when $r$ is negative?",
    ]
    .join("\n\n")
}

fn rich_chat_symbols() -> Vec<Symbol> {
    vec![
        Symbol { tex: "A".into(), meaning: "area of the circle".into() },
        Symbol { tex: "\\pi".into(), meaning: "circumference over diameter, about 3.14".into() },
        Symbol { tex: "r".into(), meaning: "radius of the circle".into() },
        Symbol { tex: "s".into(), meaning: "radius of one thin ring".into() },
    ]
}

fn prep_chat_empty(h: &mut Harness) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Chat, window, cx));
    })
    .expect("open chat");
    h.settle();
    h.draw().advance(Duration::from_millis(600));
}

fn prep_chat_waiting(h: &mut Harness) {
    prep_chat_empty(h);
    let note_id = h.snapshot().open_note_id.expect("open note id");
    h.cx.update_window(h.window, |_, _, cx| {
        if let Some(chat) = Models::get(cx).session.read(cx).scope().map(|s| s.chat.clone()) {
            let msg = Message {
                id: "m-user-1".into(),
                note_id: note_id.clone(),
                thread_id: None,
                author: Author::You,
                text: RICH_CHAT_PROMPT.into(),
                drawing: DrawingState::None,
                svg: None,
                sources: Vec::new(),
                symbols: Vec::new(),
                trimmed: false,
                created_at: 1,
            };
            chat.update(cx, |c, cx| c.seed(vec![msg], String::new(), true, cx));
        }
    })
    .expect("seed waiting chat");
    h.draw().advance(Duration::from_millis(300));
}

fn prep_chat_reply(h: &mut Harness) {
    prep_chat_empty(h);
    let note_id = h.snapshot().open_note_id.expect("open note id");
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let chat_panel = ws.read(cx).chat.clone();
        chat_panel.update(cx, |panel, cx| panel.set_forced_drawing_step(Some(2), cx));
        if let Some(chat) = Models::get(cx).session.read(cx).scope().map(|s| s.chat.clone()) {
            let user_msg = Message {
                id: "m-user-1".into(),
                note_id: note_id.clone(),
                thread_id: None,
                author: Author::You,
                text: RICH_CHAT_PROMPT.into(),
                drawing: DrawingState::None,
                svg: None,
                sources: Vec::new(),
                symbols: Vec::new(),
                trimmed: false,
                created_at: 1,
            };
            let reply_msg = Message {
                id: "m-mind-1".into(),
                note_id: note_id.clone(),
                thread_id: None,
                author: Author::Riddled,
                text: rich_chat_answer(),
                drawing: DrawingState::Done,
                svg: Some(SAMPLE_DRAWING_SVG.into()),
                sources: Vec::new(),
                symbols: rich_chat_symbols(),
                trimmed: false,
                created_at: 2,
            };
            chat.update(cx, |c, cx| c.seed(vec![user_msg, reply_msg], String::new(), false, cx));
        }
    })
    .expect("seed chat reply");
    h.draw().advance(Duration::from_millis(400));
}

fn prep_chat_pinned(h: &mut Harness) {
    prep_chat_reply(h);
    h.cx.update_window(h.window, |_, _, cx| {
        if let Some(chat) = Models::get(cx).session.read(cx).scope().map(|s| s.chat.clone()) {
            chat.update(cx, |c, cx| c.set_pinned(true, cx));
        }
    })
    .expect("pin chat");
    h.draw().advance(Duration::from_millis(500));
}

fn prep_drawing_dialog(h: &mut Harness) {
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, window, cx| {
        let dialog = ws.read(cx).drawing_dialog.clone();
        dialog.update(cx, |d, cx| d.set_forced_step(Some(2), cx));
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::Drawing(SAMPLE_DRAWING_SVG.into())), window, cx));
    })
    .expect("open drawing dialog");
    h.draw().advance(Duration::from_millis(400));
}

fn prep_listening_pill(h: &mut Harness) {
    h.cx.update_window(h.window, |_, _, cx| {
        let models = Models::cloned(cx);
        // `run4.sh` captures `listening-pill` right after releasing `page-width-drag` at 840px.
        models.settings.update(cx, |s, cx| s.update(|v| v.page_width = Some(840.0), cx));
        models.voice.update(cx, |v, cx| v.seed_listening(VoiceMode::Hands, [0.2, 0.6, 0.9, 0.4, 0.15], cx));
    })
    .expect("seed listening pill");
    h.draw().advance(Duration::from_millis(500));
}

fn prep_just_my_words(h: &mut Harness) {
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.just_my_words = true, cx));
    })
    .expect("just my words");
    h.settle();
    h.draw().advance(Duration::from_millis(500));
}

fn first_question_thread_id(h: &mut Harness) -> String {
    h.draw();
    let mut found = None;
    h.cx.update_window(h.window, |_, _, cx| {
        if let Some(scope) = Models::get(cx).session.read(cx).scope() {
            found = scope
                .threads
                .read(cx)
                .list
                .iter()
                .find(|t| t.kind == ThreadKind::Question)
                .map(|t| t.id.clone());
        }
    })
    .expect("read thread id");
    found.expect("seeded question thread")
}

fn prep_thread_open(h: &mut Harness) {
    let tid = first_question_thread_id(h);
    h.cx.update_window(h.window, |_, window, cx| {
        if let Some(threads) = Models::get(cx).session.read(cx).scope().map(|s| s.threads.clone()) {
            threads.update(cx, |th, cx| th.open_thread_in(Some(tid), window, cx));
        }
    })
    .expect("open thread");
    h.draw().advance(Duration::from_millis(1600));
}

fn prep_thread_menu(h: &mut Harness) {
    let tid = first_question_thread_id(h);
    prep_thread_open(h);
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let margin = ws.read(cx).page.read(cx).margin.clone();
        margin.update(cx, |m, cx| m.set_thread_menu(&tid, true, cx));
    })
    .expect("open thread menu");
    h.draw().advance(Duration::from_millis(300));
}

fn prep_thread_dialog(h: &mut Harness) {
    let tid = first_question_thread_id(h);
    prep_thread_open(h);
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::ThreadFull(tid)), window, cx));
    })
    .expect("open thread dialog");
    h.draw().advance(Duration::from_millis(500));
}

const CHLOROPHYLL_PROMPT: &str = "Duragon, what is chlorophyll?";
const CHLOROPHYLL_REPLY: &str =
    "Here is how I would put it: what is chlorophyll comes down to a few moving parts that depend on each other. Tell me where that does not fit what you had in mind.";
const STROMA_LINE: &str = "The light reactions make ATP in the stroma of the leaf.";
const STROMA_QUESTION: &str = "What happens at the edges here, when the input is empty or enormous?";

fn chlorophyll_fixture(appearance: Appearance) -> Fixture {
    let mut f = mock_fixture(appearance);
    f.notes[1].1 = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Welcome to Duragon" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Duragon is a quiet notebook. You write, and Claude reads along. When something is worth a second look, it asks a question in the margin instead of interrupting." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Address it by name and it answers right under your line. When a picture would help, it sketches one. You can also open the chat to talk about the whole note." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": format!("Your notes live on this machine. Try writing something wrong on purpose. {QUOTE} Then see what comes back.") }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": CHLOROPHYLL_PROMPT }] },
            { "type": "paragraph" }
        ]
    });
    f
}

fn reading_pencil_fixture(appearance: Appearance) -> Fixture {
    let mut f = mock_fixture(appearance);
    f.notes[1].1 = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Welcome to Duragon" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Duragon is a quiet notebook. You write, and Claude reads along. When something is worth a second look, it asks a question in the margin instead of interrupting." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Address it by name and it answers right under your line. When a picture would help, it sketches one. You can also open the chat to talk about the whole note." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": format!("Your notes live on this machine. Try writing something wrong on purpose. {QUOTE} Then see what comes back.") }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": CHLOROPHYLL_PROMPT }] },
            { "type": "paragraph" },
            { "type": "paragraph", "content": [{ "type": "text", "text": STROMA_LINE }] }
        ]
    });
    f
}

fn seed_inline_answer(h: &mut Harness) -> String {
    let note_id = h.snapshot().open_note_id.expect("open note id");
    let tid = "inline-reply-1".to_string();
    h.cx.update_window(h.window, |_, _, cx| {
        if let Some(threads) = Models::get(cx).session.read(cx).scope().map(|s| s.threads.clone()) {
            let thread = Thread {
                id: tid.clone(),
                note_id: note_id.clone(),
                kind: ThreadKind::Reply,
                quote: CHLOROPHYLL_PROMPT.into(),
                context: String::new(),
                status: ThreadStatus::Open,
                pinned: false,
                created_at: 2,
                messages: vec![Message {
                    id: "inline-msg-1".into(),
                    note_id: note_id.clone(),
                    thread_id: Some(tid.clone()),
                    author: Author::Riddled,
                    text: CHLOROPHYLL_REPLY.into(),
                    drawing: DrawingState::None,
                    svg: None,
                    sources: Vec::new(),
                    symbols: Vec::new(),
                    trimmed: false,
                    created_at: 2,
                }],
            };
            threads.update(cx, |th, cx| th.seed_thread(thread, false, cx));
        }
    })
    .expect("seed inline answer");
    tid
}

fn prep_inline_answer_thinking(h: &mut Harness) {
    h.draw();
    h.cx.update_window(h.window, |_, _, cx| {
        if let Some(threads) = Models::get(cx).session.read(cx).scope().map(|s| s.threads.clone()) {
            threads.update(cx, |th, cx| th.seed_thinking(AiTask::Answer, CHLOROPHYLL_PROMPT.into(), cx));
        }
    })
    .expect("seed answer thinking");
    h.draw().advance(Duration::from_millis(700));
}

fn prep_inline_answer(h: &mut Harness) {
    h.draw();
    seed_inline_answer(h);
    h.draw().advance(Duration::from_millis(600));
}

fn prep_inline_answer_open(h: &mut Harness) {
    h.draw();
    let tid = seed_inline_answer(h);
    h.cx.update_window(h.window, |_, window, cx| {
        if let Some(threads) = Models::get(cx).session.read(cx).scope().map(|s| s.threads.clone()) {
            threads.update(cx, |th, cx| th.open_thread_in(Some(tid), window, cx));
        }
    })
    .expect("open inline answer");
    h.draw().advance(Duration::from_millis(900));
}

fn prep_reading_pencil(h: &mut Harness) {
    h.draw();
    seed_inline_answer(h);
    h.cx.update_window(h.window, |_, _, cx| {
        if let Some(threads) = Models::get(cx).session.read(cx).scope().map(|s| s.threads.clone()) {
            threads.update(cx, |th, cx| th.seed_thinking(AiTask::Read, STROMA_LINE.into(), cx));
        }
    })
    .expect("seed reading pencil");
    h.draw().advance(Duration::from_millis(700));
}

fn prep_thread_arrived(h: &mut Harness) {
    h.draw();
    seed_inline_answer(h);
    let note_id = h.snapshot().open_note_id.expect("open note id");
    h.cx.update_window(h.window, |_, _, cx| {
        if let Some(threads) = Models::get(cx).session.read(cx).scope().map(|s| s.threads.clone()) {
            let thread = Thread {
                id: "arrived-q-2".into(),
                note_id: note_id.clone(),
                kind: ThreadKind::Question,
                quote: STROMA_LINE.into(),
                context: String::new(),
                status: ThreadStatus::Open,
                pinned: false,
                created_at: i64::MAX - 1,
                messages: vec![Message {
                    id: "arrived-msg-2".into(),
                    note_id: note_id.clone(),
                    thread_id: Some("arrived-q-2".into()),
                    author: Author::Riddled,
                    text: STROMA_QUESTION.into(),
                    drawing: DrawingState::None,
                    svg: None,
                    sources: Vec::new(),
                    symbols: Vec::new(),
                    trimmed: false,
                    created_at: i64::MAX - 1,
                }],
            };
            threads.update(cx, |th, cx| th.seed_thread(thread, false, cx));
        }
    })
    .expect("seed arrived thread");
    h.draw().advance(Duration::from_millis(600));
}

fn prep_marks_card_open(h: &mut Harness) {
    let tid = first_question_thread_id(h);
    h.cx.update_window(h.window, |_, window, cx| {
        if let Some(threads) = Models::get(cx).session.read(cx).scope().map(|s| s.threads.clone()) {
            threads.update(cx, |th, cx| th.open_thread_in(Some(tid), window, cx));
        }
    })
    .expect("open marks card");
    h.draw().advance(Duration::from_millis(1200));
}

/// Every named parity state. Every entry here must map to an existing `<name>.png` in the baseline directory.
pub const ALL: &[State] = &[
    State { name: "app-default-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: settle_shell },
    State { name: "app-default-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: settle_shell },
    State { name: "app-scrolled-light", root: Root::App, size: (1280., 520.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_scrolled },
    State { name: "app-scrolled-dark", root: Root::App, size: (1280., 520.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_scrolled },
    State { name: "page-width-drag-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_page_width_drag },
    State { name: "page-width-drag-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_page_width_drag },
    State { name: "sidebar-open-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: open_sidebar_and_settle },
    State { name: "sidebar-open-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: open_sidebar_and_settle },
    State { name: "sidebar-folder-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture_with_biology, prepare: open_sidebar_and_settle },
    State { name: "sidebar-folder-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture_with_biology, prepare: open_sidebar_and_settle },
    State { name: "sidebar-note-menu-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_sidebar_note_menu },
    State { name: "sidebar-note-menu-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_sidebar_note_menu },
    State { name: "sidebar-note-menu-move-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_sidebar_note_menu_move },
    State { name: "sidebar-note-menu-move-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_sidebar_note_menu_move },
    State { name: "sidebar-settings-menu-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_sidebar_settings_menu },
    State { name: "sidebar-settings-menu-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_sidebar_settings_menu },
    State { name: "toast-undo-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture_with_biology, prepare: prep_toast_undo },
    State { name: "toast-undo-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture_with_biology, prepare: prep_toast_undo },
    State { name: "palette-open-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_palette_open },
    State { name: "palette-open-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_palette_open },
    State { name: "palette-query-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_palette_query },
    State { name: "palette-query-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_palette_query },
    State { name: "palette-create-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_palette_create },
    State { name: "palette-create-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_palette_create },
    State { name: "trash-dialog-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture_with_biology, prepare: prep_trash_dialog },
    State { name: "trash-dialog-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture_with_biology, prepare: prep_trash_dialog },
    State { name: "trash-dialog-confirm-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture_with_biology, prepare: prep_trash_dialog_confirm },
    State { name: "trash-dialog-confirm-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture_with_biology, prepare: prep_trash_dialog_confirm },
    State { name: "history-dialog-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_history_dialog },
    State { name: "history-dialog-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_history_dialog },
    State { name: "header-mind-menu-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_header_mind_menu },
    State { name: "header-mind-menu-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_header_mind_menu },
    State { name: "header-mode-menu-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_header_mode_menu },
    State { name: "header-mode-menu-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_header_mode_menu },
    State { name: "header-export-menu-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_header_export_menu },
    State { name: "header-export-menu-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_header_export_menu },
    State { name: "tell-card-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_tell_card },
    State { name: "tell-card-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_tell_card },
    State { name: "tell-card-typed-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_tell_card_typed },
    State { name: "tell-card-typed-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_tell_card_typed },
    State { name: "brief-saved-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_brief_saved },
    State { name: "brief-saved-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_brief_saved },
    State { name: "customize-general-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_customize_general },
    State { name: "customize-general-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_customize_general },
    State { name: "customize-appearance-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_customize_appearance },
    State { name: "customize-appearance-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_customize_appearance },
    State { name: "customize-keyboard-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_customize_keyboard },
    State { name: "customize-keyboard-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_customize_keyboard },
    State { name: "customize-keyboard-vim-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_customize_keyboard_vim },
    State { name: "customize-keyboard-vim-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_customize_keyboard_vim },
    State { name: "customize-providers-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_customize_providers },
    State { name: "customize-providers-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_customize_providers },
    State { name: "customize-providers-model-picker-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_customize_providers_model_picker },
    State { name: "customize-providers-model-picker-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_customize_providers_model_picker },
    State { name: "customize-minds-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_customize_minds },
    State { name: "customize-minds-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_customize_minds },
    State { name: "customize-about-you-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_customize_about },
    State { name: "customize-about-you-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_customize_about },
    State { name: "customize-voice-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_customize_voice },
    State { name: "customize-voice-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_customize_voice },
    State { name: "customize-help-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_customize_help },
    State { name: "customize-help-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_customize_help },
    State { name: "mind-dialog-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_mind_dialog },
    State { name: "mind-dialog-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_mind_dialog },
    State { name: "mind-dialog-preset-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_mind_dialog_preset },
    State { name: "mind-dialog-preset-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_mind_dialog_preset },
    State { name: "vim-pill-normal-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_vim_pill_normal },
    State { name: "vim-pill-normal-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_vim_pill_normal },
    State { name: "vim-pill-insert-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_vim_pill_insert },
    State { name: "vim-pill-insert-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_vim_pill_insert },
    // E5: editor surfaces
    State { name: "find-bar-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: rich_fixture, prepare: prep_find_bar },
    State { name: "find-bar-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: rich_fixture, prepare: prep_find_bar },
    State { name: "slash-menu-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_slash_menu },
    State { name: "slash-menu-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_slash_menu },
    State { name: "slash-menu-filtered-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_slash_menu_filtered },
    State { name: "slash-menu-filtered-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_slash_menu_filtered },
    State { name: "notelink-menu-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_notelink_menu },
    State { name: "notelink-menu-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_notelink_menu },
    State { name: "notelink-inserted-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_notelink_inserted },
    State { name: "notelink-inserted-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_notelink_inserted },
    State { name: "selection-menu-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_selection_menu },
    State { name: "selection-menu-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_selection_menu },
    State { name: "selection-ask-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_selection_ask },
    State { name: "selection-ask-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_selection_ask },
    // P7: chat panel, InkText & AI drawings
    State { name: "chat-empty-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_chat_empty },
    State { name: "chat-empty-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_chat_empty },
    State { name: "chat-narrow-light", root: Root::App, size: (760., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_chat_empty },
    State { name: "chat-narrow-dark", root: Root::App, size: (760., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_chat_empty },
    State { name: "chat-waiting-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_chat_waiting },
    State { name: "chat-waiting-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_chat_waiting },
    State { name: "chat-reply-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_chat_reply },
    State { name: "chat-reply-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_chat_reply },
    State { name: "chat-pinned-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_chat_pinned },
    State { name: "chat-pinned-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_chat_pinned },
    State { name: "drawing-dialog-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_drawing_dialog },
    State { name: "drawing-dialog-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_drawing_dialog },
    State { name: "drawing-done-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: settle_shell },
    State { name: "drawing-done-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: settle_shell },
    State { name: "drawing-pending-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: settle_shell },
    State { name: "drawing-pending-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: settle_shell },
    // P9: voice listening pill
    State { name: "listening-pill-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_listening_pill },
    State { name: "listening-pill-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_listening_pill },
    // P8: margin, threads, reading pencil, marks mode, inline answers, just-my-words
    State { name: "just-my-words-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_just_my_words },
    State { name: "just-my-words-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_just_my_words },
    State { name: "thread-open-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_thread_open },
    State { name: "thread-open-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_thread_open },
    State { name: "thread-menu-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_thread_menu },
    State { name: "thread-menu-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_thread_menu },
    State { name: "thread-dialog-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_thread_dialog },
    State { name: "thread-dialog-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_thread_dialog },
    State { name: "thread-arrived-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: reading_pencil_fixture, prepare: prep_thread_arrived },
    State { name: "thread-arrived-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: reading_pencil_fixture, prepare: prep_thread_arrived },
    State { name: "reading-pencil-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: reading_pencil_fixture, prepare: prep_reading_pencil },
    State { name: "reading-pencil-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: reading_pencil_fixture, prepare: prep_reading_pencil },
    State { name: "marks-mode-light", root: Root::App, size: (1000., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: settle_shell },
    State { name: "marks-mode-dark", root: Root::App, size: (1000., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: settle_shell },
    State { name: "marks-card-open-light", root: Root::App, size: (1000., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_marks_card_open },
    State { name: "marks-card-open-dark", root: Root::App, size: (1000., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_marks_card_open },
    State { name: "inline-answer-thinking-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: chlorophyll_fixture, prepare: prep_inline_answer_thinking },
    State { name: "inline-answer-thinking-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: chlorophyll_fixture, prepare: prep_inline_answer_thinking },
    State { name: "inline-answer-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: chlorophyll_fixture, prepare: prep_inline_answer },
    State { name: "inline-answer-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: chlorophyll_fixture, prepare: prep_inline_answer },
    State { name: "inline-answer-open-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: chlorophyll_fixture, prepare: prep_inline_answer_open },
    State { name: "inline-answer-open-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: chlorophyll_fixture, prepare: prep_inline_answer_open },
];

/// Kit gallery render states (not baseline-backed screens; rendered via `parity --gallery`).
pub const GALLERY: &[State] = &[
    State { name: "gallery-light", root: Root::Gallery, size: (1180., 1080.), appearance: Appearance::Light, masks: &[], fixture: default_fixture, prepare: let_motion_finish },
    State { name: "gallery-dark", root: Root::Gallery, size: (1180., 1080.), appearance: Appearance::Dark, masks: &[], fixture: default_fixture, prepare: let_motion_finish },
];

pub fn find(name: &str) -> Option<&'static State> {
    ALL.iter().find(|s| s.name == name)
}

impl State {
    pub fn launch(&self) -> Harness {
        let fixture = (self.fixture)(self.appearance);
        let mut h = launch_with(fixture, self.root, size(px(self.size.0), px(self.size.1)));
        (self.prepare)(&mut h);
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify::parity::{baseline_dir, compare, shift, DEFAULT_ALLOW};

    #[test]
    fn the_gallery_settles_without_redrawing_forever() {
        // A refresh that notifies global observers every frame keeps the headless clock from ever parking.
        for state in GALLERY {
            state.launch();
        }
    }

    #[test]
    fn every_named_state_maps_to_an_existing_baseline_file() {
        let Some(dir) = baseline_dir() else {
            eprintln!("skipped: {} is not set", crate::verify::parity::BASELINE_ENV);
            return;
        };
        assert!(dir.is_dir(), "baseline directory missing: {}", dir.display());
        assert!(!ALL.is_empty(), "states::ALL must not be empty");
        for state in ALL {
            let path = dir.join(format!("{}.png", state.name));
            assert!(path.is_file(), "state {:?} has no baseline file at {}", state.name, path.display());
        }
    }

    #[test]
    fn one_pixel_shifted_baselines_pass_default_threshold() {
        let Some(dir) = baseline_dir() else {
            eprintln!("skipped: {} is not set", crate::verify::parity::BASELINE_ENV);
            return;
        };
        for name in ["app-default-light", "app-default-dark", "header-mind-menu-light", "customize-general-dark"] {
            let path = dir.join(format!("{name}.png"));
            let base = image::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).to_rgba8();
            for (dx, dy) in [(1, 0), (0, 1)] {
                let (report, _) = compare(&shift(&base, dx, dy), &base);
                assert!(
                    report.matches(DEFAULT_ALLOW),
                    "{name} shifted ({dx},{dy}) should pass DEFAULT_ALLOW ({DEFAULT_ALLOW}): {:.4}% ({} regions)",
                    report.fraction() * 100.0,
                    report.regions.len(),
                );
            }
        }
    }
}
