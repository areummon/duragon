//! Parity2 `textfield` unit: the shared text input (caret, selection, word keys, clipboard, IME, cap, mask,
//! Enter policy) and the surfaces that moved onto it.
#![cfg(feature = "test-support")]

use std::cell::RefCell;
use std::rc::Rc;

use duragon_app::ui::text_field::{EnterKey, TextField, TextFieldEvent};
use duragon_app::verify::drive::{execute, DriveCommand};
use duragon_app::verify::harness::bare;
use gpui_kit::{
    div, px, size, AnyWindowHandle, AppContext, ClipboardItem, Context, Entity, EntityInputHandler, HeadlessAppContext,
    IntoElement, ParentElement, Render, Styled, Window,
};

struct Host {
    field: Entity<TextField>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(gpui_kit::white()).text_color(gpui_kit::black()).text_size(px(15.)).line_height(px(20.)).child(div().w(px(320.)).child(self.field.clone()))
    }
}

struct Rig {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    field: Entity<TextField>,
    events: Rc<RefCell<Vec<TextFieldEvent>>>,
}

fn rig(make: impl FnOnce(TextField) -> TextField + 'static) -> Rig {
    let mut cx = bare();
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let mut field = None;
    let window: AnyWindowHandle = cx
        .open_window(size(px(400.), px(200.)), |_, cx| {
            let f = cx.new(|cx| make(TextField::new(cx)));
            cx.subscribe(&f, move |_, e: &TextFieldEvent, _| seen.borrow_mut().push(*e)).detach();
            field = Some(f.clone());
            cx.new(|_| Host { field: f })
        })
        .expect("window")
        .into();
    let field = field.expect("field");
    let f = field.clone();
    cx.update_window(window, |_, w, cx| TextField::focus(&f, w, cx)).unwrap();
    let mut rig = Rig { cx, window, field, events };
    rig.draw();
    rig
}

impl Rig {
    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx.update_window(self.window, |_, w, _| w.refresh()).unwrap();
        self.cx.capture_screenshot(self.window).expect("frame");
    }

    fn keys(&mut self, keys: &str) -> &mut Self {
        self.cx.update_window(self.window, |_, w, cx| execute(&DriveCommand::Keys(keys.into()), w, cx)).unwrap();
        self.draw();
        self
    }

    fn type_text(&mut self, text: &str) -> &mut Self {
        self.cx.update_window(self.window, |_, w, cx| execute(&DriveCommand::Type(text.into()), w, cx)).unwrap();
        self.draw();
        self
    }

    fn text(&mut self) -> String {
        self.cx.update(|cx| self.field.read(cx).text().to_string())
    }

    fn selection(&mut self) -> std::ops::Range<usize> {
        self.cx.update(|cx| self.field.read(cx).selection())
    }

    fn set(&mut self, text: &str) {
        let f = self.field.clone();
        self.cx.update(|cx| f.update(cx, |f, cx| f.set_text(text, cx)));
        self.draw();
    }
}

#[test]
fn arrows_and_home_end_move_the_caret_and_typing_lands_mid_string() {
    let mut r = rig(|f| f);
    r.type_text("hello world");
    r.keys("left left left left left").type_text("big ");
    assert_eq!(r.text(), "hello big world");
    r.keys("home").type_text(">");
    r.keys("end").type_text("<");
    assert_eq!(r.text(), ">hello big world<");
    r.keys("ctrl-left ctrl-left").type_text("_");
    assert_eq!(r.text(), ">hello big _world<", "a word step skips the < run, then the word");
}

#[test]
fn shift_arrows_select_and_typing_replaces_the_selection() {
    let mut r = rig(|f| f);
    r.type_text("one two");
    r.keys("shift-left shift-left shift-left");
    assert_eq!(r.selection(), 4..7);
    r.type_text("2");
    assert_eq!(r.text(), "one 2");
    r.keys("ctrl-a").type_text("x");
    assert_eq!(r.text(), "x", "Mod+A selects everything");
}

#[test]
fn word_delete_removes_the_word_before_the_caret() {
    let mut r = rig(|f| f);
    r.type_text("see the cat");
    r.keys("ctrl-backspace");
    assert_eq!(r.text(), "see the ");
    r.keys("ctrl-backspace");
    assert_eq!(r.text(), "see ");
    r.keys("home ctrl-delete");
    assert_eq!(r.text(), " ");
}

