//! Motion parity with master, sampled over simulated time through the harness's frame delivery.
use std::time::Duration;

use duragon_app::motion::{Ease, Visual};
use duragon_app::views::note_header::HeaderMenu;
use duragon_core::model::{Appearance, InkColour};
use duragon_app::state::Models;
use duragon_app::verify::harness::{launch, Fixture, Harness};

fn close(got: f32, want: f32, label: &str) {
    assert!((got - want).abs() < 2e-3, "{label}: got {got}, want {want}");
}

fn drawer(h: &mut Harness) -> Visual {
    h.motion::<Visual>("sidebar-drawer").expect("the sidebar drew its drawer")
}

/// Master `.sidebar { transition: opacity 380ms ease-drawer, transform 380ms ease-drawer }` from translateX(-24px).
#[test]
fn advancing_the_clock_delivers_frames_so_a_drawer_keeps_moving() {
    let mut h = launch(Fixture::default());
    h.draw();
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    let times = [0, 96, 192, 288, 384];
    let seen = h.sample(&times, drawer);
    for (ms, v) in times.iter().zip(seen) {
        let e = Ease::Drawer.sample((*ms as f32 / 380.0).min(1.0));
        close(v.opacity, e, &format!("opacity at {ms}ms"));
        close(f32::from(v.offset.x), -24.0 * (1.0 - e), &format!("x at {ms}ms"));
    }
}

fn set_appearance(h: &mut Harness, appearance: Appearance) {
    h.cx.update(|cx| Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.appearance = appearance, cx)));
    h.settle();
}

fn cross_fade(h: &mut Harness, generation: u64) -> Option<f32> {
    h.motion::<f32>(&format!("theme-cross-fade-{generation}"))
}

/// Master `::view-transition-new(root) { animation: ui-fade 250ms ease-theme }` over the old picture: the old frame's
/// weight is `1 - ease-theme(t / 250)`. Not in master's reduced-motion rules, so it plays there too.
fn assert_cross_fade_curve(h: &mut Harness) {
    let times = [0, 64, 128, 192, 240];
    let seen = h.sample(&times, |h| cross_fade(h, 1));
    for (ms, v) in times.iter().zip(seen) {
        let want = 1.0 - Ease::Theme.sample(*ms as f32 / 250.0);
        close(v.expect("the old frame is drawn"), want, &format!("old frame at {ms}ms"));
    }
}

#[test]
fn a_light_dark_switch_cross_fades_the_old_frame_with_ease_theme() {
    let mut h = launch(Fixture::default());
    set_appearance(&mut h, Appearance::Dark);
    assert_cross_fade_curve(&mut h);
}

#[test]
fn the_cross_fade_plays_under_reduced_motion() {
    let mut h = launch(Fixture::default());
    h.cx.update(|cx| cx.set_reduce_motion(true));
    set_appearance(&mut h, Appearance::Dark);
    assert_cross_fade_curve(&mut h);
}

#[test]
fn the_system_turning_dark_cross_fades_in_system_mode() {
    let mut h = launch(Fixture::default());
    h.cx.update_window(h.window, |_, _, cx| duragon_app::theme::update_inputs(cx, |i| i.system_dark = true)).expect("window");
    h.settle();
    assert_cross_fade_curve(&mut h);
}

#[test]
fn no_cross_fade_when_the_shown_theme_stays_the_same() {
    let mut h = launch(Fixture::default());
    set_appearance(&mut h, Appearance::Light);
    h.cx.update(|cx| Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.ink_colour = InkColour::Blue, cx)));
    h.settle();
    h.advance(Duration::from_millis(32));
    assert_eq!(cross_fade(&mut h, 1), None, "neither System to Light nor an ink change fades the window");
    assert!(!h.snapshot().theme.switching);
}

/// Master's `data-switching` lasts one style recalc: a transition started after the switch frame runs in full.
#[test]
fn transitions_run_again_on_the_frame_after_a_switch() {
    let mut h = launch(Fixture::default());
    set_appearance(&mut h, Appearance::Dark);
    assert!(h.snapshot().theme.switching, "the switch frame has transitions off");
    h.frame();
    assert!(!h.snapshot().theme.switching);
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    let v = h.sample(&[96], drawer)[0];
    close(v.opacity, Ease::Drawer.sample(96.0 / 380.0), "drawer opacity 96ms after a switch");
}

