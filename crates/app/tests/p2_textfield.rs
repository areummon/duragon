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