#[test]
fn copy_cut_and_paste_go_through_the_clipboard() {
    let mut r = rig(|f| f);
    r.type_text("alpha beta");
    r.keys("shift-ctrl-left ctrl-x");
    assert_eq!(r.text(), "alpha ");
    r.keys("home ctrl-v");
    assert_eq!(r.text(), "betaalpha ");
    r.cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("line one\nline two".into())));
    r.keys("end ctrl-v");
    assert_eq!(r.text(), "betaalpha line oneline two", "one line drops newlines like an <input>");
}

#[test]
fn the_cap_holds_for_typing_and_paste() {
    let mut r = rig(|f| f.max_len(5));
    r.type_text("abcdefg");
    assert_eq!(r.text(), "abcde");
    r.cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("zzz".into())));
    r.keys("home shift-right ctrl-v");
    assert_eq!(r.text(), "zbcde", "pasting over one character has room for one");
}

#[test]
fn ime_marked_text_is_replaced_then_committed() {
    let mut r = rig(|f| f);
    r.type_text("A");
    let f = r.field.clone();
    r.cx
        .update_window(r.window, |_, w, cx| {
            f.update(cx, |f, cx| {
                f.replace_and_mark_text_in_range(None, "k", None, w, cx);
                f.replace_and_mark_text_in_range(None, "か", Some(1..1), w, cx);
                assert_eq!(f.marked_text_range(w, cx), Some(1..2), "UTF-16 range of the composition");
                f.replace_text_in_range(None, "漢", w, cx);
                assert_eq!(f.marked_text_range(w, cx), None);
            })
        })
        .unwrap();
    r.draw();
    r.type_text("B");
    assert_eq!(r.text(), "A漢B");
}

#[test]
fn a_masked_field_keeps_its_text_out_of_the_clipboard() {
    let mut r = rig(|f| f.masked());
    r.type_text("sk-secret");
    r.cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("before".into())));
    r.keys("ctrl-a ctrl-c");
    assert_eq!(r.cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text())), Some("before".into()));
    r.keys("ctrl-x");
    assert_eq!(r.text(), "sk-secret", "cut is refused too");
    r.keys("end backspace");
    assert_eq!(r.text(), "sk-secre");
}

#[test]
fn enter_submits_one_line_and_breaks_lines_in_a_textarea() {
    let mut r = rig(|f| f);
    r.type_text("go").keys("enter shift-enter");
    assert_eq!(
        r.events.borrow().iter().filter(|e| matches!(e, TextFieldEvent::Submit { .. })).copied().collect::<Vec<_>>(),
        vec![TextFieldEvent::Submit { shift: false }, TextFieldEvent::Submit { shift: true }]
    );
    assert_eq!(r.text(), "go");

    let mut m = rig(|f| f.multi_line(EnterKey::SubmitShiftNewline));
    m.type_text("a").keys("shift-enter").type_text("b").keys("enter");
    assert_eq!(m.text(), "a\nb");
    assert!(m.events.borrow().contains(&TextFieldEvent::Submit { shift: false }));

    let mut t = rig(|f| f.multi_line(EnterKey::Newline));
    t.type_text("a").keys("enter").type_text("b").keys("up").type_text("^");
    assert_eq!(t.text(), "a^\nb", "Up moves to the row above at the same x");
}

#[test]
fn typing_sends_changed_but_set_text_does_not() {
    let mut r = rig(|f| f);
    r.set("seed");
    assert!(r.events.borrow().iter().all(|e| *e != TextFieldEvent::Changed));
    r.type_text("!");
    assert!(r.events.borrow().contains(&TextFieldEvent::Changed));
}

mod surfaces {
    use std::time::Duration;

    use duragon_app::state::{CustomizePage, Layer, Modal, Models};
    use duragon_app::ui::text_field::TextField;
    use duragon_app::verify::harness::{launch, Fixture, Harness};
    use duragon_app::views::customize::fields::{FieldId, KeyTarget};
    use duragon_app::views::customize::providers::{JobKind, OpenJobPicker};
    use serde_json::json;

    fn note(title: &str, text: &str) -> (String, serde_json::Value) {
        let doc = json!({
            "type": "doc",
            "content": [
                { "type": "title", "content": [{ "type": "text", "text": title }] },
                { "type": "paragraph", "content": [{ "type": "text", "text": text }] }
            ]
        });
        (title.to_string(), doc)
    }