/// The old picture covers popovers painted in the deferred pass too, so the first frame of a switch looks exactly like
/// the frame before it.
#[test]
fn the_switch_frame_shows_the_old_picture_over_open_popovers() {
    let mut h = launch(Fixture::default());
    let header = h.cx.update(|cx| h.workspace.clone().expect("workspace").read(cx).page.read(cx).header.clone());
    h.cx.update(|cx| header.update(cx, |hd, cx| hd.toggle_menu(HeaderMenu::Export, cx)));
    h.advance(Duration::from_millis(400));
    let before = h.cx.capture_screenshot(h.window).expect("frame");
    set_appearance(&mut h, Appearance::Dark);
    let during = h.cx.capture_screenshot(h.window).expect("frame");
    let worst = before
        .pixels()
        .zip(during.pixels())
        .map(|(a, b)| a.0.iter().zip(b.0).map(|(x, y)| x.abs_diff(y)).max().unwrap_or(0))
        .max()
        .unwrap_or(0);
    assert!(worst <= 3, "the switch frame differs from the old one by {worst} in some channel");
}

use duragon_app::state::Layer;
use gpui_kit::{AppContext as _, Rgba, Styled as _, ParentElement as _};

fn open_layer(h: &mut Harness, layer: Layer) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(layer, window, cx));
    })
    .expect("open layer");
    h.settle();
    h.advance(Duration::from_millis(500));
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Master `.i { transition: color var(--dur-ui) var(--ease-ui) }`, `.i:hover { color: var(--ink) }`: a chat control's
/// ink moves from faint to ink over 150ms rather than jumping.
fn move_mouse(h: &mut Harness, x: f32, y: f32) {
    use gpui_kit::{px, point, Modifiers, MouseMoveEvent, PlatformInput};
    h.cx.update_window(h.window, |_, window, cx| {
        window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: point(px(x), px(y)), pressed_button: None, modifiers: Modifiers::default() }), cx);
    })
    .expect("mouse move");
}

/// Sweeps the pointer over the window until `key`'s motion leaves its rest value, and returns the time since the draw
/// that started it, so a test can sample the transition from its start.
fn hover_until_moving(h: &mut Harness, key: &str, area: (std::ops::Range<u32>, std::ops::Range<u32>)) -> Duration {
    let rest = h.motion::<Rgba>(key).unwrap_or_else(|| panic!("no motion for {key}"));
    for y in area.1.step_by(6) {
        for x in area.0.clone().step_by(6) {
            move_mouse(h, x as f32, y as f32);
            h.draw();
            h.advance(Duration::from_millis(16));
            if h.motion::<Rgba>(key) != Some(rest) {
                return Duration::from_millis(16);
            }
        }
    }
    panic!("hovering nothing in the area moved {key}");
}

/// Master `.i { transition: color var(--dur-ui) var(--ease-ui) }`, `.i:hover { color: var(--ink) }`: a chat control's
/// ink moves from faint to ink over 150ms rather than jumping.
#[test]
fn a_chat_control_eases_to_ink_while_hovered() {
    let mut h = launch(Fixture::default());
    open_layer(&mut h, Layer::Chat);
    let key = "\"ChatClose\"-fg";
    let rest = h.motion::<Rgba>(key).expect("drawn");
    let start = hover_until_moving(&mut h, key, (700..1000, 0..120));
    let ink = h.cx.update(|cx| duragon_app::theme::theme(cx).c.ink);
    let times = [32, 80, 128, 176];
    let seen = h.sample(&times, |h| h.motion::<Rgba>(key).expect("drawn"));
    for (ms, c) in times.iter().zip(seen) {
        let t = (start.as_millis() as f32 + *ms as f32) / 150.0;
        close(c.r, lerp(rest.r, ink.r, Ease::Ui.sample(t.min(1.0))), &format!("red at {ms}ms"));
    }
}

