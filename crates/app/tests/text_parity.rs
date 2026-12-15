//! G2: gpui lays text out the way WebKitGTK does for Duragon's text.
//!
//! `text_parity/webkit.json` holds what WebKitGTK 2.54 measured on the same paragraphs: 16px Alegreya (the bundled `alegreya-400-normal.ttf`) at
//! -0.004em in a 690px column, `white-space: pre-wrap`, line-height 1.8, and a 13.5px code block at line-height 1.6. `text_parity/README.md`
//! says how to regenerate it. These tests lay out the same paragraphs through gpui's own `StyledText` and compare.
//! `gpui_wraps_equal_webkit_on_the_corpus` prints the per-paragraph table (run with `--nocapture`).
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use duragon_app::fonts;
use gpui::{
    black, div, point, px, relative, size, AppContext as _, Bounds, Context, HeadlessAppContext, IntoElement,
    ParentElement as _, Render, Styled as _, StyledText, TextLayout, TextRun, Window, WindowBounds, WindowOptions,
};
use gpui_wgpu::CosmicTextSystem;
use serde_json::Value;

const COLUMN: f32 = 690.0;
const BODY: f32 = 16.0;
const LETTER_SPACING_EM: f32 = -0.004;

fn headless() -> HeadlessAppContext {
    let text = Arc::new(CosmicTextSystem::new(fonts::SANS));
    let mut cx = HeadlessAppContext::with_platform(text, Arc::new(()), gpui_platform::current_headless_renderer);
    cx.update(|cx| fonts::register(cx).expect("fonts"));
    cx
}

/// One text element per entry, in a column. The layouts are read back after the frame.
struct Column {
    width: f32,
    entries: Vec<Entry>,
    layouts: Rc<RefCell<Vec<TextLayout>>>,
}

#[derive(Clone)]
struct Entry {
    text: String,
    font_size: f32,
    line_height: f32,
    letter_spacing_em: f32,
    mono: bool,
}

impl Render for Column {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut layouts = self.layouts.borrow_mut();
        layouts.clear();
        div().w(px(self.width)).flex().flex_col().children(self.entries.iter().map(|e| {
            let text = StyledText::new(e.text.clone());
            layouts.push(text.layout().clone());
            div()
                .font_family(if e.mono { fonts::MONO } else { fonts::SANS })
                .text_size(px(e.font_size))
                .line_height(relative(e.line_height))
                .letter_spacing(relative(e.letter_spacing_em))
                .child(text)
        }))
    }
}

fn layout_column(width: f32, entries: Vec<Entry>) -> Vec<TextLayout> {
    let mut cx = headless();
    let layouts = Rc::new(RefCell::new(Vec::new()));
    let handle = {
        let layouts = layouts.clone();
        let entries = entries.clone();
        cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(width + 20.), px(300.)),
                    ))),
                    ..Default::default()
                },
                |_window, cx| cx.new(|_| Column { width, entries, layouts }),
            )
            .expect("open window")
        })
    };
    cx.run_until_parked();
    let _ = cx.update_window(handle.into(), |_, window, cx| window.draw(cx)).expect("draw");
    let out = layouts.borrow().clone();
    // Keep the context alive until the layouts have been read.
    drop(cx);
    out
}

fn body(text: &str) -> Entry {
    Entry { text: text.into(), font_size: BODY, line_height: 1.8, letter_spacing_em: LETTER_SPACING_EM, mono: false }
}

/// UTF-16 offsets (JavaScript string indices) of the first character of every wrapped line after the first.
fn wrap_points(layout: &TextLayout) -> Vec<usize> {
    let text = layout.text();
    let wrapped = layout.wrapped_text();
    let mut points = Vec::new();
    let (mut utf16, mut original) = (0usize, text.chars());
    for w in wrapped.chars() {
        if w == '\n' && original.clone().next() != Some('\n') {
            points.push(utf16);
            continue;
        }
        let o = original.next().expect("wrapped text longer than the text");
        utf16 += o.len_utf16();
    }
    points
}

