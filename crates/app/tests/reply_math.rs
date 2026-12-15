//! AI-reply math: inline math sits on the text baseline at body size, display math never clips its start, and a
//! symbol tip sizes to its text.
#![cfg(feature = "test-support")]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use duragon_app::theme::{self, ThemeInputs};
use duragon_app::verify::harness::bare;
use duragon_app::views::ink_text::{render_ink_text, InkTextProps};
use duragon_core::model::{Appearance, Symbol};
use gpui::{AppContext as _, div, px, size, AnyWindowHandle, Context, IntoElement, ParentElement, Render, Styled, TestAppContext, Window};

const FONT: f32 = 17.0;
const PAD: f32 = 16.0;

struct Reply {
    text: String,
    symbols: Vec<Symbol>,
}

impl Render for Reply {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme(cx);
        div().size_full().bg(t.c.paper).p(px(PAD)).child(render_ink_text(
            InkTextProps {
                id: "reply-math".into(),
                text: &self.text,
                font_family: t.font.voice,
                font_size: FONT,
                line_height: 1.5,
                para_gap: 12.0,
                color: t.c.riddle,
                elapsed_ms: None,
                copyable: false,
                symbols: &self.symbols,
                on_ask: Some(Arc::new(|_, _, _| {})),
            },
            window,
            cx,
        ))
    }
}

fn shot(text: &str, symbols: Vec<Symbol>, width: f32, height: f32, name: &str) -> image::RgbaImage {
    let mut cx = bare();
    let text = text.to_string();
    let window: AnyWindowHandle = cx
        .open_window(size(px(width), px(height)), move |_, cx| cx.new(|_| Reply { text, symbols }))
        .expect("window")
        .into();
    cx.update_window(window, |_, w, _| w.refresh()).unwrap();
    let img = cx.capture_screenshot(window).expect("screenshot");
    let dir = PathBuf::from(std::env::var("REPLY_MATH_OUT").unwrap_or_else(|_| "/tmp/claude-1000/reply-math".into()));
    std::fs::create_dir_all(&dir).ok();
    img.save(dir.join(format!("{name}.png"))).ok();
    img
}

fn is_ink(img: &image::RgbaImage, x: u32, y: u32) -> bool {
    let bg = img.get_pixel(0, 0);
    let p = img.get_pixel(x, y);
    (0..3).any(|i| (p[i] as i16 - bg[i] as i16).abs() > 40)
}

/// Ink column runs (start, end exclusive) inside rows `y0..y1`, with gaps of at least `gap` columns splitting runs.
fn runs(img: &image::RgbaImage, y0: u32, y1: u32, gap: u32) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for x in 0..img.width() {
        if (y0..y1.min(img.height())).any(|y| is_ink(img, x, y)) {
            match out.last_mut() {
                Some(last) if x - last.1 < gap => last.1 = x + 1,
                _ => out.push((x, x + 1)),
            }
        }
    }
    out
}

fn bottom(img: &image::RgbaImage, x0: u32, x1: u32, y0: u32, y1: u32) -> u32 {
    (y0..y1).rev().find(|&y| (x0..x1).any(|x| is_ink(img, x, y))).expect("ink")
}

fn top(img: &image::RgbaImage, x0: u32, x1: u32, y0: u32, y1: u32) -> u32 {
    (y0..y1).find(|&y| (x0..x1).any(|x| is_ink(img, x, y))).expect("ink")
}

/// Device pixels per logical pixel in captured images.
fn scale(img: &image::RgbaImage, width: f32) -> f32 {
    img.width() as f32 / width
}