/// Master `.find-bar { transition: border-color var(--dur-ui) var(--ease-ui) }`, `:focus-within` border.
#[test]
fn the_find_bar_border_eases_when_focus_leaves_it() {
    let mut h = launch(Fixture::default());
    open_layer(&mut h, Layer::FindBar);
    let key = "find-bar-border";
    let focused = h.motion::<Rgba>(key).expect("drawn");
    h.cx.update_window(h.window, |_, window, cx| {
        let editor = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
        let fh = gpui_kit::Focusable::focus_handle(&editor, cx);
        window.focus(&fh, cx);
    })
    .expect("blur");
    h.draw();
    let rule = h.cx.update(|cx| duragon_app::theme::theme(cx).c.rule);
    let times = [48, 96, 144];
    let seen = h.sample(&times, |h| h.motion::<Rgba>(key).expect("drawn"));
    for (ms, c) in times.iter().zip(seen) {
        let e = Ease::Ui.sample(*ms as f32 / 150.0);
        close(c.r, lerp(focused.r, rule.r, e), &format!("border red at {ms}ms"));
    }
}

/// Master `.code-tools { opacity: 0; transition: opacity var(--dur-ui) var(--ease-ui) }`, shown on `.code-block:hover`.
#[test]
fn code_block_tools_fade_in_over_150ms_when_the_block_is_hovered() {
    use duragon_editor::NodeType;
    let doc = serde_json::json!({ "type": "doc", "content": [
        { "type": "title", "content": [{ "type": "text", "text": "Code" }] },
        { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [{ "type": "text", "text": "fn main() {}" }] }
    ]});
    let mut h = launch(Fixture { notes: vec![("Code".into(), doc)], replace_default_note: true, ..Fixture::default() });
    h.advance(Duration::from_millis(400));
    let key = duragon_app::motion::probe::keys().into_iter().find(|k| k.starts_with("code-tools-opacity")).expect("the code block drew its tools");
    assert_eq!(h.motion::<Visual>(&key).expect("drawn").opacity, 0.0);
    h.cx.update_window(h.window, |_, _, cx| {
        let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
        let leaf = ed.read(cx).state().doc.children().iter().find(|b| matches!(b.ty(), NodeType::CodeBlock { .. })).expect("code block").key().get();
        ed.update(cx, |e, cx| e.set_code_hover(leaf, true, cx));
    })
    .expect("hover");
    h.draw();
    let times = [48, 96, 144];
    let seen = h.sample(&times, |h| h.motion::<Visual>(&key).expect("drawn").opacity);
    for (ms, v) in times.iter().zip(seen) {
        close(v, Ease::Ui.sample(*ms as f32 / 150.0), &format!("tools opacity at {ms}ms"));
    }
}

fn reflow_offsets() -> Vec<(String, f32, f32)> {
    let mut seen: Vec<_> = duragon_app::motion::probe::keys()
        .into_iter()
        .filter(|k| k.starts_with("header-reflow"))
        .filter_map(|k| {
            let p = duragon_app::motion::probe::get::<gpui_kit::Point<gpui_kit::Pixels>>(&k)?;
            Some((k, f32::from(p.x), f32::from(p.y)))
        })
        .collect();
    seen.sort_by(|a, b| a.0.cmp(&b.0));
    seen
}

/// Master `reflow.ts`: an item that changes line glides `translate(dx, dy) -> none` over 260ms `ease-step`.
#[test]
fn a_header_item_that_changes_line_glides_to_its_new_place() {
    use duragon_app::state::DragSide;
    let mut h = launch(Fixture::default());
    h.advance(Duration::from_millis(400));
    assert!(reflow_offsets().iter().all(|(_, x, y)| *x == 0.0 && *y == 0.0), "a settled row has no offsets");
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let page = ws.read(cx).page.clone();
        page.update(cx, |p, cx| {
            p.start_width_drag(DragSide::Right, 985.0, 690.0, cx);
            p.update_width_drag(800.0, cx);
            p.finish_width_drag(cx);
        });
    })
    .expect("narrow the page");
    h.draw();
    let first = reflow_offsets();
    let (key, x0, y0) = first.iter().find(|(_, x, y)| x.abs() > 0.5 || y.abs() > 0.5).cloned().expect("an item changed line and starts offset");
    let times = [64, 128, 192, 250];
    let seen = h.sample(&times, |_| {
        let (_, x, y) = reflow_offsets().into_iter().find(|(k, _, _)| *k == key).expect("drawn");
        (x, y)
    });
    for (ms, (x, y)) in times.iter().zip(seen) {
        let left = 1.0 - Ease::Step.sample(*ms as f32 / 260.0);
        close(x, x0 * left, &format!("{key} x at {ms}ms"));
        close(y, y0 * left, &format!("{key} y at {ms}ms"));
    }
}

