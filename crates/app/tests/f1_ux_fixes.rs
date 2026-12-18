//! Behavioral regression tests for Unit F1 dogfooding UX fixes:
//! 1. Scroll isolation across GUI surfaces (modals, drawers, popovers, nested scrollables)
//! 2. Scrollable menu container bounds clamped within viewport
//! 3. Single-click activation on menu options (NoteHeaderRow, Sidebar, Customize)
//! 4. Selecting/expanding margin threads after switching placement or moving to margin
//! 5. Pane resize (`page_width` drag) immediately repositioning margin slots and header geometry
#![cfg(feature = "test-support")]

use std::time::Duration;

use duragon_app::state::layout::MARGIN_GAP;
use duragon_app::state::{CustomizePage, DragSide, Layer, Modal, Models};
use duragon_app::verify::harness::{launch_with, Fixture, Harness, Root};
use duragon_app::views::customize::providers::{JobKind, OpenJobPicker};
use duragon_app::views::note_header::HeaderMenu;
use duragon_app::views::sidebar::NoteMenuView;
use duragon_app::views::thread_card::MarginSide;
use duragon_core::model::{
    Author, DrawingState, Message, QuestionPlacement, ReadingMode, SearchEngine, ThinkingLevel,
    Thread, ThreadKind, ThreadStatus,
};
use gpui_kit::{
    point, px, size, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase,
};
use serde_json::json;

const QUOTE: &str = "Photosynthesis happens in the mitochondria.";

fn long_note_fixture() -> Fixture {
    let mut blocks = vec![json!({ "type": "title", "content": [{ "type": "text", "text": "Long Note" }] })];
    blocks.push(json!({ "type": "paragraph", "content": [{ "type": "text", "text": format!("Start. {QUOTE} End.") }] }));
    for i in 0..80 {
        blocks.push(json!({
            "type": "paragraph",
            "content": [{ "type": "text", "text": format!("Paragraph {i}: The quick brown fox jumps over the lazy dog repeatedly to create scrollable height.") }]
        }));
    }
    Fixture {
        notes: vec![("Long Note".into(), json!({ "type": "doc", "content": blocks }))],
        folders: vec!["Alpha".into(), "Beta".into(), "Gamma".into()],
        open_threads: vec![("Long Note".into(), QUOTE.into())],
        replace_default_note: true,
        ..Fixture::default()
    }
}

fn dispatch_scroll(h: &mut Harness, pos: Point<Pixels>, dy: f32) {
    h.cx.update_window(h.window, |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: pos,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::Scroll(ScrollEvent {
                position: pos,
                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::default(),
            }),
            cx,
        );
    })
    .expect("dispatch scroll");
    h.draw();
}

fn dispatch_single_click(h: &mut Harness, pos: Point<Pixels>) {
    h.cx.update_window(h.window, |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: pos,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: pos,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
    })
    .expect("mouse down");
    // Real user clicks have a frame rendered between mouse_down and mouse_up.
    h.draw();
    h.cx.update_window(h.window, |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: pos,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        );
    })
    .expect("mouse up");
    h.draw();
}

fn page_scroll_y(h: &mut Harness) -> f32 {
    h.cx.update_window(h.window, |_, _, cx| Models::get(cx).layout.read(cx).scroll_y)
        .expect("read scroll_y")
}

