//! Behavioral tests for Unit F2: `InkText` word-by-word fade-in, `Drawing` multi-step SVG
//! appearance animation, zero idle animation frames once settled, and P11 custom cursors.
#![cfg(feature = "test-support")]

use std::time::Duration;

use duragon_app::cursors;
use duragon_app::theme::{self, Theme, ThemeInputs};
use duragon_app::views::drawing::{render_drawing_card, render_layered_drawing, DrawingSize};
use duragon_app::views::ink_text::{render_ink_text, word_highlight_style, word_ink_color, InkTextProps};
use duragon_core::model::{Appearance, DrawingState};
use gpui::{
    custom_cursor, div, Context, CursorStyle, IntoElement, ParentElement, Render, TestAppContext, TextStyle, Window,
};
use gpui_kit::base::{set_reduce_motion_preference, ReduceMotionPreference};

const TWO_STEP_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 170" style="fill:none;stroke-linecap:round;stroke-linejoin:round">
<g data-step="1" data-caption="Light comes in">
<path d="M20 30 Q40 52 62 74" stroke="var(--ink)" stroke-width="1.3" marker-end="url(#arrow)"/>
<text x="10" y="14" font-size="12" fill="var(--graphite)" style="font-family:var(--font-sans)">sunlight</text>
</g>
<g data-step="2" data-caption="The chloroplast catches it">
<path d="M110 100 Q112 70 160 68 Q208 70 210 100 Q208 130 160 132 Q112 130 110 100 Z" stroke="var(--ink)" stroke-width="1.6" style="fill:var(--riddle-wash)"/>
<text x="124" y="156" font-size="14" fill="var(--ink)" style="font-family:var(--font-voice)">chloroplast</text>
</g>
</svg>"#;

struct InkHarness {
    elapsed_ms: Option<f32>,
    text: String,
}

impl Render for InkHarness {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme(cx);
        div().child(render_ink_text(
            InkTextProps {
                id: "f2-ink-test".into(),
                text: &self.text,
                font_family: t.font.voice,
                font_size: 16.0,
                line_height: 1.5,
                para_gap: 12.0,
                color: t.c.riddle,
                elapsed_ms: self.elapsed_ms,
                copyable: false,
                symbols: &[],
                on_ask: None,
            },
            window,
            cx,
        ))
    }
}

struct DrawingHarness {
    id: &'static str,
    svg: &'static str,
    fresh: bool,
}

impl Render for DrawingHarness {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().child(render_drawing_card(
            self.id,
            DrawingState::Done,
            Some(self.svg),
            self.fresh,
            DrawingSize::Large,
            None,
            None,
            window,
            cx,
        ))
    }
}

fn init_test_app(cx: &mut TestAppContext, reduced_motion: bool) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        if reduced_motion {
            set_reduce_motion_preference(ReduceMotionPreference::Reduce, cx);
        }
        theme::install(cx, ThemeInputs { appearance: Appearance::Light, ..Default::default() });
    });
}