    fn app() -> Harness {
        let mut h = launch(Fixture { notes: vec![note("Moss", "Mosses keep water. A word here.")], replace_default_note: true, ..Fixture::default() });
        h.cx.update_window(h.window, |_, w, _| w.activate_window()).expect("activate");
        h.settle();
        h.draw();
        h
    }

    fn open_customize(h: &mut Harness, page: CustomizePage) {
        h.cx.update_window(h.window, |_, window, cx| {
            Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Customize(page)), window, cx));
        })
        .expect("open");
        h.settle();
        h.draw();
    }

    fn close_customize(h: &mut Harness) {
        h.cx.update_window(h.window, |_, window, cx| {
            Models::cloned(cx).layers.update(cx, |l, cx| l.close(|l| matches!(l, Layer::Modal(Modal::Customize(_))), window, cx));
        })
        .expect("close");
        h.settle();
        h.draw();
    }

    #[test]
    fn the_palette_takes_typing_in_the_middle_of_its_query() {
        let mut h = app();
        let ws = h.workspace.clone().expect("workspace");
        h.keys("ctrl-k");
        h.draw();
        h.type_text("Gries").keys("left left left left").type_text("roce");
        h.draw();
        assert_eq!(h.cx.update(|cx| ws.read(cx).palette.read(cx).query(cx).to_string()), "Groceries");
    }

    #[test]
    fn the_find_bar_takes_typing_in_the_middle_of_its_query() {
        let mut h = app();
        let ws = h.workspace.clone().expect("workspace");
        h.keys("ctrl-f");
        h.draw();
        h.keys("ctrl-a backspace").type_text("wrd").keys("left left").type_text("o");
        assert_eq!(h.cx.update(|cx| ws.read(cx).find_bar.read(cx).query(cx).to_string()), "word");
    }

    #[test]
    fn the_chat_composer_takes_typing_in_the_middle_and_sends_on_enter() {
        let mut h = app();
        let ws = h.workspace.clone().expect("workspace");
        h.keys("ctrl-j");
        h.draw();
        h.type_text("helo").keys("left").type_text("l");
        assert_eq!(h.cx.update(|cx| ws.read(cx).chat.read(cx).draft(cx)), "hello");
        h.keys("shift-enter");
        assert_eq!(h.cx.update(|cx| ws.read(cx).chat.read(cx).draft(cx)), "", "Shift+Enter sends too: the field is one line");
    }

    #[test]
    fn the_chat_summary_saves_after_a_pause_and_on_blur() {
        let mut h = app();
        let ws = h.workspace.clone().expect("workspace");
        let id = h.snapshot().notes[0].id.clone();
        assert!(h.db().edit_chat_summary(&id, "", "We talked about moss.").unwrap());
        h.cx.update(|cx| Models::cloned(cx).session.update(cx, |s, cx| s.new_note("Other".into(), cx)));
        h.cx.allow_parking();
        h.settle();
        h.cx.update(|cx| Models::cloned(cx).session.update(cx, |s, cx| s.open_note(id.clone(), cx)));
        h.settle();
        h.keys("ctrl-j");
        let chat = h.cx.update(|cx| ws.read(cx).chat.clone());
        h.cx.update(|cx| chat.update(cx, |c, cx| c.set_summary_open(true, cx)));
        h.draw();
        let field = h.cx.update(|cx| chat.read(cx).summary_field());
        assert_eq!(h.cx.update(|cx| field.read(cx).text().to_string()), "We talked about moss.");

        h.cx.update_window(h.window, |_, w, cx| TextField::focus(&field, w, cx)).unwrap();
        h.draw();
        h.keys("ctrl-end").type_text(" Lichens too.");
        h.advance(Duration::from_millis(350));
        assert_eq!(h.db().get_chat_summary(&id).unwrap().text, "We talked about moss. Lichens too.", "saved 300ms after typing");

        h.type_text(" Ferns.");
        let composer = h.cx.update(|cx| chat.read(cx).focus_handle());
        h.cx.update_window(h.window, |_, w, cx| w.focus(&composer, cx)).unwrap();
        h.draw();
        h.settle();
        assert_eq!(h.db().get_chat_summary(&id).unwrap().text, "We talked about moss. Lichens too. Ferns.", "saved on blur");
    }

    #[test]
    fn closing_customize_stores_edits_and_forgets_typed_keys() {
        let mut h = app();
        let ws = h.workspace.clone().expect("workspace");
        open_customize(&mut h, CustomizePage::Providers);
        let customize = h.cx.update(|cx| ws.read(cx).customize.clone());
        let key = FieldId::Key(KeyTarget::Provider("openai".into()));
        h.cx.update_window(h.window, |_, window, cx| {
            customize.update(cx, |c, cx| {
                c.providers_ui.pinned_providers.insert("openai".into());
                c.providers_ui.expanded_providers.insert("openai".into());
                c.focus_field(key.clone(), window, cx);
            })
        })
        .unwrap();
        h.draw();
        h.type_text("sk-half-typed");
        assert_eq!(h.cx.update(|cx| customize.read(cx).field_text(&key, cx)).as_deref(), Some("sk-half-typed"));
        close_customize(&mut h);
        assert_eq!(h.cx.update(|cx| customize.read(cx).field_text(&key, cx)), None, "the typed key is gone once closed");
        open_customize(&mut h, CustomizePage::Providers);
        assert_eq!(h.cx.update(|cx| customize.read(cx).field_text(&key, cx)).as_deref(), Some(""), "reopened empty");
    }

    #[test]
    fn the_model_picker_takes_arrows_and_enter_from_its_filter() {
        let mut h = app();
        let ws = h.workspace.clone().expect("workspace");
        open_customize(&mut h, CustomizePage::Providers);
        let customize = h.cx.update(|cx| ws.read(cx).customize.clone());
        h.cx.update_window(h.window, |_, window, cx| customize.update(cx, |c, cx| c.open_model_picker(JobKind::Chat, window, cx)))
            .unwrap();
        h.draw();
        assert_eq!(h.cx.update(|cx| customize.read(cx).providers_ui.picker_index), None, "starts on the model in use");
        h.type_text("zz-model");
        h.draw();
        h.keys("down");
        h.draw();
        let moved = h.cx.update(|cx| customize.read(cx).providers_ui.picker_index);
        assert!(moved.is_some(), "Down moves the highlight instead of the caret");
        h.keys("home");
        h.draw();
        assert_eq!(h.cx.update(|cx| customize.read(cx).providers_ui.picker_index), Some(0), "Home goes to the first option");
        assert_eq!(h.cx.update(|cx| customize.read(cx).picker_query(cx).to_string()), "zz-model", "the filter kept its text");
        h.keys("enter");
        h.settle();
        let (open, model) = h.cx.update(|cx| {
            (customize.read(cx).providers_ui.open_picker, Models::get(cx).settings.read(cx).value().chat_model.clone())
        });
        assert_eq!(open, None::<OpenJobPicker>, "Enter picks and closes");
        assert_eq!(model, "zz-model", "the typed model is used with the first ready provider");
    }

    #[test]
    fn the_mind_dialog_fields_take_typing_mid_string_and_tab_between_them() {
        use duragon_app::state::MindTarget;
        let mut h = app();
        h.cx.update_window(h.window, |_, window, cx| {
            Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Mind(MindTarget::New { assign: false })), window, cx));
        })
        .unwrap();
        h.settle();
        h.draw();
        h.type_text("Cric").keys("left").type_text("ti");
        h.keys("tab tab");
        h.draw();
        h.type_text("Be blunt.");
        h.keys("ctrl-enter");
        h.settle();
        let names: Vec<String> = h.cx.update(|cx| Models::get(cx).library.read(cx).minds.iter().map(|m| m.name.clone()).collect());
        assert!(names.iter().any(|n| n == "Critic"), "saved with the mid-string edit: {names:?}");
    }

    #[test]
    fn the_tell_card_takes_typing_mid_string_and_saves_on_mod_enter() {
        let mut h = app();
        h.cx.update_window(h.window, |_, window, cx| {
            Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::TellCard, window, cx));
        })
        .unwrap();
        h.settle();
        h.draw();
        h.type_text("Be tough").keys("home").type_text("Prep. ").keys("ctrl-enter");
        h.settle();
        let brief = h.cx.update(|cx| Models::get(cx).session.read(cx).scope().map(|s| s.note.read(cx).note.brief.clone()));
        assert_eq!(brief.as_deref(), Some("Prep. Be tough"));
    }
}