/// Top of each wrapped line, relative to the top of the element, in pixels.
fn line_tops(layout: &TextLayout) -> Vec<f32> {
    let text = layout.text();
    let origin = layout.bounds().origin.y;
    let mut tops: Vec<f32> = Vec::new();
    let mut ix = 0;
    for c in text.chars() {
        if let Some(p) = layout.position_for_index(ix) {
            let y = f32::from(p.y - origin);
            if tops.last().is_none_or(|last| y > *last + 1.0) {
                tops.push(y);
            }
        }
        ix += c.len_utf8();
    }
    tops
}

fn webkit() -> Value {
    serde_json::from_str(include_str!("text_parity/webkit.json")).expect("webkit.json")
}

fn f32s(v: &Value) -> Vec<f32> {
    v.as_array().expect("array").iter().map(|x| x.as_f64().expect("number") as f32).collect()
}

fn usizes(v: &Value) -> Vec<usize> {
    v.as_array().expect("array").iter().map(|x| x.as_u64().expect("number") as usize).collect()
}

#[test]
fn gpui_wraps_equal_webkit_on_the_corpus() {
    let wk = webkit();
    let paras = wk["paragraphs"].as_array().expect("paragraphs");
    let layouts = layout_column(COLUMN, paras.iter().map(|p| body(p["t"].as_str().unwrap())).collect());
    assert_eq!(layouts.len(), paras.len());

    println!("{:<7} {:>3} {:>5}  {:<28} {:<28} result", "set", "n", "lines", "webkit wraps", "gpui wraps");
    let mut differ = Vec::new();
    for (i, (p, layout)) in paras.iter().zip(&layouts).enumerate() {
        let want = usizes(&p["breaks"]);
        let got = wrap_points(layout);
        let ok = want == got;
        println!(
            "{:<7} {:>3} {:>5}  {:<28} {:<28} {}",
            p["set"].as_str().unwrap(),
            i,
            want.len() + 1,
            format!("{want:?}"),
            format!("{got:?}"),
            if ok { "same" } else { "DIFFERENT" }
        );
        if !ok {
            differ.push(i);
        }
    }
    println!("{} of {} paragraphs wrap differently", differ.len(), paras.len());
    assert!(differ.is_empty(), "paragraphs that wrap differently from WebKit: {differ:?}");
}

#[test]
fn body_line_tops_equal_webkit() {
    let wk = webkit();
    let paras = wk["paragraphs"].as_array().expect("paragraphs");
    let layouts = layout_column(COLUMN, paras.iter().map(|p| body(p["t"].as_str().unwrap())).collect());
    let mut worst = 0.0f32;
    for (p, layout) in paras.iter().zip(&layouts) {
        let tops = line_tops(layout);
        let want = f32s(&p["tops"]);
        assert_eq!(tops.len(), want.len(), "line count of {:?}", p["t"]);
        // WebKit's tops are glyph-box tops with the same half-leading in every line, so compare the steps.
        for (k, (got, want_top)) in tops.iter().zip(&want).enumerate() {
            let got_step = got - tops[0];
            let want_step = want_top - want[0];
            worst = worst.max((got_step - want_step).abs());
            assert!((got_step - want_step).abs() < 0.05, "line {k} of {:?}: gpui {got_step} webkit {want_step}", p["t"]);
        }
        let h = f32::from(layout.bounds().size.height);
        let want_h = p["height"].as_f64().unwrap() as f32;
        // gpui no longer ceils measured boxes, so heights agree to a fraction of a pixel.
        assert!((h - want_h).abs() <= 1.0, "height of {:?}: gpui {h} webkit {want_h}", p["t"]);
    }
    println!("body line tops: worst difference from WebKit {worst:.4}px over {} paragraphs", paras.len());
}