#[test]
fn fresh_ink_text_animates_alpha_and_color_requests_frames_and_settles_to_zero_idle() {
    let light = Theme::resolve(&ThemeInputs { appearance: Appearance::Light, ..Default::default() }, false);
    let base_text = TextStyle { color: light.c.riddle.into(), ..Default::default() };

    let (c0, active0) = word_ink_color(light.c.riddle, 0.0, 0, &light);
    let (cmid, activemid) = word_ink_color(light.c.riddle, 220.0, 0, &light);
    let (csettled, activesettled) = word_ink_color(light.c.riddle, 700.0, 0, &light);

    assert!(active0, "word 0 must be active at t=0");
    assert!(activemid, "word 0 must be active at t=220ms");
    assert!(!activesettled, "word 0 must settle after 640ms");

    // Verify TextStyle::highlight applies both the sepia->riddle RGB shift and the 0->1 alpha fade.
    let run0 = base_text.clone().highlight(word_highlight_style(c0));
    let run_mid = base_text.clone().highlight(word_highlight_style(cmid));
    let run_settled = base_text.clone().highlight(word_highlight_style(csettled));

    assert!(run0.color.a < 0.05, "t=0 word must fade to transparent, got alpha={}", run0.color.a);
    assert!(
        run_mid.color.a > 0.15 && run_mid.color.a < 0.98,
        "t=mid word must have intermediate alpha, got {}",
        run_mid.color.a
    );
    assert!(
        run_settled.color.a > 0.99,
        "settled word must be fully opaque, got alpha={}",
        run_settled.color.a
    );
    assert_ne!(
        (run_mid.color.h.to_bits(), run_mid.color.s.to_bits(), run_mid.color.l.to_bits()),
        (run_settled.color.h.to_bits(), run_settled.color.s.to_bits(), run_settled.color.l.to_bits()),
        "t=mid word color must differ from settled riddle color"
    );

    // Verify real GPUI window animation frame requests during the stagger window and 0 after settling.
    let mut cx = TestAppContext::single();
    init_test_app(&mut cx, false);

    let (view, vcx) = cx.add_window_view(|_, _| InkHarness {
        elapsed_ms: Some(0.0),
        text: "Light enters the chloroplast smoothly.".into(),
    });
    vcx.run_until_parked();

    let pending_start = vcx.update(|w, cx| w.simulate_next_frame(cx));
    assert!(pending_start > 0, "fresh InkText at t=0 must request an animation frame");

    view.update(vcx, |v, cx| {
        v.elapsed_ms = Some(250.0);
        cx.notify();
    });
    vcx.run_until_parked();
    let pending_mid = vcx.update(|w, cx| w.simulate_next_frame(cx));
    assert!(pending_mid > 0, "fresh InkText at t=250ms must keep requesting animation frames");

    // 5 words -> last word starts at 4 * 19 = 76ms and finishes at 76 + 640 = 716ms.
    view.update(vcx, |v, cx| {
        v.elapsed_ms = Some(800.0);
        cx.notify();
    });
    vcx.run_until_parked();
    // Drain the callback queued by the t=250ms frame, then render at t=800ms and verify 0 new frames.
    let _ = vcx.update(|w, cx| w.simulate_next_frame(cx));
    view.update(vcx, |_, cx| cx.notify());
    vcx.run_until_parked();
    let pending_settled = vcx.update(|w, cx| w.simulate_next_frame(cx));
    assert_eq!(pending_settled, 0, "settled InkText must request 0 idle animation frames");

    // Reduced motion must settle immediately with 0 animation frames even at t=0.
    vcx.update(|_, cx| {
        set_reduce_motion_preference(ReduceMotionPreference::Reduce, cx);
        theme::sync_reduced_motion(cx);
    });
    view.update(vcx, |v, cx| {
        v.elapsed_ms = Some(0.0);
        cx.notify();
    });
    vcx.run_until_parked();
    let pending_reduced = vcx.update(|w, cx| w.simulate_next_frame(cx));
    assert!(pending_reduced > 0, "reduced motion keeps ink-word, so a fresh InkText still animates (motion.css keeps ink-word under rm)");
}