#[test]
fn row_ends_of_a_wrapped_cjk_line_stay_on_character_boundaries() {
    let line = "漢字".repeat(40);
    let mut r = rig(|f| f.multi_line(EnterKey::Newline));
    r.set(&line);
    r.keys("ctrl-home end").type_text("x");
    assert_eq!(r.text().chars().filter(|c| *c == 'x').count(), 1, "End on a wrapped row lands between characters");
    r.set(&line);
    r.keys("ctrl-home cmd-delete");
    assert!(r.text().len() < line.len(), "deleting to the row end removes whole characters");
}

impl Rig {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn mouse(&mut self, button: gpui_kit::MouseButton, at: gpui_kit::Point<gpui_kit::Pixels>) {
        use gpui_kit::{Modifiers, MouseDownEvent, PlatformInput};
        self.cx
            .update_window(self.window, |_, w, cx| {
                w.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent { button, position: at, modifiers: Modifiers::default(), click_count: 1, first_mouse: false }),
                    cx,
                );
            })
            .unwrap();
        self.draw();
    }
}

#[test]
fn undo_steps_back_by_words_and_redo_returns() {
    let mut r = rig(|f| f);
    r.type_text("hello big world");
    r.keys("ctrl-z");
    assert_eq!(r.text(), "hello big ", "the last word goes first");
    r.keys("ctrl-z");
    assert_eq!(r.text(), "hello ");
    r.keys("ctrl-shift-z");
    assert_eq!(r.text(), "hello big ");
    r.keys("ctrl-y");
    assert_eq!(r.text(), "hello big world");
    r.keys("ctrl-z ctrl-z ctrl-z");
    assert_eq!(r.text(), "");
    r.keys("ctrl-z");
    assert_eq!(r.text(), "", "nothing left to undo");
}