#[test]
fn inline_math_sits_on_the_text_baseline_at_body_size() {
    let w = 420.0;
    let img = shot("For $n$ samples with targets $y$ and more words here", Vec::new(), w, 80.0, "inline");
    let s = scale(&img, w);
    let rows = (0, img.height());
    let r = runs(&img, rows.0, rows.1, (4.0 * s) as u32);
    let (for_run, n_run) = (r[0], r[1]);
    let base_text = bottom(&img, for_run.0, for_run.0 + (14.0 * s) as u32, rows.0, rows.1);
    let base_math = bottom(&img, n_run.0, n_run.1, rows.0, rows.1);
    let delta = (base_math as f32 - base_text as f32) / s;
    assert!(delta.abs() <= 1.0, "math baseline is {delta}px (positive is low) off the text baseline");

    let s_run = r[2];
    let xh_top = top(&img, s_run.0, s_run.0 + (5.0 * s) as u32, rows.0, rows.1);
    let xh_base = bottom(&img, s_run.0, s_run.0 + (5.0 * s) as u32, rows.0, rows.1);
    let x_height = (xh_base - xh_top) as f32 / s;
    let n_top = top(&img, n_run.0, n_run.1, rows.0, rows.1);
    let n_h = (base_math - n_top) as f32 / s;
    assert!(n_h <= x_height * 1.1 && n_h >= x_height * 0.9, "math n is {n_h}px tall against a {x_height}px text x-height");
}

const ADAM: &str = "$$m_t = \\beta_1 m_{t-1} + (1-\\beta_1) g_t, \\quad v_t = \\beta_2 v_{t-1} + (1-\\beta_2) g_t^2$$ $$\\hat m_t = \\frac{m_t}{1-\\beta_1^t}, \\quad \\hat v_t = \\frac{v_t}{1-\\beta_2^t}, \\quad \\theta_t = \\theta_{t-1} - \\alpha \\frac{\\hat m_t}{\\sqrt{\\hat v_t}+\\epsilon}$$";

#[test]
fn display_math_wider_than_the_reply_never_loses_its_start() {
    let w = 430.0;
    let img = shot(ADAM, Vec::new(), w, 220.0, "display");
    let s = scale(&img, w);
    let first = runs(&img, 0, img.height(), 1000).first().copied().expect("ink");
    assert!(first.0 as f32 / s >= PAD - 1.0, "display math starts at x={}px, left of the reply column", first.0 as f32 / s);
}

#[test]
fn a_symbol_tip_sizes_to_its_text() {
    let mut cx = TestAppContext::single();
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::install(cx, ThemeInputs { appearance: Appearance::Light, ..Default::default() });
    });
    let (_, vcx) = cx.add_window_view(|_, _| Reply {
        text: "Here $m_t$ is a running average.".into(),
        symbols: vec![Symbol { tex: "m_t".into(), meaning: "running average of the gradient".into() }],
    });
    vcx.run_until_parked();
    vcx.update(|w, cx| w.focus_next(cx));
    vcx.run_until_parked();
    vcx.executor().advance_clock(Duration::from_millis(400));
    vcx.run_until_parked();
    let tip = vcx.debug_bounds("symbol-tip").expect("focus shows the tip");
    assert!(f32::from(tip.size.width) > 120.0, "tip is {}px wide", f32::from(tip.size.width));
}


#[test]
fn explainable_symbols_keep_their_dotted_rule_under_the_glyphs() {
    let text = format!("I'll start with the moving averages. With gradient $g_t$ at step $t$:\n{ADAM}\nHere $m_t$ is a running average.");
    let symbols = vec![
        Symbol { tex: "m_t".into(), meaning: "average".into() },
        Symbol { tex: "g_t".into(), meaning: "gradient".into() },
        Symbol { tex: "\\beta_1".into(), meaning: "decay".into() },
    ];
    shot(&text, symbols, 560.0, 360.0, "symbols");
}


mod ink_alignment {
    use duragon_app::editor::math::{render_math, render_math_svg};
    use duragon_app::views::ink_text::mark_symbols_with_color;
    use duragon_core::model::Symbol;
    use gpui::rgb;

    const RASTER_SCALE: f32 = 2.0;