#[test]
fn the_header_does_not_glide_under_reduced_motion() {
    use duragon_app::state::DragSide;
    let mut h = launch(Fixture::default());
    h.cx.update(|cx| cx.set_reduce_motion(true));
    h.advance(Duration::from_millis(400));
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let page = ws.read(cx).page.clone();
        page.update(cx, |p, cx| {
            p.start_width_drag(DragSide::Right, 985.0, 690.0, cx);
            p.update_width_drag(800.0, cx);
            p.finish_width_drag(cx);
        });
    })
    .expect("narrow the page");
    h.draw();
    assert!(reflow_offsets().iter().all(|(_, x, y)| *x == 0.0 && *y == 0.0));
}

const STEPS_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 170">
<g data-step="1" data-caption="One"><path d="M20 30 Q40 52 62 74" stroke="#000" stroke-width="2"/></g>
<g data-step="2" data-caption="Two"><rect x="110" y="68" width="100" height="64" stroke="#000" fill="none"/></g>
<g data-step="3" data-caption="Three"><circle cx="250" cy="100" r="20" stroke="#000" fill="none"/></g>
</svg>"##;

struct CardView {
    renders: std::rc::Rc<std::cell::Cell<u32>>,
}

impl gpui_kit::Render for CardView {
    fn render(&mut self, window: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
        use duragon_app::views::drawing::{render_drawing_card, DrawingSize};
        self.renders.set(self.renders.get() + 1);
        render_drawing_card("card", duragon_core::model::DrawingState::Done, Some(STEPS_SVG), true, DrawingSize::Margin, None, None, window, cx)
    }
}

/// Master reveals the next step from a `setTimeout`: between steps the page sits still. The card must not redraw every
/// frame through the 1300ms wait.
#[test]
fn an_autoplaying_drawing_idles_between_steps() {
    let mut h = launch(Fixture::default());
    let renders = std::rc::Rc::new(std::cell::Cell::new(0));
    let r = renders.clone();
    let win = h.cx.open_window(gpui_kit::size(gpui_kit::px(400.), gpui_kit::px(400.)), move |_, cx| cx.new(|_| CardView { renders: r })).expect("window");
    let step = |h: &mut Harness| {
        h.cx.advance_clock(Duration::from_millis(16));
        h.settle();
        h.cx.update_window(win.into(), |_, window, cx| window.simulate_next_frame(cx)).expect("frame");
        h.settle();
    };
    let mut at = 0;
    while at < 700 {
        step(&mut h);
        at += 16;
    }
    let before = renders.get();
    while at < 1300 {
        step(&mut h);
        at += 16;
    }
    let waiting = renders.get() - before;
    assert!(waiting <= 2, "the card redrew {waiting} times in 600ms of waiting for the next step");
}

const ONE_STEP_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 170">
<g data-step="1" data-caption="Only"><rect x="40" y="40" width="240" height="90" fill="#000"/></g>
</svg>"##;