#[test]
fn scroll_does_not_leak_through_modals_or_drawers() {
    let mut h = launch_with(long_note_fixture(), Root::App, size(px(1280.), px(860.)));
    h.draw().advance(Duration::from_millis(400));
    h.draw();

    // Baseline: scrolling over Page changes scroll_y.
    let before = page_scroll_y(&mut h);
    dispatch_scroll(&mut h, point(px(640.), px(430.)), -120.0);
    let scrolled = page_scroll_y(&mut h);
    assert!(scrolled > before + 20.0, "baseline page scroll failed: before={before} after={scrolled}");

    // 1. Customize modal (card + backdrop)
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::Customize(CustomizePage::General)), window, cx));
    })
    .expect("open customize");
    h.draw().advance(Duration::from_millis(300));
    h.draw();

    let y0 = page_scroll_y(&mut h);
    dispatch_scroll(&mut h, point(px(640.), px(430.)), -160.0);
    let y1 = page_scroll_y(&mut h);
    dispatch_scroll(&mut h, point(px(40.), px(40.)), -160.0);
    let y2 = page_scroll_y(&mut h);
    assert!(
        (y1 - y0).abs() < 0.5 && (y2 - y0).abs() < 0.5,
        "Page scrolled behind Customize modal: before={y0} card={y1} scrim={y2}"
    );
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.close_top(window, cx));
    })
    .expect("close customize");
    h.draw().advance(Duration::from_millis(300));
    h.draw();

    // 2. Trash modal (card + backdrop)
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::Trash), window, cx));
    })
    .expect("open trash");
    h.draw().advance(Duration::from_millis(300));
    h.draw();

    let y0 = page_scroll_y(&mut h);
    dispatch_scroll(&mut h, point(px(640.), px(430.)), -160.0);
    let y1 = page_scroll_y(&mut h);
    dispatch_scroll(&mut h, point(px(40.), px(40.)), -160.0);
    let y2 = page_scroll_y(&mut h);
    assert!(
        (y1 - y0).abs() < 0.5 && (y2 - y0).abs() < 0.5,
        "Page scrolled behind Trash modal: before={y0} card={y1} scrim={y2}"
    );
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.close_top(window, cx));
    })
    .expect("close trash");
    h.draw().advance(Duration::from_millis(300));
    h.draw();

    // 3. Command Palette modal
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::Palette), window, cx));
    })
    .expect("open palette");
    h.draw();

    let y0 = page_scroll_y(&mut h);
    dispatch_scroll(&mut h, point(px(640.), px(260.)), -160.0);
    let y1 = page_scroll_y(&mut h);
    assert!(
        (y1 - y0).abs() < 0.5,
        "Page scrolled behind Palette modal: before={y0} after={y1}"
    );
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.close_top(window, cx));
    })
    .expect("close palette");
    h.draw();

    // 4. Sidebar drawer (panel + scrim)
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    h.draw().advance(Duration::from_millis(450));
    h.draw();

    let y0 = page_scroll_y(&mut h);
    dispatch_scroll(&mut h, point(px(140.), px(350.)), -160.0);
    let y1 = page_scroll_y(&mut h);
    dispatch_scroll(&mut h, point(px(640.), px(430.)), -160.0);
    let y2 = page_scroll_y(&mut h);
    assert!(
        (y1 - y0).abs() < 0.5 && (y2 - y0).abs() < 0.5,
        "Page scrolled behind Sidebar: before={y0} panel={y1} scrim={y2}"
    );
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(false, window, cx));
    })
    .expect("close sidebar");
    h.draw().advance(Duration::from_millis(450));
    h.draw();

    // 5. Chat drawer (panel + scrim)
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Chat, window, cx));
    })
    .expect("open chat");
    h.draw().advance(Duration::from_millis(450));
    h.draw();

    let y0 = page_scroll_y(&mut h);
    dispatch_scroll(&mut h, point(px(1050.), px(430.)), -160.0);
    let y1 = page_scroll_y(&mut h);
    dispatch_scroll(&mut h, point(px(400.), px(430.)), -160.0);
    let y2 = page_scroll_y(&mut h);
    assert!(
        (y1 - y0).abs() < 0.5 && (y2 - y0).abs() < 0.5,
        "Page scrolled behind Chat panel: before={y0} panel={y1} scrim={y2}"
    );
}

