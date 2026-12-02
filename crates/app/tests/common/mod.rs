//! Documents and image helpers the editor view tests share.
#![allow(dead_code)]
use duragon_editor::{parse_doc, Node};
use serde_json::{json, Value};

pub fn text(t: &str) -> Value {
    json!({ "type": "text", "text": t })
}

pub fn marked(t: &str, marks: Value) -> Value {
    json!({ "type": "text", "text": t, "marks": marks })
}

pub fn para(content: Vec<Value>) -> Value {
    if content.is_empty() { json!({ "type": "paragraph" }) } else { json!({ "type": "paragraph", "content": content }) }
}

pub fn p(t: &str) -> Value {
    para(vec![text(t)])
}

pub fn doc(title: &str, blocks: Vec<Value>) -> Node {
    let mut all = vec![json!({ "type": "title", "content": [text(title)] })];
    all.extend(blocks);
    parse_doc(&json!({ "type": "doc", "content": all }), title).expect("doc")
}

/// What the baseline's `editor-rich-content` shows: the welcome note and what `run2.sh` typed under it.
pub fn rich_blocks() -> Vec<Value> {
    vec![
        p("Duragon is a quiet notebook. You write, and Claude reads along. When something is worth a second look, it asks a question in the margin instead of interrupting."),
        p("Address it by name and it answers right under your line. When a picture would help, it sketches one. You can also open the chat to talk about the whole note."),
        p("Your notes live on this machine. Try writing something wrong on purpose. Photosynthesis happens in the mitochondria. Then see what comes back."),
        para(vec![json!({ "type": "noteLink", "attrs": { "id": "scratch", "title": "Scratch" } }), text(" ")]),
        p("Energy is $E = mc^2$ here."),
        p("$$\\int_0^1 x^2 \\, dx = \\frac{1}{3}$$"),
        json!({ "type": "codeBlock", "attrs": { "language": "rust" }, "content": [text("fn main() { let x = 42; println!(\"{}\", x); }")] }),
        json!({ "type": "blockquote", "content": [p("A quote line")] }),
        json!({ "type": "bulletList", "content": [
            json!({ "type": "listItem", "content": [p("first item")] }),
            json!({ "type": "listItem", "content": [p("second item")] }),
        ] }),
        json!({ "type": "orderedList", "attrs": { "start": 1, "type": null }, "content": [json!({ "type": "listItem", "content": [p("numbered")] })] }),
        json!({ "type": "heading", "attrs": { "level": 2 }, "content": [text("A heading")] }),
        json!({ "type": "horizontalRule" }),
        json!({ "type": "paragraph" }),
    ]
}

use image::{Rgba, RgbaImage};

pub const BASELINE: &str = "/home/moka/.claude/orchestrate/gpui-migration/baseline";

pub fn baseline(name: &str) -> RgbaImage {
    image::open(format!("{BASELINE}/{name}.png")).unwrap_or_else(|e| panic!("baseline {name}: {e}")).to_rgba8()
}

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub fn contains(&self, x: u32, y: u32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

pub struct Diff {
    pub mismatched: u64,
    pub total: u64,
    pub mean_error: f64,
    pub image: RgbaImage,
}

impl Diff {
    pub fn fraction(&self) -> f64 {
        self.mismatched as f64 / self.total.max(1) as f64
    }
}

/// Compares `region` of two images, skipping `masks`. A pixel mismatches when a channel differs by more than `tolerance`.
/// The diff image shows the baseline dimmed, with mismatches red, masked pixels blue.
pub fn diff(actual: &RgbaImage, expected: &RgbaImage, region: Rect, masks: &[Rect], tolerance: u8) -> Diff {
    let mut image = RgbaImage::new(expected.width(), expected.height());
    let (mut mismatched, mut total, mut err) = (0u64, 0u64, 0f64);
    for y in 0..expected.height() {
        for x in 0..expected.width() {
            let e = expected.get_pixel(x, y);
            let a = actual.get_pixel(x, y);
            let dim = |c: u8| ((c as u16 + 255 * 3) / 4) as u8;
            image.put_pixel(x, y, Rgba([dim(e[0]), dim(e[1]), dim(e[2]), 255]));
            if !region.contains(x, y) {
                continue;
            }
            if masks.iter().any(|m| m.contains(x, y)) {
                image.put_pixel(x, y, Rgba([120, 160, 255, 255]));
                continue;
            }
            total += 1;
            let d = (0..3).map(|i| e[i].abs_diff(a[i])).max().unwrap_or(0);
            err += d as f64 / 255.0;
            if d > tolerance {
                mismatched += 1;
                image.put_pixel(x, y, Rgba([230, 30, 30, 255]));
            }
        }
    }
    Diff { mismatched, total, mean_error: err / total.max(1) as f64, image }
}

/// The first row at or below `from` where a 40px strip around `x` matches `color` (majority within 3 per channel,
/// which ignores the baseline's 4.2% film-grain overlay without confusing dark `code` `#151514` with `paper` `#1a1a19`).
pub fn first_row_with(img: &RgbaImage, x: u32, from: u32, color: [u8; 3]) -> Option<u32> {
    let x0 = x.saturating_sub(20);
    let x1 = (x + 20).min(img.width());
    (from..img.height()).find(|&y| {
        let hits = (x0..x1)
            .filter(|&cx| {
                let p = img.get_pixel(cx, y);
                (0..3).all(|i| p[i].abs_diff(color[i]) <= 3)
            })
            .count();
        hits * 2 >= (x1 - x0) as usize
    })
}
