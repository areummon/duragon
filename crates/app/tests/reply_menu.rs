//! The "..." menu on an inline AI reply is a solid panel and closes on any outside click.
#![cfg(feature = "test-support")]

use std::path::PathBuf;
use std::time::Duration;

use duragon_app::state::Models;
use duragon_app::verify::bounds;
use duragon_app::verify::harness::{launch_with, Fixture, Harness, Root};
use duragon_core::events::CoreEvent;
use duragon_core::model::{Author, DrawingState, Message, Thread, ThreadKind, ThreadStatus};
use gpui_kit::{point, px, size, Bounds, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point};
use serde_json::json;

const INLINE: &str = "inline-thread";
const MARGIN: &str = "margin-thread";
const ASK: &str = "Hey Duragon, explain circles.";
const PLAIN: &str = "A plain line of note text to click on.";
const SIDE: &str = "A line the margin thread hangs from.";
const ANSWER: &str = "A circle's area is pi r squared, so doubling the radius quadruples the area. Some texts drop the factor and \
use half instead so the derivative is cleaner. Why do you think the errors are squared rather than just summed?";

fn message(note_id: &str, thread: &str, id: &str, text: &str) -> Message {
    Message {
        id: id.into(),
        note_id: note_id.into(),
        thread_id: Some(thread.into()),
        author: Author::Riddled,
        text: text.into(),
        created_at: 1001,
        drawing: DrawingState::None,
        svg: None,
        sources: Vec::new(),
        trimmed: false,
        symbols: Vec::new(),
    }
}

fn launch() -> Harness {
    launch_answered(ANSWER)
}

fn launch_answered(answer: &str) -> Harness {
    let doc = json!({ "type": "doc", "content": [
        { "type": "title", "content": [{ "type": "text", "text": "Menu" }] },
        { "type": "paragraph", "content": [{ "type": "text", "text": ASK }] },
        { "type": "paragraph", "content": [{ "type": "text", "text": PLAIN }] },
        { "type": "paragraph", "content": [{ "type": "text", "text": SIDE }] },
    ]});
    let mut h = launch_with(
        Fixture { notes: vec![("Menu".into(), doc)], replace_default_note: true, ..Fixture::default() },
        Root::App,
        size(px(1280.), px(860.)),
    );
    h.cx.update_window(h.window, |_, w, _| w.activate_window()).expect("activate");
    h.draw();
    let note_id = h.snapshot().open_note_id.expect("open note");
    for (id, quote, kind) in [(INLINE, ASK, ThreadKind::Reply), (MARGIN, SIDE, ThreadKind::Question)] {
        let thread = Thread {
            id: id.into(),
            note_id: note_id.clone(),
            quote: quote.into(),
            context: String::new(),
            status: ThreadStatus::Open,
            kind,
            created_at: 1000,
            pinned: false,
            messages: vec![message(&note_id, id, &format!("{id}-m1"), answer)],
        };
        h.cx.update(|cx| duragon_app::events::route(CoreEvent::Thread(thread), cx));
    }
    h.settle();
    h.advance(Duration::from_millis(1600));
    h.draw();
    h
}

fn repaint(h: &mut Harness) {
    bounds::forget();
    h.draw();
}

fn painted_one(prefix: &str) -> Bounds<Pixels> {
    let found = bounds::matching(prefix);
    assert_eq!(found.len(), 1, "exactly one painted {prefix}: {found:?}");
    found[0].1
}

fn dispatch(h: &mut Harness, events: Vec<PlatformInput>) {
    h.cx.update_window(h.window, |_, window, cx| {
        for e in events {
            window.dispatch_event(e, cx);
        }
    })
    .expect("dispatch");
}

fn hover(h: &mut Harness, at: Point<Pixels>) {
    let e = MouseMoveEvent { position: at, pressed_button: None, modifiers: Modifiers::default() };
    dispatch(h, vec![PlatformInput::MouseMove(e)]);
    h.advance(Duration::from_millis(300));
    h.draw();
}

fn click(h: &mut Harness, at: Point<Pixels>) {
    let modifiers = Modifiers::default();
    let down = MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1, first_mouse: false };
    let up = MouseUpEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1 };
    dispatch(h, vec![PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers }), PlatformInput::MouseDown(down), PlatformInput::MouseUp(up)]);
    h.advance(Duration::from_millis(400));
    h.draw();
}

fn open_menu(h: &mut Harness, thread: &str) -> Bounds<Pixels> {
    repaint(h);
    let ink = painted_one(&format!("ink:inline-answer-ink-{thread}-m1"));
    hover(h, ink.center());
    repaint(h);
    let button = painted_one(&format!("reply-menu-button:{thread}"));
    click(h, button.center());
    repaint(h);
    painted_one(&format!("reply-menu-panel:inline-answer-menu-{thread}"))
}