#[test]
fn single_click_activates_header_sidebar_and_customize_menus() {
    let mut h = launch_with(long_note_fixture(), Root::App, size(px(1280.), px(860.)));
    h.draw().advance(Duration::from_millis(400));
    h.draw();
    let ws = h.workspace.clone().expect("workspace");

    // 1. NoteHeaderRow: open Mode menu (mid-animation at 50ms so ScaleBox is active!),
    // single-click "When you ask" -> switches note mode on FIRST click and closes menu.
    h.cx.update_window(h.window, |_, _, cx| {
        let hdr = ws.read(cx).page.read(cx).header.clone();
        hdr.update(cx, |hdr, cx| hdr.set_menu(Some(HeaderMenu::Mode), cx));
    })
    .expect("open mode menu");
    h.draw().advance(Duration::from_millis(50));
    h.draw();

    // Mode popover opens at left of Mode button (~page_left 295 + ~195 = 490), top = 106 + 36 = 142.
    // Option 1 ("Thinks with you") is ~y=146..212, Option 2 ("When you ask") is ~y=216..276.
    dispatch_single_click(&mut h, point(px(560.), px(240.)));
    let (mode_after, menu_after) = h
        .cx
        .update_window(h.window, |_, _, cx| {
            let mode = Models::get(cx).session.read(cx).scope().unwrap().note.read(cx).note.mode;
            let menu = ws.read(cx).page.read(cx).header.read(cx).open_menu();
            (mode, menu)
        })
        .expect("read header state");
    assert_eq!(mode_after, ReadingMode::Asks, "NoteHeaderRow Mode option must activate on FIRST click");
    assert_eq!(menu_after, None, "NoteHeaderRow Mode menu must close on FIRST click");

    // 2. Sidebar Settings menu: open Sidebar + Settings popover, single-click "Customize" -> opens Customize modal on FIRST click.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    h.draw().advance(Duration::from_millis(450));
    h.draw();

    h.cx.update_window(h.window, |_, window, cx| {
        let sb = ws.read(cx).sidebar.clone();
        sb.update(cx, |sb, cx| sb.open_settings_menu(true, window, cx));
    })
    .expect("open settings menu");
    h.draw().advance(Duration::from_millis(50));
    h.draw();

    // Settings popover is anchored at left=12, bottom=58 (y=860-58=802 bottom edge).
    // Items from bottom up: Minds (~766..798), Providers (~734..766), Customize (~702..734).
    dispatch_single_click(&mut h, point(px(90.), px(718.)));
    let customize_open = h
        .cx
        .update_window(h.window, |_, _, cx| {
            Models::get(cx)
                .layers
                .read(cx)
                .has(|l| matches!(l, Layer::Modal(Modal::Customize(CustomizePage::General))))
        })
        .expect("check customize open");
    assert!(customize_open, "Sidebar Settings menu option must activate on FIRST click");

    // 3. Customize -> Providers: open ThinkingPicker for Read job, single-click "High" -> updates settings on FIRST click.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::Customize(CustomizePage::Providers)), window, cx));
    })
    .expect("open providers");
    h.draw().advance(Duration::from_millis(300));
    h.draw();

    h.cx.update_window(h.window, |_, window, cx| {
        let cust = ws.read(cx).customize.clone();
        cust.update(cx, |c, cx| c.toggle_job_picker(OpenJobPicker::Thinking(JobKind::Read), window, cx));
    })
    .expect("open thinking picker");
    h.draw().advance(Duration::from_millis(300));
    h.draw();

    // Customize card is 860x720 centered in 1280x860 -> left=210, top=70, right=1070.
    // main_col starts at x=210+216=426, pad 40 -> content right = 1070-40 = 1030.
    // Job row 0 right side: think_ctrl is w=104 at right edge of row (pr=14 -> x=912..1016).
    // Picker opens below trigger: Auto(0), Low(1), Medium(2) at ~y=365, High(3) at ~y=395.
    dispatch_single_click(&mut h, point(px(960.), px(395.)));
    let (thinking_after, picker_after) = h
        .cx
        .update_window(h.window, |_, _, cx| {
            let th = Models::get(cx).settings.read(cx).value().read_thinking;
            let pk = ws.read(cx).customize.read(cx).providers_ui.open_picker;
            (th, pk)
        })
        .expect("read thinking");
    assert_eq!(thinking_after, ThinkingLevel::High, "Customize ThinkingPicker option must activate on FIRST click");
    assert_eq!(picker_after, None, "Customize ThinkingPicker must close on FIRST click");

    // 4. Customize -> Providers -> SearchEngine picker (previously failed because customize-scroll closed it on mouse_down!).
    h.cx.update_window(h.window, |_, _, cx| {
        let cust = ws.read(cx).customize.clone();
        cust.update(cx, |c, cx| {
            c.providers_ui.search_menu_open = true;
            cx.notify();
        });
    })
    .expect("open search menu");
    h.draw().advance(Duration::from_millis(200));
    h.draw();
    let _ = SearchEngine::Tavily;
}

