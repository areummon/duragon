//! Memory curve for AI replies: live heap (counting allocator) and RSS after each phase of rendering and churn.
#![cfg(feature = "test-support")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use duragon_app::editor::math;
use duragon_app::views::ink_text;
use duragon_app::state::{Layer, Modal, Models};
use duragon_app::verify::harness::{launch_with, Fixture, Harness, Root};
use duragon_core::db::NewMessage;
use duragon_core::model::{Author, DrawingState, Symbol, ThreadKind};
use gpui_kit::{px, size};
use serde_json::{json, Value};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size(), Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        LIVE.fetch_add(new, Ordering::Relaxed);
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static A: Counting = Counting;

const THREADS: usize = 12;
const ROUNDS: usize = 6;

fn rss_kb() -> usize {
    let s = std::fs::read_to_string("/proc/self/status").expect("status");
    let line = s.lines().find(|l| l.starts_with("VmRSS:")).expect("VmRSS");
    line.split_whitespace().nth(1).and_then(|v| v.parse().ok()).expect("kb")
}

fn mark(label: &str) {
    println!(
        "MEM {label:<34} heap {:>8.1} MB   math cache {:>6.1} MB   locate cache {:>6.3} MB   rss {:>8.1} MB",
        LIVE.load(Ordering::Relaxed) as f64 / 1e6,
        math::cache_bytes() as f64 / 1e6,
        ink_text::symbol_locate_cache_bytes() as f64 / 1e6,
        rss_kb() as f64 / 1e3
    );
}

fn quote(i: usize) -> String {
    format!("Claim number {i} about how plants turn light into sugar.")
}

fn note_a() -> Value {
    let mut content = vec![json!({ "type": "title", "content": [{ "type": "text", "text": "Alpha" }] })];
    for i in 0..THREADS {
        content.push(json!({ "type": "paragraph", "content": [{ "type": "text", "text": format!("Start. {} End.", quote(i)) }] }));
    }
    json!({ "type": "doc", "content": content })
}

fn note_b() -> Value {
    json!({ "type": "doc", "content": [
        { "type": "title", "content": [{ "type": "text", "text": "Beta" }] },
        { "type": "paragraph", "content": [{ "type": "text", "text": "Nothing here." }] }
    ] })
}

fn reply(i: usize, turn: usize) -> String {
    let k = i * 10 + turn;
    format!(
        "The light reactions turn photons into chemical energy, case {k}. The rate is \
         $v_{{{k}}} = \\alpha_{{{k}}} x + \\beta_{{{k}}}$ and the yield follows from the integral below.\n\n\
         $$\\int_0^{{{k}}} \\frac{{\\alpha_{{{k}}} x^2 + \\beta_{{{k}}}}}{{\\sqrt{{1 + x^{{{k}}}}}}}\\,dx = \\sum_{{n=1}}^{{{k}}} \\frac{{(-1)^n}}{{n^2}} \
         + \\prod_{{j=1}}^{{{k}}} \\left(1 + \\frac{{1}}{{j}}\\right)$$\n\n\
         In code:\n\n```rust\nfn rate(x: f64) -> f64 {{\n    {k}.0 * x + 1.0\n}}\n```\n\n\
         The chloroplast keeps the pigment that catches light and starts the chain of sugar making. \
         Chloroplasts hold the pigment that catches light and starts the whole chain of sugar making."
    )
}

fn seed_threads(h: &Harness, note_id: &str) {
    let db = h.db();
    let symbols = |k: usize| {
        vec![
            Symbol { tex: format!("\\alpha_{{{k}}}"), meaning: "the absorption coefficient".into() },
            Symbol { tex: format!("\\beta_{{{k}}}"), meaning: "the baseline offset".into() },
        ]
    };
    for i in 0..THREADS {
        let t = db.create_thread(note_id, ThreadKind::Question, &quote(i)).expect("thread");
        for turn in 0..2 {
            let k = i * 10 + turn;
            let author = if turn == 0 { Author::Riddled } else { Author::You };
            let text = if turn == 0 { reply(i, turn) } else { "ok and why?".to_string() };
            let sym = if turn == 0 { symbols(k) } else { Vec::new() };
            db.add_message_with(&NewMessage {
                note_id,
                thread_id: Some(&t.id),
                author,
                text: &text,
                drawing: DrawingState::None,
                sources: &[],
                symbols: &sym,
                trimmed: false,
            })
            .expect("message");
        }
    }
}

fn open_note(h: &mut Harness, id: &str) {
    h.cx.update(|cx| Models::cloned(cx).session.update(cx, |s, cx| s.open_note(id.to_string(), cx)));
    h.settle();
    for _ in 0..4 {
        h.draw();
    }
    h.advance(Duration::from_millis(900));
}

fn ids(h: &mut Harness) -> (String, String) {
    let snap = h.snapshot();
    let find = |t: &str| snap.notes.iter().find(|n| n.title == t).map(|n| n.id.clone()).expect("note");
    (find("Alpha"), find("Beta"))
}

fn thread_ids(h: &mut Harness) -> Vec<String> {
    h.cx.update(|cx| Models::get(cx).session.read(cx).scope().unwrap().threads.read(cx).list.iter().map(|t| t.id.clone()).collect())
}

fn churn(h: &mut Harness) {
    for tid in thread_ids(h) {
        h.cx.update_window(h.window, |_, window, cx| {
            let threads = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
            threads.update(cx, |t, cx| t.open_thread_in(Some(tid.clone()), window, cx));
        })
        .expect("open thread");
        h.draw().advance(Duration::from_millis(400));
        h.cx.update_window(h.window, |_, window, cx| {
            Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::ThreadFull(tid.clone())), window, cx));
        })
        .expect("dialog");
        h.draw().advance(Duration::from_millis(400));
        h.keys("escape");
        h.draw().advance(Duration::from_millis(300));
    }
}

#[test]
fn reply_memory_curve() {
    let mut h = launch_with(
        Fixture { notes: vec![("Alpha".into(), note_a()), ("Beta".into(), note_b())], replace_default_note: true, ..Fixture::default() },
        Root::App,
        size(px(1280.), px(860.)),
    );
    let (alpha, beta) = ids(&mut h);
    open_note(&mut h, &beta);
    mark("baseline (Beta open)");
    seed_threads(&h, &alpha);
    open_note(&mut h, &alpha);
    mark("Alpha open, replies rendered");
    for r in 1..=ROUNDS {
        churn(&mut h);
        mark(&format!("churn round {r}"));
    }
    open_note(&mut h, &beta);
    mark("switched away to Beta");
    open_note(&mut h, &alpha);
    mark("back to Alpha");
    open_note(&mut h, &beta);
    mark("away again");
}