#[test]
fn code_line_tops_equal_webkit() {
    let wk = webkit();
    let code = &wk["code"];
    let lines = code["lines"].as_u64().unwrap() as usize;
    let text = (0..lines)
        .map(|i| format!("    for (int i{i} = 0; i{i} < n; i{i}++) {{ sum += seq[i{i}]; }}"))
        .collect::<Vec<_>>()
        .join("\n");
    let entry = Entry { text, font_size: 13.5, line_height: 1.6, letter_spacing_em: 0.0, mono: true };
    let layouts = layout_column(2000.0, vec![entry]);
    let tops = line_tops(&layouts[0]);
    let want = f32s(&code["lineTops"]);
    assert_eq!(tops.len(), want.len());
    let mut worst = 0.0f32;
    for (got, want_top) in tops.iter().zip(&want) {
        worst = worst.max(((got - tops[0]) - (want_top - want[0])).abs());
    }
    let h = f32::from(layouts[0].bounds().size.height);
    let want_h = code["height"].as_f64().unwrap() as f32;
    println!(
        "code block: {lines} lines, gpui step {:.4}px, webkit step {:.4}px; height gpui {h:.3} webkit {want_h:.3}; worst top difference {worst:.4}px",
        tops[1] - tops[0],
        want[1] - want[0]
    );
    // WebKit floors line height to 1/64px (21.59375), so tops drift by up to lines/64.
    assert!(worst < lines as f32 / 64.0, "worst code line top difference {worst}");
    assert!((h - want_h).abs() <= 1.0, "code height gpui {h} webkit {want_h}");
}