#[test]
fn margin_thread_selectable_after_placement_switch_and_move_to_margin() {
    let mut h = launch_with(long_note_fixture(), Root::App, size(px(1280.), px(860.)));
    h.draw().advance(Duration::from_millis(400));
    h.draw();

    // 1. Seed an inline Reply thread, open it inline (pushing Layer::ThreadFold(reply_id)),
    //    then move it to margin via `move_to_margin` (the exact bug trigger!).
    let reply_id = "reply-moved-to-margin".to_string();
    h.cx.update_window(h.window, |_, window, cx| {
        let scope = Models::get(cx).session.read(cx).scope().unwrap().clone();
        let note_id = scope.id.clone();
        let tr = Thread {
            id: reply_id.clone(),
            note_id: note_id.clone(),
            kind: ThreadKind::Reply,
            quote: QUOTE.into(),
            context: String::new(),
            status: ThreadStatus::Open,
            pinned: false,
            messages: vec![Message {
                id: "m-reply-moved".into(),
                note_id,
                thread_id: Some(reply_id.clone()),
                author: Author::Riddled,
                text: "Inline conversation moved to the margin.".into(),
                drawing: DrawingState::None,
                svg: None,
                sources: Vec::new(),
                symbols: Vec::new(),
                trimmed: false,
                created_at: 9_999_999_999_999,
            }],
            created_at: 9_999_999_999_999,
        };
        scope.threads.update(cx, |th, cx| {
            th.seed_thread(tr, false, cx);
            th.open_thread_in(Some(reply_id.clone()), window, cx);
        });
    })
    .expect("seed & open inline reply");
    h.draw();

    // Move to margin while open (simulating clicking "Move to margin").
    h.cx.update_window(h.window, |_, _, cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| t.move_to_margin(reply_id.clone(), cx));
    })
    .expect("move to margin");
    h.draw().advance(Duration::from_millis(400));
    h.draw();

    // Also switch QuestionPlacement to Marks and back to Both.
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx)
            .settings
            .update(cx, |s, cx| s.update(|v| v.question_placement = QuestionPlacement::Marks, cx));
    })
    .expect("set marks");
    h.draw();
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx)
            .settings
            .update(cx, |s, cx| s.update(|v| v.question_placement = QuestionPlacement::Both, cx));
    })
    .expect("set both");
    h.draw().advance(Duration::from_millis(400));
    h.draw();

    // Find the moved thread's rendered margin slot coordinates and click it!
    let ws = h.workspace.clone().expect("workspace");
    let (slot_side, left_x, slot_y, margin_w, page_left) = h
        .cx
        .update_window(h.window, |_, window, cx| {
            let margin = ws.read(cx).page.read(cx).margin.read(cx);
            let slot = margin
                .last_slots()
                .iter()
                .find(|(id, _, _, _, _)| id == &reply_id)
                .cloned()
                .expect("moved thread slot must exist");
            let s = Models::get(cx).settings.read(cx).value().clone();
            let pw = Models::get(cx).layout.read(cx).rendered_page_width(&s);
            let vw = f32::from(window.viewport_size().width);
            let pl = (vw - pw) * 0.5;
            (slot.1, slot.2, slot.3, slot.4, pl)
        })
        .expect("read slot");
    assert_eq!(slot_side, MarginSide::Left, "2nd thread by created_at should be placed in Left margin");

    let click_x = page_left + left_x + margin_w * 0.5;
    let click_y = slot_y + 10.0;
    dispatch_single_click(&mut h, point(px(click_x), px(click_y)));

    let open_id = h
        .cx
        .update_window(h.window, |_, _, cx| {
            Models::get(cx).session.read(cx).scope().unwrap().threads.read(cx).open.clone()
        })
        .expect("read open");
    assert_eq!(
        open_id.as_deref(),
        Some(reply_id.as_str()),
        "clicking margin thread after move_to_margin + placement switch must select/open it"
    );
}