#[test]
fn undo_reverts_a_paste_a_delete_and_a_replaced_selection_each_as_one_step() {
    let mut r = rig(|f| f);
    r.type_text("one two");
    r.keys("ctrl-backspace");
    assert_eq!(r.text(), "one ");
    r.keys("ctrl-z");
    assert_eq!(r.text(), "one two");
    r.keys("ctrl-a").type_text("x");
    assert_eq!(r.text(), "x");
    r.keys("ctrl-z");
    assert_eq!(r.text(), "one two");
    r.keys("end");
    r.cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("pasted".into())));
    r.keys("ctrl-v");
    assert_eq!(r.text(), "one twopasted");
    r.keys("ctrl-z");
    assert_eq!(r.text(), "one two");
}

#[test]
fn programmatic_text_starts_a_fresh_history() {
    let mut r = rig(|f| f);
    r.type_text("typed");
    r.set("loaded");
    r.keys("ctrl-z");
    assert_eq!(r.text(), "loaded");
}

#[test]
fn ctrl_shift_v_pastes_the_clipboard_as_text() {
    let mut r = rig(|f| f);
    r.cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("plain".into())));
    r.keys("ctrl-shift-v");
    assert_eq!(r.text(), "plain");
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[test]
fn a_selection_becomes_the_primary_selection_and_a_middle_click_pastes_it() {
    let mut r = rig(|f| f);
    r.type_text("alpha beta");
    r.keys("shift-ctrl-left");
    let primary = r.cx.update(|cx| cx.read_from_primary().and_then(|c| c.text()));
    assert_eq!(primary.as_deref(), Some("beta"));
    r.keys("home");
    r.mouse(gpui_kit::MouseButton::Middle, gpui_kit::point(gpui_kit::px(1.), gpui_kit::px(5.)));
    assert_eq!(r.text(), "betaalpha beta", "pasted where the middle click landed");
}

#[test]
fn a_fixed_rows_field_scrolls_inside_instead_of_growing() {
    let mut r = rig(|f| f.multi_line(EnterKey::Newline).rows(2));
    r.set("1\n2\n3\n4\n5");
    let (scrolled, shown) = r.cx.update(|cx| r.field.read(cx).scrolled());
    assert_eq!(shown, Some(gpui_kit::px(40.)), "two 20px rows, however long the text");
    assert_eq!(scrolled, gpui_kit::px(60.), "the caret on the last line is in view");
    r.keys("ctrl-home");
    let (scrolled, _) = r.cx.update(|cx| r.field.read(cx).scrolled());
    assert_eq!(scrolled, gpui_kit::px(0.));
}