fn menu_is_open(h: &mut Harness, thread: &str) -> bool {
    repaint(h);
    !bounds::matching(&format!("reply-menu-panel:inline-answer-menu-{thread}")).is_empty()
}

fn editor_text_point(h: &mut Harness) -> Point<Pixels> {
    repaint(h);
    let ws = h.workspace.clone().expect("workspace");
    let page = h.cx.update(|cx| ws.read(cx).page.read(cx).editor_bounds()).expect("editor bounds");
    point(page.origin.x + px(60.), page.origin.y + px(56.))
}

fn shot(h: &mut Harness, name: &str) {
    let dir = PathBuf::from(std::env::var("REPLY_MENU_OUT").unwrap_or_else(|_| std::env::temp_dir().join("duragon-reply-menu").to_string_lossy().into_owned()));
    std::fs::create_dir_all(&dir).ok();
    h.screenshot(&dir.join(format!("{name}.png"))).expect("screenshot");
}

#[test]
fn the_menu_opens_and_a_second_click_on_its_button_closes_it() {
    let mut h = launch();
    open_menu(&mut h, INLINE);
    assert!(menu_is_open(&mut h, INLINE), "the button opened the menu");
    shot(&mut h, "open");
    let button = painted_one(&format!("reply-menu-button:{INLINE}"));
    click(&mut h, button.center());
    h.advance(Duration::from_millis(400));
    assert!(!menu_is_open(&mut h, INLINE), "the button closes it again");
}

#[test]
fn a_click_on_plain_note_text_closes_the_menu() {
    let mut h = launch();
    open_menu(&mut h, INLINE);
    let at = editor_text_point(&mut h);
    click(&mut h, at);
    h.advance(Duration::from_millis(400));
    assert!(!menu_is_open(&mut h, INLINE), "a click in the note closed the menu");
}

#[test]
fn a_click_on_a_margin_thread_closes_the_menu_and_still_opens_the_thread() {
    let mut h = launch();
    open_menu(&mut h, INLINE);
    repaint(&mut h);
    let card = painted_one(&format!("ink:thread-collapsed-ink-{MARGIN}-m1"));
    click(&mut h, card.center());
    h.advance(Duration::from_millis(400));
    assert!(!menu_is_open(&mut h, INLINE), "a click on a margin thread closed the menu");
    assert_eq!(h.snapshot().threads.open_id.as_deref(), Some(MARGIN), "and the click still opened that thread");
}


fn panel_pixels(answer: &str, name: &str) -> image::RgbaImage {
    let mut h = launch_answered(answer);
    let panel = open_menu(&mut h, INLINE);
    h.advance(Duration::from_millis(600));
    shot(&mut h, name);
    let dir = PathBuf::from(std::env::var("REPLY_MENU_OUT").unwrap_or_else(|_| std::env::temp_dir().join("duragon-reply-menu").to_string_lossy().into_owned()));
    let img = image::open(dir.join(format!("{name}.png"))).expect("shot").to_rgba8();
    let (x, y) = (f32::from(panel.origin.x) as u32 + 6, f32::from(panel.origin.y) as u32 + 6);
    let (w, hh) = (f32::from(panel.size.width) as u32 - 12, f32::from(panel.size.height) as u32 - 12);
    image::imageops::crop_imm(&img, x, y, w, hh).to_image()
}

#[test]
fn the_menu_panel_hides_the_reply_text_behind_it() {
    let over_text = panel_pixels(ANSWER, "panel-over-text");
    let over_nothing = panel_pixels("Ok.", "panel-over-nothing");
    assert_eq!(over_text.dimensions(), over_nothing.dimensions(), "the panel is the same size");
    let showing = over_text.pixels().zip(over_nothing.pixels()).filter(|(a, b)| (0..3).any(|i| (a[i] as i16 - b[i] as i16).abs() > 24)).count();
    assert_eq!(showing, 0, "{showing} panel pixels differ with the reply text behind the panel");
}

#[test]
fn a_click_outside_closes_the_menu_of_an_open_reply_with_focus_in_it() {
    let mut h = launch();
    h.cx.update_window(h.window, |_, window, cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| t.open_thread_in(Some(INLINE.into()), window, cx));
    })
    .expect("open");
    h.advance(Duration::from_millis(1600));
    repaint(&mut h);
    let button = painted_one(&format!("reply-menu-button:{INLINE}"));
    click(&mut h, button.center());
    repaint(&mut h);
    let panel = format!("reply-menu-panel:thread-menu-{INLINE}");
    assert_eq!(bounds::matching(&panel).len(), 1, "the open reply's menu is open");
    let at = editor_text_point(&mut h);
    click(&mut h, at);
    repaint(&mut h);
    assert!(bounds::matching(&panel).is_empty(), "a click in the note closed it");
}