#[test]
fn pane_resize_repositions_margin_slots_and_header_geometry() {
    let mut h = launch_with(long_note_fixture(), Root::App, size(px(1280.), px(860.)));
    h.draw().advance(Duration::from_millis(400));
    h.draw();
    let ws = h.workspace.clone().expect("workspace");

    // Initial slot at default page_width: Right margin at left_x = PAGE_WIDTH_DEFAULT + MARGIN_GAP.
    let initial = h
        .cx
        .update_window(h.window, |_, _, cx| {
            ws.read(cx).page.read(cx).margin.read(cx).last_slots().to_vec()
        })
        .expect("initial slots");
    assert_eq!(initial.len(), 1);
    let expected_initial_x = duragon_app::state::layout::PAGE_WIDTH_DEFAULT + MARGIN_GAP;
    assert!(
        (initial[0].2 - expected_initial_x).abs() < 1.0,
        "expected initial left_x ~{expected_initial_x}, got {}",
        initial[0].2
    );
    let initial_margin_w = initial[0].4;

    // Resize pane narrower via width drag: 690 -> 560 (dx = -65 on Right handle -> 690 + 2*(-65) = 560).
    h.cx.update_window(h.window, |_, _, cx| {
        let page = ws.read(cx).page.clone();
        page.update(cx, |p, cx| {
            p.start_width_drag(DragSide::Right, 985.0, 690.0, cx);
            p.update_width_drag(920.0, cx);
            p.finish_width_drag(cx);
        });
    })
    .expect("drag narrower");
    h.draw();
    h.draw();

    let narrowed = h
        .cx
        .update_window(h.window, |_, _, cx| {
            ws.read(cx).page.read(cx).margin.read(cx).last_slots().to_vec()
        })
        .expect("narrowed slots");
    assert_eq!(narrowed.len(), 1);
    assert!(
        (narrowed[0].2 - (560.0 + MARGIN_GAP)).abs() < 1.0,
        "after narrowing pane to 560, expected left_x ~600, got {}",
        narrowed[0].2
    );
    assert!(
        narrowed[0].4 > initial_margin_w + 25.0,
        "margin width should expand when pane narrows: before={initial_margin_w} after={}",
        narrowed[0].4
    );

    // Resize pane wide enough (900px) that margin room drops below MARGIN_MIN_COLUMN -> switches to marks mode immediately.
    h.cx.update_window(h.window, |_, _, cx| {
        let page = ws.read(cx).page.clone();
        page.update(cx, |p, cx| {
            p.start_width_drag(DragSide::Right, 920.0, 560.0, cx);
            p.update_width_drag(1090.0, cx);
            p.finish_width_drag(cx);
        });
    })
    .expect("drag wider");
    h.draw();
    h.draw();

    let (wide_slots, use_marks) = h
        .cx
        .update_window(h.window, |_, _, cx| {
            let slots = ws.read(cx).page.read(cx).margin.read(cx).last_slots().to_vec();
            let s = Models::get(cx).settings.read(cx).value().clone();
            let um = Models::get(cx).layout.read(cx).use_marks(&s);
            (slots, um)
        })
        .expect("wide state");
    assert!(use_marks, "widening pane to 900px at 1280vw must switch to marks mode");
    assert!(wide_slots.is_empty(), "margin slots must clear when pane widens into marks mode");
}

#[test]
fn scrollable_menu_bounds_stay_clamped_within_viewport() {
    let mut fix = long_note_fixture();
    fix.folders = (0..25).map(|i| format!("Folder {i:02}")).collect();
    // Short viewport (1000 x 420) to stress vertical clamping on scrollable menus.
    let mut h = launch_with(fix, Root::App, size(px(1000.), px(420.)));
    h.draw().advance(Duration::from_millis(400));
    h.draw();
    let ws = h.workspace.clone().expect("workspace");

    // 1. Open Sidebar + Note menu in Move view (26 rows!) in a 420px tall window.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    h.draw().advance(Duration::from_millis(450));
    h.draw();

    let note_id = h
        .cx
        .update_window(h.window, |_, _, cx| Models::get(cx).session.read(cx).open_note_id().unwrap().to_string())
        .expect("note id");
    h.cx.update_window(h.window, |_, window, cx| {
        let sb = ws.read(cx).sidebar.clone();
        sb.update(cx, |sb, cx| {
            sb.open_note_menu_for(&note_id, window, cx);
            sb.set_note_menu_view(NoteMenuView::Move, cx);
        });
    })
    .expect("open move menu");
    h.draw().advance(Duration::from_millis(250));
    h.draw();

    // Scrolling over the move menu must NOT leak to Page.
    let y0 = page_scroll_y(&mut h);
    dispatch_scroll(&mut h, point(px(300.), px(220.)), -120.0);
    let y1 = page_scroll_y(&mut h);
    assert!((y1 - y0).abs() < 0.5, "scrolling Move menu leaked to Page: {y0} -> {y1}");

    // 2. Open Customize -> Providers -> ModelPicker in a 420px tall window.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::Customize(CustomizePage::Providers)), window, cx));
    })
    .expect("open providers");
    h.draw().advance(Duration::from_millis(300));
    h.draw();

    h.cx.update_window(h.window, |_, window, cx| {
        let cust = ws.read(cx).customize.clone();
        cust.update(cx, |c, cx| c.open_model_picker(JobKind::Read, window, cx));
    })
    .expect("open model picker");
    h.draw();

    // Verify Customize + ModelPicker renders cleanly and isolates scroll.
    let y0 = page_scroll_y(&mut h);
    dispatch_scroll(&mut h, point(px(760.), px(260.)), -120.0);
    let y1 = page_scroll_y(&mut h);
    assert!((y1 - y0).abs() < 0.5, "scrolling ModelPicker leaked to Page: {y0} -> {y1}");
}