fn click_window(h: &mut Harness, win: gpui_kit::AnyWindowHandle, x: f32, y: f32) {
    use gpui_kit::{point, px, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};
    let pos = point(px(x), px(y));
    h.cx.update_window(win, |_, window, cx| {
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
    .expect("click");
}

/// Clicking Replay on a 1-step drawing must clear `waking_for` so a fresh wake timer is scheduled for step 0 and
/// playback completes instead of stalling with the drawing hidden.
#[test]
fn replaying_a_one_step_drawing_wakes_and_completes_playback() {
    let mut h = launch(Fixture::default());
    let win: gpui_kit::AnyWindowHandle = h
        .cx
        .open_window(gpui_kit::size(gpui_kit::px(400.), gpui_kit::px(300.)), |_, cx| cx.new(|_| StepsCard { svg: ONE_STEP_SVG }))
        .expect("window")
        .into();
    let step_win = |h: &mut Harness, ms: u64| {
        let mut at = 0;
        while at < ms {
            h.cx.advance_clock(Duration::from_millis(16));
            h.settle();
            h.cx.update_window(win, |_, window, cx| window.simulate_next_frame(cx)).expect("frame");
            h.settle();
            at += 16;
        }
    };

    step_win(&mut h, 700);
    assert!(ink_pixels(&mut h, win) > 15_000, "initial playback reveals step 1");

    // Click the Replay button on the right edge of the 320px card controls row.
    let mut replayed = false;
    for y in (100..170).step_by(6) {
        click_window(&mut h, win, 308.0, y as f32);
        h.settle();
        h.cx.update_window(win, |_, window, cx| window.simulate_next_frame(cx)).expect("frame");
        h.settle();
        if ink_pixels(&mut h, win) < 3_000 {
            replayed = true;
            break;
        }
    }
    assert!(replayed, "clicking Replay should reset step 1 to hidden");

    step_win(&mut h, 700);
    assert!(ink_pixels(&mut h, win) > 15_000, "replayed 1-step drawing should wake and finish revealing step 1");
}

const STROMA_LINE: &str = "The light reactions make ATP in the stroma of the leaf.";

fn margin_renders(h: &mut Harness) -> u64 {
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update(|cx| ws.read(cx).page.read(cx).margin.read(cx).render_count())
}

/// Master's reading pencil draws for as long as its strokes take, then stops asking for frames; the blot breathes in its
/// own element. The margin must not rebuild every frame while a passage is being read.
#[test]
fn a_reading_passage_stops_redrawing_the_margin_once_the_pencil_is_done() {
    let doc = serde_json::json!({ "type": "doc", "content": [
        { "type": "title", "content": [{ "type": "text", "text": "Stroma" }] },
        { "type": "paragraph", "content": [{ "type": "text", "text": STROMA_LINE }] }
    ]});
    let mut h = launch(Fixture { notes: vec![("Stroma".into(), doc)], replace_default_note: true, ..Fixture::default() });
    h.draw().advance(Duration::from_millis(400));
    h.cx.update(|cx| {
        let threads = Models::get(cx).session.read(cx).scope().map(|s| s.threads.clone()).expect("scope");
        threads.update(cx, |th, cx| th.seed_thinking(duragon_core::model::AiTask::Read, STROMA_LINE.into(), cx));
    });
    h.draw().advance(Duration::from_millis(3000));
    let before = margin_renders(&mut h);
    h.advance(Duration::from_millis(1000));
    let idle = margin_renders(&mut h) - before;
    assert!(idle <= 2, "the margin rendered {idle} times in a second while only the blot was moving");
}

struct StepsCard {
    svg: &'static str,
}

impl gpui_kit::Render for StepsCard {
    fn render(&mut self, window: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
        use duragon_app::views::drawing::{render_drawing_card, DrawingSize};
        gpui_kit::div().size_full().bg(gpui_kit::rgb(0xffffff)).child(render_drawing_card("card", duragon_core::model::DrawingState::Done, Some(self.svg), true, DrawingSize::Margin, None, None, window, cx))
    }
}

fn ink_pixels(h: &mut Harness, win: gpui_kit::AnyWindowHandle) -> usize {
    let shot = h.cx.capture_screenshot(win).expect("frame");
    shot.pixels().filter(|p| p.0[0] < 200 && p.0[1] < 200 && p.0[2] < 200).count()
}

const FLAT_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 170"><rect x="40" y="40" width="240" height="90" fill="#000"/></svg>"##;

/// Master shows a drawing with no `data-step` groups at once; there is nothing to reveal.
#[test]
fn a_fresh_drawing_with_no_steps_is_there_on_its_first_frame() {
    let mut h = launch(Fixture::default());
    let win: gpui_kit::AnyWindowHandle = h.cx.open_window(gpui_kit::size(gpui_kit::px(400.), gpui_kit::px(300.)), |_, cx| cx.new(|_| StepsCard { svg: FLAT_SVG })).expect("window").into();
    h.settle();
    h.cx.update_window(win, |_, window, _| window.refresh()).expect("refresh");
    assert!(ink_pixels(&mut h, win) > 2000, "the drawing is not drawn on its first frame");
}

fn menu_veils() -> Vec<(String, f32)> {
    let mut v: Vec<_> = duragon_app::motion::probe::keys()
        .into_iter()
        .filter(|k| k.starts_with("note-menu-view"))
        .filter_map(|k| Some((k.clone(), duragon_app::motion::probe::get::<Option<Visual>>(&k)??.opacity)))
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// Master's `in:veil` sits on the menu view's `{#key}`: it plays when the view changes, not when the menu opens.
#[test]
fn a_sidebar_menu_veils_between_views_but_not_when_it_opens() {
    use duragon_app::views::sidebar::NoteMenuView;
    let mut h = launch(Fixture::default());
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    h.advance(Duration::from_millis(450));
    let ws = h.workspace.clone().expect("workspace");
    let note_id = h.cx.update(|cx| Models::get(cx).session.read(cx).open_note_id().unwrap().to_string());
    h.cx.update_window(h.window, |_, window, cx| {
        ws.read(cx).sidebar.clone().update(cx, |sb, cx| sb.open_note_menu_for(&note_id, window, cx));
    })
    .expect("open the note menu");
    h.draw();
    let opening = h.sample(&[0, 32, 64, 96], |_| menu_veils());
    for frame in &opening {
        assert!(frame.iter().all(|(_, o)| *o == 1.0), "the menu's first view veiled in on open: {frame:?}");
    }
    h.cx.update_window(h.window, |_, _, cx| {
        ws.read(cx).sidebar.clone().update(cx, |sb, cx| sb.set_note_menu_view(NoteMenuView::Move, cx));
    })
    .expect("switch view");
    h.draw();
    let times = [32, 64, 96, 128];
    let seen = h.sample(&times, |_| menu_veils().into_iter().find(|(k, _)| k == "note-menu-view-1").map(|(_, o)| o));
    for (ms, o) in times.iter().zip(seen) {
        close(o.expect("the new view veils in"), Ease::Step.sample(*ms as f32 / 150.0), &format!("veil at {ms}ms"));
    }
}

fn page_rises() -> Vec<(String, Visual)> {
    let mut v: Vec<_> = duragon_app::motion::probe::keys()
        .into_iter()
        .filter(|k| k.starts_with("customize-page-view"))
        .filter_map(|k| Some((k.clone(), duragon_app::motion::probe::get::<Option<Visual>>(&k)??)))
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

fn open_customize(h: &mut Harness, page: duragon_app::state::CustomizePage) {
    use duragon_app::state::Modal;
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Customize(page)), window, cx));
    })
    .expect("open customize");
    h.draw();
}