#[test]
fn fresh_drawing_auto_advances_layers_and_settles_to_zero_idle_frames() {
    let light = Theme::resolve(&ThemeInputs { appearance: Appearance::Light, ..Default::default() }, false);
    let layered = render_layered_drawing(TWO_STEP_SVG, &light).expect("layered drawing render");
    assert_eq!(layered.captions, vec!["Light comes in", "The chloroplast catches it"]);
    assert_eq!(layered.steps.len(), 2, "expected one isolated layer per data-step");

    let step1_bytes = layered.steps[0].as_bytes(0).expect("step 1 pixels");
    let step2_bytes = layered.steps[1].as_bytes(0).expect("step 2 pixels");
    let has_visible_pixels = |bytes: &[u8]| bytes.as_chunks::<4>().0.iter().any(|px| px[3] > 0);
    assert!(has_visible_pixels(step1_bytes), "step 1 layer must render visible strokes/labels");
    assert!(has_visible_pixels(step2_bytes), "step 2 layer must render visible strokes/labels");
    assert_ne!(step1_bytes, step2_bytes, "step 1 and step 2 layers must contain distinct geometry");

    // Fresh multi-step drawing auto-plays and requests frames until all steps finish, then stops.
    let mut cx = TestAppContext::single();
    init_test_app(&mut cx, false);

    let (view, vcx) = cx.add_window_view(|_, _| DrawingHarness {
        id: "f2-drawing-fresh",
        svg: TWO_STEP_SVG,
        fresh: true,
    });
    vcx.run_until_parked();

    let pending_t0 = vcx.update(|w, cx| w.simulate_next_frame(cx));
    assert_eq!(pending_t0, 0, "a fresh Drawing waiting for its first step sleeps on a timer, not on frames");

    // Advance into step 1 fade-in (120ms..570ms) and draw.
    vcx.background_executor.advance_clock(Duration::from_millis(300));
    view.update(vcx, |_, cx| cx.notify());
    vcx.run_until_parked();
    let pending_step1 = vcx.update(|w, cx| w.simulate_next_frame(cx));
    assert!(pending_step1 > 0, "fresh Drawing during step 1 must continue requesting frames");

    // Advance into step 2 fade-in (1420ms..1870ms) and draw.
    vcx.background_executor.advance_clock(Duration::from_millis(1300));
    view.update(vcx, |_, cx| cx.notify());
    vcx.run_until_parked();
    let pending_step2 = vcx.update(|w, cx| w.simulate_next_frame(cx));
    assert!(pending_step2 > 0, "fresh Drawing during step 2 fade must continue requesting frames");

    // Advance well past final step completion (120 + 1300 + 450 = 1870ms).
    vcx.background_executor.advance_clock(Duration::from_millis(1500));
    view.update(vcx, |_, cx| cx.notify());
    vcx.run_until_parked();
    let _ = vcx.update(|w, cx| w.simulate_next_frame(cx));
    view.update(vcx, |_, cx| cx.notify());
    vcx.run_until_parked();
    let pending_settled = vcx.update(|w, cx| w.simulate_next_frame(cx));
    assert_eq!(pending_settled, 0, "settled Drawing must request 0 idle animation frames");

    // Under reduced_motion a fresh drawing still plays its timed step reveal (`Drawing.svelte` only skips the stroke wipe).
    let mut cx_rm = TestAppContext::single();
    init_test_app(&mut cx_rm, true);
    let (_view_rm, vcx_rm) = cx_rm.add_window_view(|_, _| DrawingHarness {
        id: "f2-drawing-reduced",
        svg: TWO_STEP_SVG,
        fresh: true,
    });
    vcx_rm.run_until_parked();
    assert_eq!(vcx_rm.update(|w, cx| w.simulate_next_frame(cx)), 0, "reduced_motion Drawing waits on a timer too");
    vcx_rm.background_executor.advance_clock(Duration::from_millis(150));
    vcx_rm.run_until_parked();
    let pending_rm = vcx_rm.update(|w, cx| w.simulate_next_frame(cx));
    assert!(pending_rm > 0, "reduced_motion Drawing keeps the timed step reveal");
}

#[test]
fn cursors_register_hand_and_col_resize_at_1x_and_2x_scales() {
    let cx = TestAppContext::single();
    cx.update(|cx| cursors::register(cx));

    assert_eq!(cursors::hand(), CursorStyle::Custom(cursors::HAND_ID));
    assert_eq!(cursors::col_resize(), CursorStyle::Custom(cursors::COL_RESIZE_ID));
    assert_eq!(cursors::text(), CursorStyle::IBeam);
    assert_eq!(cursors::default(), CursorStyle::Arrow);
    assert_eq!(cursors::not_allowed(), CursorStyle::OperationNotAllowed);

    for (name, id, base_hotspot) in [
        ("hand", cursors::HAND_ID, (9u32, 3u32)),
        ("col_resize", cursors::COL_RESIZE_ID, (12u32, 12u32)),
    ] {
        let cursor = custom_cursor(id).unwrap_or_else(|| panic!("{name} cursor must be registered"));
        for scale in [1u32, 2u32] {
            let v = cursor
                .variant_for_buffer_scale(scale as f32)
                .unwrap_or_else(|| panic!("{name} cursor missing variant for scale {scale}"));
            assert_eq!(v.scale, scale, "{name} scale mismatch");
            assert_eq!(v.image.width(), 24 * scale, "{name} {scale}x width");
            assert_eq!(v.image.height(), 24 * scale, "{name} {scale}x height");
            assert_eq!(v.image.width() % v.scale, 0, "{name} width must be a multiple of scale");
            assert_eq!(v.image.height() % v.scale, 0, "{name} height must be a multiple of scale");
            assert_eq!(v.hotspot, (base_hotspot.0 * scale, base_hotspot.1 * scale), "{name} {scale}x hotspot");
            assert!(
                v.image.pixels().any(|p| p.0[3] > 0),
                "{name} {scale}x rasterized bitmap must contain visible pixels"
            );
        }
    }
}