    fn symbols() -> Vec<Symbol> {
        ["m_t", "v_t", "g_t", "\\beta_1", "\\beta_2", "\\hat m_t", "\\hat v_t", "\\theta_t", "\\epsilon"]
            .iter()
            .map(|t| Symbol { tex: (*t).into(), meaning: "x".into() })
            .collect()
    }

    fn tag_of(color_dbg: &str) -> u8 {
        let at = color_dbg.find("b: ").expect("b channel") + 3;
        let rest = &color_dbg[at..];
        let end = rest.find([',', ' ', '}']).unwrap_or(rest.len());
        (rest[..end].parse::<f32>().expect("float") * 255.0).round() as u8
    }

    /// Ink bounding box per marker tag, in layout units of the painted image (logical px).
    fn ink_boxes(image: &gpui::RenderImage, scale: f32) -> std::collections::BTreeMap<u8, (f32, f32, f32, f32)> {
        let size = image.size(0);
        let (w, h) = (size.width.0 as usize, size.height.0 as usize);
        let bytes = image.as_bytes(0).expect("frame");
        let mut out: std::collections::BTreeMap<u8, (f32, f32, f32, f32)> = Default::default();
        for y in 0..h {
            for x in 0..w {
                let p = &bytes[(y * w + x) * 4..][..4];
                let (b, g, r, a) = (p[0], p[1], p[2], p[3]);
                if a < 250 || r < 200 || g > 60 {
                    continue;
                }
                let e = out.entry(b).or_insert((f32::MAX, f32::MAX, f32::MIN, f32::MIN));
                let (fx, fy) = (x as f32 / scale, y as f32 / scale);
                *e = (e.0.min(fx), e.1.min(fy), e.2.max(fx + 1.0 / scale), e.3.max(fy + 1.0 / scale));
            }
        }
        out
    }

    pub fn offsets(tex: &str, display: bool) -> Vec<(String, f32, f32, f32, f32)> {
        let (marked, _) = mark_symbols_with_color(tex, &symbols());
        let font = duragon_app::editor::math::math_font_size(17.0);
        let svg = render_math_svg(&marked, display, font).expect("svg");
        let rendered = render_math(&marked, display, font, rgb(0x000000)).expect("render");
        let k = rendered.px_per_unit();
        let ink = ink_boxes(&rendered.image, RASTER_SCALE);
        let mut rows = Vec::new();
        for b in svg.symbol_boxes {
            let tag = tag_of(&b.color);
            let Some(i) = ink.get(&tag) else { continue };
            let (bx, by, bw, bh) = (b.x * k, b.y * k, b.width * k, b.height * k);
            rows.push((b.color.clone(), bx - i.0, (bx + bw) - i.2, by - i.1, (by + bh) - i.3));
        }
        rows
    }

    pub fn layout_shift(tex: &str, display: bool) -> (f32, f32, usize) {
        let (marked, _) = mark_symbols_with_color(tex, &symbols());
        let font = duragon_app::editor::math::math_font_size(17.0);
        let plain = render_math(tex, display, font, rgb(0x000000)).expect("plain");
        let marked = render_math(&marked, display, font, rgb(0x000000)).expect("marked");
        let (a, b) = (plain.image.as_bytes(0).expect("frame"), marked.image.as_bytes(0).expect("frame"));
        let differing = if a.len() == b.len() { a.chunks(4).zip(b.chunks(4)).filter(|(p, q)| p[3] != q[3]).count() } else { usize::MAX };
        (plain.width, marked.width, differing)
    }

    pub const FORMULAS: [(&str, bool); 3] = [
        ("m_t = \\beta_1 m_{t-1} + (1-\\beta_1) g_t, \\quad v_t = \\beta_2 v_{t-1} + (1-\\beta_2) g_t^2", true),
        ("\\hat m_t = \\frac{m_t}{1-\\beta_1^t}, \\quad \\hat v_t = \\frac{v_t}{1-\\beta_2^t}, \\quad \\theta_t = \\theta_{t-1} - \\alpha \\frac{\\hat m_t}{\\sqrt{\\hat v_t}+\\epsilon}", true),
        ("g_t", false),
    ];
}


