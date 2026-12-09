//! Parity pass 2, unit focusnav: an explained formula symbol is a tab stop, and Enter asks about it (`symbolButtons`).
#![cfg(feature = "test-support")]

use std::sync::{Arc, Mutex};

use duragon_app::theme::{self, ThemeInputs};
use duragon_app::views::ink_text::{render_ink_text, InkTextProps};
use duragon_core::model::{Appearance, Symbol};
use gpui::{div, Context, IntoElement, ParentElement, Render, TestAppContext, Window};

struct Formula {
    symbols: Vec<Symbol>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Render for Formula {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme(cx);
        let asked = self.asked.clone();
        div().child(render_ink_text(
            InkTextProps {
                id: "symbol-keys".into(),
                text: "Circles obey $A = \\pi r^2$ always.",
                font_family: t.font.voice,
                font_size: 16.0,
                line_height: 1.5,
                para_gap: 12.0,
                color: t.c.riddle,
                elapsed_ms: None,
                copyable: false,
                symbols: &self.symbols,
                on_ask: Some(Arc::new(move |s, _, _| asked.lock().expect("lock").push(s.tex))),
            },
            window,
            cx,
        ))
    }
}

#[test]
fn a_symbol_takes_focus_by_tab_and_enter_asks_about_it() {
    let mut cx = TestAppContext::single();
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::install(cx, ThemeInputs { appearance: Appearance::Light, ..Default::default() });
    });
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (_, vcx) = cx.add_window_view(|_, _| Formula {
        symbols: vec![Symbol { tex: "\\pi".into(), meaning: "circumference over diameter".into() }],
        asked: asked.clone(),
    });
    vcx.run_until_parked();
    vcx.update(|w, cx| w.focus_next(cx));
    vcx.run_until_parked();
    assert!(vcx.update(|w, cx| w.focused(cx).is_some()), "Tab reaches the symbol");

    vcx.simulate_keystrokes("escape");
    assert!(asked.lock().expect("lock").is_empty(), "Escape hides the tip and asks nothing");
    assert!(vcx.update(|w, cx| w.focused(cx).is_some()), "Escape leaves focus on the symbol");

    vcx.simulate_keystrokes("enter");
    vcx.update(|w, cx| {
        let keystroke = gpui::Keystroke::parse("enter").expect("keystroke");
        w.dispatch_event(gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }), cx);
    });
    vcx.run_until_parked();
    assert_eq!(*asked.lock().expect("lock"), vec!["\\pi".to_string()], "Enter asks about the symbol");
}

#[test]
fn scrolling_hides_the_symbol_tip() {
    let mut cx = TestAppContext::single();
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::install(cx, ThemeInputs { appearance: Appearance::Light, ..Default::default() });
    });
    let (_, vcx) = cx.add_window_view(|_, _| Formula {
        symbols: vec![Symbol { tex: "\\pi".into(), meaning: "circumference over diameter".into() }],
        asked: Arc::default(),
    });
    vcx.run_until_parked();
    vcx.update(|w, cx| w.focus_next(cx));
    vcx.run_until_parked();
    vcx.executor().advance_clock(std::time::Duration::from_millis(400));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("symbol-tip").is_some(), "focus shows the tip");

    vcx.simulate_event(gpui::ScrollWheelEvent {
        position: gpui::point(gpui::px(10.), gpui::px(10.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-30.))),
        ..Default::default()
    });
    for _ in 0..12 {
        vcx.executor().advance_clock(std::time::Duration::from_millis(50));
        vcx.update(|w, _| w.refresh());
        vcx.run_until_parked();
    }
    assert!(vcx.debug_bounds("symbol-tip").is_none(), "a scroll hides it");
}