/// Master's page `in:rise` is local to its `{#key page}`: the dialog opening does not play it, each page change plays it
/// from the start, however soon after the last one.
#[test]
fn customize_pages_rise_on_a_page_change_and_not_when_the_dialog_opens() {
    use duragon_app::state::CustomizePage::{Appearance, General};
    let mut h = launch(Fixture::default());
    open_customize(&mut h, General);
    for frame in h.sample(&[0, 32, 64], |_| page_rises()) {
        assert!(frame.iter().all(|(_, v)| v.opacity == 1.0), "the first page rose on open: {frame:?}");
    }
    h.advance(Duration::from_millis(300));
    open_customize(&mut h, Appearance);
    let seen = h.sample(&[0, 45, 90, 135], |_| page_rises().into_iter().find(|(k, _)| k == "customize-page-view-1").map(|(_, v)| v));
    for (ms, v) in [0, 45, 90, 135].iter().zip(seen) {
        let e = Ease::QuintOut.sample(*ms as f32 / 180.0);
        let v = v.expect("the new page rises");
        close(v.opacity, e, &format!("page opacity at {ms}ms"));
        close(f32::from(v.offset.y), 4.0 * (1.0 - e), &format!("page offset at {ms}ms"));
    }
    h.advance(Duration::from_millis(60));
    open_customize(&mut h, General);
    let back = page_rises().into_iter().find(|(k, _)| k == "customize-page-view-2").map(|(_, v)| v).expect("the page rises again");
    close(back.opacity, 0.0, "going back mid-rise starts the page from nothing");
}

fn set_sidebar(h: &mut Harness, open: bool) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(open, window, cx));
    })
    .expect("sidebar");
    h.draw();
}