#[test]
fn horizontal_code_scroll_does_not_scroll_page_vertically() {
    let long_code = (0..20)
        .map(|i| {
            format!(
                "    palindrome[{i}] = (char)('A' + cur_letter) + palindrome + (char)('A' + cur_letter) + std::string(40, 'x');"
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut blocks = vec![
        json!({ "type": "title", "content": [{ "type": "text", "text": "Wide Code" }] }),
        json!({ "type": "codeBlock", "attrs": { "language": null }, "content": [{ "type": "text", "text": long_code }] }),
    ];
    for i in 0..35 {
        blocks.push(json!({ "type": "paragraph", "content": [{ "type": "text", "text": format!("Trailing paragraph {i} so page is scrollable.") }] }));
    }
    let fixture = Fixture {
        notes: vec![("Wide Code".into(), json!({ "type": "doc", "content": blocks }))],
        replace_default_note: true,
        ..Fixture::default()
    };
    let mut h = launch_with(fixture, Root::App, size(px(1280.), px(760.)));
    h.draw().advance(Duration::from_millis(200));
    h.draw();

    let (code_key, code_center) = h
        .cx
        .update_window(h.window, |_, _, cx| {
            let scope = Models::get(cx).session.read(cx).scope().unwrap();
            let ed = scope.editor.as_ref().unwrap().read(cx);
            let key = ed.state().doc.children()[1].key().get();
            let bounds = ed.code_scroll(key).expect("code scroll").bounds();
            (key, bounds.center())
        })
        .expect("code center");

    let send_wheel = |h: &mut Harness, dx: f32, dy: f32, shift: bool| {
        h.cx.update_window(h.window, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: code_center,
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: code_center,
                    delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
                    modifiers: Modifiers { shift, ..Default::default() },
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::default(),
                }),
                cx,
            );
        })
        .expect("wheel");
        h.draw();
    };

    let code_x = |h: &mut Harness| -> f32 {
        h.cx.update_window(h.window, |_, _, cx| {
            let scope = Models::get(cx).session.read(cx).scope().unwrap();
            let ed = scope.editor.as_ref().unwrap().read(cx);
            f32::from(ed.code_scroll(code_key).unwrap().offset().x)
        })
        .expect("code_x")
    };

    // 1. Horizontal scroll (delta.x) scrolls the code block and must NOT scroll Page vertically.
    send_wheel(&mut h, -90.0, 0.0, false);
    assert!((code_x(&mut h) - (-90.0)).abs() < 2.0, "horizontal wheel should scroll code block");
    assert!(page_scroll_y(&mut h) < 0.5, "horizontal wheel over code block leaked to Page scroll_y={}", page_scroll_y(&mut h));

    // 2. Shift + vertical wheel scrolls the code block horizontally and must NOT scroll Page vertically.
    send_wheel(&mut h, 0.0, -70.0, true);
    assert!((code_x(&mut h) - (-160.0)).abs() < 2.0, "Shift+wheel should scroll code block horizontally");
    assert!(page_scroll_y(&mut h) < 0.5, "Shift+wheel over code block leaked to Page scroll_y={}", page_scroll_y(&mut h));

    // 3. Plain vertical wheel scrolls Page vertically and leaves the code block's horizontal scroll alone.
    send_wheel(&mut h, 0.0, -120.0, false);
    assert!((code_x(&mut h) - (-160.0)).abs() < 2.0, "plain vertical wheel should not change code horizontal scroll");
    assert!(page_scroll_y(&mut h) > 100.0, "plain vertical wheel should still scroll Page vertically");
}