fn run(len: usize) -> TextRun {
    TextRun {
        len,
        font: gpui::font(fonts::SANS),
        color: black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

#[test]
fn letter_spacing_follows_every_character_including_the_last() {
    let mut cx = headless();
    cx.update(|cx| {
        let ts = gpui::WindowTextSystem::new(cx.text_system().clone());
        let text = "Hamburgefonstiv";
        let plain = ts.shape_line(text.into(), px(16.), &[run(text.len())], None);
        let spaced = ts.shape_line_spaced(text.into(), px(16.), &[run(text.len())], None, px(2.));
        let n = text.chars().count() as f32;
        assert!((f32::from(spaced.width - plain.width) - 2.0 * n).abs() < 0.001, "width grows by n * spacing");
        for i in 0..text.len() {
            let dx = f32::from(spaced.x_for_index(i) - plain.x_for_index(i));
            assert!((dx - 2.0 * i as f32).abs() < 0.001, "x_for_index({i}) shifts by i * spacing, got {dx}");
        }
        assert!((f32::from(spaced.x_for_index(text.len())) - f32::from(spaced.width)).abs() < 0.001);
        let mid = f32::from(plain.x_for_index(5)) + 5.0 * 2.0 + 0.5;
        assert_eq!(spaced.index_for_x(px(mid)), Some(5), "index_for_x agrees with x_for_index");
    });
}

#[test]
fn negative_letter_spacing_narrows_the_line() {
    let mut cx = headless();
    cx.update(|cx| {
        let ts = gpui::WindowTextSystem::new(cx.text_system().clone());
        let text = "Hamburgefonstiv";
        let plain = ts.shape_line(text.into(), px(16.), &[run(text.len())], None);
        let tight = ts.shape_line_spaced(text.into(), px(16.), &[run(text.len())], None, px(16.0 * -0.004));
        let want = f32::from(plain.width) - 0.064 * text.chars().count() as f32;
        assert!((f32::from(tight.width) - want).abs() < 0.001, "{} vs {want}", f32::from(tight.width));
    });
}

#[test]
fn letter_spacing_counts_in_wrapping() {
    let mut cx = headless();
    cx.update(|cx| {
        let ts = gpui::WindowTextSystem::new(cx.text_system().clone());
        let text = "aaaa bbbb cccc";
        let width = ts.shape_line(text.into(), px(16.), &[run(text.len())], None).width;
        let lines = |spacing: f32| {
            ts.shape_text_spaced(text.into(), px(16.), &[run(text.len())], Some(width + px(1.)), None, px(spacing))
                .expect("shape")[0]
                .wrap_boundaries
                .len()
        };
        assert_eq!(lines(0.0), 0, "fits without spacing");
        assert!(lines(1.0) >= 1, "spacing widens the line past the wrap width");
    });
}

fn break_after(text: &str, prefix: &str) -> Vec<usize> {
    let mut cx = headless();
    cx.update(|cx| {
        let ts = gpui::WindowTextSystem::new(cx.text_system().clone());
        let width = ts.shape_line(prefix.to_string().into(), px(16.), &[run(prefix.len())], None).width;
        let lines = ts
            .shape_text(text.to_string().into(), px(16.), &[run(text.len())], Some(width + px(0.5)), None)
            .expect("shape");
        let layout = &lines[0];
        layout.wrap_boundaries.iter().map(|b| layout.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix].index).collect()
    })
}

#[test]
fn lines_break_where_webkit_breaks_latin_text() {
    // WebKit breaks after `-` (and before a digit after a letter), never after `/`.
    assert_eq!(break_after("aaa foo/bar", "aaa foo/b"), vec![4], "no break after '/'");
    assert_eq!(break_after("aaa sand-1000", "aaa sand-1"), vec![9], "break after '-' before a digit");
    assert_eq!(break_after("aaa foo-bar", "aaa foo-b"), vec![8], "break after '-'");
    assert_eq!(break_after("aaa x = -1 ok", "aaa x = -"), vec![8], "no break between a minus and its digit");
}

#[test]
fn cjk_and_emoji_still_wrap() {
    let mut cx = headless();
    cx.update(|cx| {
        let ts = gpui::WindowTextSystem::new(cx.text_system().clone());
        let text = "你好你好你好你好你好你好";
        let width = ts.shape_line("你好你好你好".into(), px(16.), &[run("你好你好你好".len())], None).width;
        let lines = ts.shape_text(text.into(), px(16.), &[run(text.len())], Some(width + px(0.5)), None).expect("shape");
        assert_eq!(lines[0].wrap_boundaries.len(), 1, "CJK breaks between ideographs");
        let text = "😀😀😀😀😀😀😀😀";
        let width = ts.shape_line("😀😀😀😀".into(), px(16.), &[run("😀😀😀😀".len())], None).width;
        let lines = ts.shape_text(text.into(), px(16.), &[run(text.len())], Some(width + px(0.5)), None).expect("shape");
        assert_eq!(lines[0].wrap_boundaries.len(), 1, "emoji sequences break at an emoji boundary");
    });
}

#[test]
fn row_starts_map_back_to_their_own_row_at_fractional_line_heights() {
    let mut cx = headless();
    cx.update(|cx| {
        let ts = gpui::WindowTextSystem::new(cx.text_system().clone());
        let text = "word ".repeat(400);
        let shaped = ts
            .shape_text(text.clone().into(), px(16.), &[run(text.len())], Some(px(200.)), None)
            .expect("shape");
        let line = &shaped[0];
        let mut starts = vec![0usize];
        starts.extend(line.wrap_boundaries.iter().map(|b| line.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix].index));
        assert!(starts.len() >= 80, "need 80 rows, got {}", starts.len());
        for line_height in [21.6f32, 28.8, 21.59375, 28.796875, 22.0, 29.0] {
            let wrong: Vec<usize> = starts
                .iter()
                .enumerate()
                .filter(|(_, &ix)| {
                    let pos = line.position_for_index(ix, px(line_height)).expect("position");
                    line.closest_index_for_position(pos, px(line_height)).unwrap_or_else(|e| e) != ix
                })
                .map(|(row, _)| row)
                .collect();
            assert!(wrong.is_empty(), "line height {line_height}: row starts {wrong:?} map back to another row");
        }
    });
}