fn folder_unfolds() -> Vec<(String, f32)> {
    duragon_app::motion::probe::keys()
        .into_iter()
        .filter(|k| k.starts_with("folder-unfold"))
        .filter_map(|k| Some((k.clone(), duragon_app::motion::probe::get::<Option<Visual>>(&k)??.reveal)))
        .collect()
}

/// Master keeps the sidebar mounted behind `visibility: hidden`, and an `{#if}` transition is local: folders that were
/// open stay open when the drawer comes back, they do not unfold again.
#[test]
fn an_expanded_folder_does_not_unfold_again_each_time_the_drawer_opens() {
    let mut h = launch(Fixture { folders: vec!["Plants".into()], ..Fixture::default() });
    let (note, folder) = h.cx.update(|cx| {
        let m = Models::get(cx);
        (m.session.read(cx).open_note_id().unwrap().to_string(), m.library.read(cx).folders[0].id.clone())
    });
    h.cx.update(|cx| Models::cloned(cx).session.update(cx, |s, cx| s.move_note(note, Some(folder), cx)));
    h.settle();
    set_sidebar(&mut h, true);
    h.advance(Duration::from_millis(600));
    set_sidebar(&mut h, false);
    h.advance(Duration::from_millis(600));
    set_sidebar(&mut h, true);
    let frames = h.sample(&[0, 32, 64, 96], |_| folder_unfolds());
    for frame in frames {
        assert!(!frame.is_empty(), "the folder drew its children");
        assert!(frame.iter().all(|(_, reveal)| *reveal == 1.0), "the open folder unfolded again: {frame:?}");
    }
}


/// Ctrl+F is a keyboard open: the find bar is fully there on its first frame.
#[test]
fn the_find_bar_opens_without_a_rise() {
    let mut h = launch(Fixture::default());
    open_layer(&mut h, Layer::FindBar);
    let keys = duragon_app::motion::probe::keys();
    let key = keys.iter().find(|k| k.starts_with("find-bar-presence")).unwrap_or_else(|| panic!("find bar drew its presence: {keys:?}"));
    let v = h.motion::<Option<Visual>>(key).flatten().expect("drawn");
    assert_eq!((v.opacity, f32::from(v.offset.y), v.scale), (1.0, 0.0, 1.0));
}

/// Copy swaps to a check: the incoming icon scales 0.9 -> 1 and fades in over 150ms `ease-step`, the old one fades out.
#[test]
fn the_copy_icon_cross_fades_to_the_check() {
    use duragon_editor::NodeType;
    let doc = serde_json::json!({ "type": "doc", "content": [
        { "type": "title", "content": [{ "type": "text", "text": "Code" }] },
        { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [{ "type": "text", "text": "fn main() {}" }] }
    ]});
    let mut h = launch(Fixture { notes: vec![("Code".into(), doc)], replace_default_note: true, ..Fixture::default() });
    h.advance(Duration::from_millis(400));
    let find = |part: &str| duragon_app::motion::probe::keys().into_iter().find(|k| k.starts_with("code-copy") && k.ends_with(part)).unwrap_or_else(|| panic!("{part} layer drew: {:?}", duragon_app::motion::probe::keys()));
    let (copy, check) = (find("-copy"), find("-check"));
    assert_eq!(h.motion::<Visual>(&check).expect("drawn").opacity, 0.0);
    assert_eq!(h.motion::<Visual>(&copy).expect("drawn").opacity, 1.0);
    h.cx.update_window(h.window, |_, _, cx| {
        let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
        let leaf = ed.read(cx).state().doc.children().iter().find(|b| matches!(b.ty(), NodeType::CodeBlock { .. })).expect("code block").key().get();
        ed.update(cx, |e, cx| e.copy_code_block(leaf, "x".into(), cx));
    })
    .expect("copy");
    h.draw();
    let times = [48, 96, 144];
    let seen = h.sample(&times, |h| (h.motion::<Visual>(&check).expect("drawn"), h.motion::<Visual>(&copy).expect("drawn")));
    for (ms, (inc, out)) in times.iter().zip(seen) {
        let e = Ease::Step.sample(*ms as f32 / 150.0);
        close(inc.opacity, e, &format!("check opacity at {ms}ms"));
        close(inc.scale, 0.9 + 0.1 * e, &format!("check scale at {ms}ms"));
        close(out.opacity, 1.0 - e, &format!("copy opacity at {ms}ms"));
    }
}