#[test]
fn symbol_boxes_hug_the_ink_of_their_glyphs() {
    for (tex, display) in ink_alignment::FORMULAS {
        let rows = ink_alignment::offsets(tex, display);
        assert!(rows.len() >= 2, "{tex}: located {} symbols", rows.len());
        for (marker, left, right, top, bottom) in rows {
            let worst = left.abs().max(right.abs()).max(top.abs()).max(bottom.abs());
            assert!(
                worst <= 1.0,
                "symbol {marker} in {tex}: box edges are off the ink by left {left:.2}, right {right:.2}, top {top:.2}, bottom {bottom:.2}px"
            );
        }
    }
}

#[test]
fn locating_symbols_does_not_move_the_formula() {
    for (tex, display) in ink_alignment::FORMULAS {
        let (width_plain, width_marked, differing) = ink_alignment::layout_shift(tex, display);
        assert!(
            differing == 0 && (width_plain - width_marked).abs() < 0.01,
            "{tex}: marking symbols changes the layout (width {width_plain} vs {width_marked}, {differing} pixels differ)"
        );
    }
}

#[test]
fn a_symbol_tip_clears_the_formula_it_explains() {
    let mut cx = TestAppContext::single();
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::install(cx, ThemeInputs { appearance: Appearance::Light, ..Default::default() });
    });
    let symbols: Vec<Symbol> = ["m_t", "\\hat m_t", "\\theta_t", "\\epsilon", "\\beta_1"]
        .iter()
        .map(|t| Symbol { tex: (*t).into(), meaning: "model parameters after step t".into() })
        .collect();
    let text = format!("I'll start with the moving averages, then give the update rule. With gradient $g_t$ at step $t$:\n{ADAM}\nHere $m_t$ is a running average of the gradient and more words follow here.");
    duragon_app::verify::bounds::forget();
    let (_, vcx) = cx.add_window_view(move |_, _| Reply { text, symbols });
    vcx.simulate_resize(size(px(700.), px(420.)));
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    let window_bounds = gpui::Bounds::new(gpui::point(px(0.), px(0.)), size(px(700.), px(420.)));
    let formulas = duragon_app::verify::bounds::matching("ink-math:");
    let hits = duragon_app::verify::bounds::matching("ink-symbol:reply-math");
    assert!(!hits.is_empty() && formulas.len() >= 2, "{} symbols, {} formulas painted", hits.len(), formulas.len());
    for (key, hit) in hits {
        vcx.simulate_mouse_move(gpui::point(px(0.), px(0.)), None, gpui::Modifiers::none());
        vcx.executor().advance_clock(Duration::from_millis(400));
        vcx.run_until_parked();
        vcx.simulate_mouse_move(hit.center(), None, gpui::Modifiers::none());
        vcx.executor().advance_clock(Duration::from_millis(400));
        vcx.run_until_parked();
        let tip = vcx.debug_bounds("symbol-tip").unwrap_or_else(|| panic!("{key}: hovering shows the tip"));
        let formula = formulas.iter().find(|(_, f)| f.contains(&hit.center())).map(|(_, f)| *f);
        let formula = formula.unwrap_or_else(|| panic!("{key}: its formula is painted ({formulas:?})"));
        {
            assert!(!tip.intersects(&formula), "{key}: tip {tip:?} covers its formula {formula:?}");
        }
        assert!(
            tip.origin.x >= px(0.) && tip.origin.y >= px(0.) && tip.right() <= window_bounds.right() && tip.bottom() <= window_bounds.bottom(),
            "{key}: tip {tip:?} leaves the window"
        );
    }
}
