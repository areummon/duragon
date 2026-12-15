//! The README demo GIFs, as frames. Each journey drives the real app headless on a test clock, seeds the model's
//! side (margin questions, inline answers, sketches) straight into state, and writes a PNG every 1/15 s. Nothing
//! here calls a model or opens a window. `docs/demos/render.sh` assembles the frames.
use std::path::{Path, PathBuf};
use std::time::Duration;

use duragon_core::events::CoreEvent;
use duragon_core::model::{AiTask, Appearance, Author, DrawingState, Message, Thread, ThreadKind, ThreadStatus};
use gpui_kit::{px, size, Focusable};
use serde_json::{json, Value};

use super::drive::DriveCommand;
use super::harness::{launch_with, Fixture, Harness, Root};
use crate::state::{CustomizePage, Layer, Models, Modal};
use crate::views::customize::providers::JobKind;

/// The GIF size, and the window the app renders into.
const SIZE: (f32, f32) = (1280., 800.);
/// Device pixels per logical pixel: the GIF is `SIZE * SCALE`, rendered at that scale so text stays hinted.
const SCALE: f32 = 0.8;
/// Frames per second of the output.
const FPS: u64 = 15;
const STEP_MS: u64 = 1000 / FPS;

type Journey = fn(&Path);

pub const JOURNEYS: &[(&str, Journey)] = &[
    ("writing-and-margin", writing_and_margin),
    ("links-and-find", links_and_find),
    ("customize-and-history", customize_and_history),
];

pub fn render(out: &Path, only: Option<&str>) -> anyhow::Result<()> {
    for (name, journey) in JOURNEYS {
        if only.is_some_and(|o| o != *name) {
            continue;
        }
        let dir = out.join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        journey(&dir);
        println!("{name}: {} frames", std::fs::read_dir(&dir)?.count());
    }
    Ok(())
}

struct Rec {
    h: Harness,
    dir: PathBuf,
    n: usize,
}

impl Rec {
    fn new(dir: &Path, fixture: Fixture) -> Self {
        let h = launch_with(fixture, Root::App, size(px(SIZE.0), px(SIZE.1)));
        let mut h = h;
        h.cx.simulate_window_scale_factor_change(h.window, SCALE);
        h.settle();
        Rec { h, dir: dir.to_path_buf(), n: 0 }
    }

    fn path(&self) -> PathBuf {
        self.dir.join(format!("{:05}.png", self.n))
    }

    /// Captures the current frame.
    fn shot(&mut self) {
        let p = self.path();
        self.h.screenshot(&p).expect("screenshot");
        self.n += 1;
    }

    /// Lets `ms` of app time pass, writing one frame per output frame.
    fn run(&mut self, ms: u64) {
        let mut left = ms;
        while left > 0 {
            let d = left.min(STEP_MS);
            self.h.advance(Duration::from_millis(d));
            self.shot();
            left -= d;
        }
    }

    /// Holds the current picture for `ms`: one capture, copied.
    fn hold(&mut self, ms: u64) {
        self.h.advance(Duration::from_millis(STEP_MS));
        self.shot();
        let src = self.dir.join(format!("{:05}.png", self.n - 1));
        for _ in 1..(ms / STEP_MS).max(1) {
            std::fs::copy(&src, self.path()).expect("copy frame");
            self.n += 1;
        }
    }

    /// Types `text` a key at a time, `cps` characters a second.
    fn type_text(&mut self, text: &str, cps: u64) {
        for ch in text.chars() {
            self.h.type_text(&ch.to_string());
            self.run(1000 / cps);
        }
    }

    /// Scrolls the note to `y` over `ms`, easing out.
    fn scroll_to(&mut self, from: f32, y: f32, ms: u64) {
        let frames = (ms / STEP_MS).max(1);
        for i in 1..=frames {
            let t = i as f32 / frames as f32;
            let eased = 1.0 - (1.0 - t).powi(3);
            let at = from + (y - from) * eased;
            self.h.drive(&DriveCommand::Action { name: "scroll_note".into(), data: Some(json!({ "y": at })) });
            self.run(STEP_MS);
        }
    }

    fn keys(&mut self, keys: &str, then_ms: u64) {
        self.h.keys(keys);
        self.run(then_ms);
    }

    /// Puts the caret at the end of the note.
    fn caret_to_end(&mut self) {
        self.h.cx.update_window(self.h.window, |_, window, cx| {
            let Some(editor) = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()) else { return };
            window.focus(&editor.focus_handle(cx), cx);
            editor.update(cx, |ed, cx| {
                let end = duragon_editor::commands::move_doc_edge(ed.state(), true, false).head(&ed.state().doc);
                let mut tr = ed.state().tr(duragon_editor::Origin::Input, ed.now_ms());
                tr.set_selection(duragon_editor::Selection::cursor(end));
                ed.dispatch(tr, cx);
            });
        })
        .expect("caret");
        self.h.settle();
    }

    fn threads<R>(&mut self, f: impl FnOnce(&mut crate::state::threads::Threads, &mut gpui_kit::Context<crate::state::threads::Threads>) -> R) -> Option<R> {
        self.h.cx.update(|cx| {
            let threads = Models::get(cx).session.read(cx).scope().map(|s| s.threads.clone())?;
            Some(threads.update(cx, f))
        })
    }

    fn open_layer(&mut self, layer: Layer) {
        self.h.cx.update_window(self.h.window, |_, window, cx| {
            Models::cloned(cx).layers.update(cx, |l, cx| l.open(layer, window, cx));
        })
        .expect("layer");
    }
}

fn text(s: &str) -> Value {
    json!({ "type": "text", "text": s })
}
fn para(s: &str) -> Value {
    json!({ "type": "paragraph", "content": [text(s)] })
}
fn title(s: &str) -> Value {
    json!({ "type": "title", "content": [text(s)] })
}
fn doc(blocks: Vec<Value>) -> Value {
    json!({ "type": "doc", "content": blocks })
}

fn msg(note_id: &str, thread_id: &str, body: &str, svg: Option<&str>, at: i64) -> Message {
    Message {
        id: format!("{thread_id}-m"),
        note_id: note_id.into(),
        thread_id: Some(thread_id.into()),
        author: Author::Riddled,
        text: body.into(),
        drawing: if svg.is_some() { DrawingState::Done } else { DrawingState::None },
        svg: svg.map(str::to_string),
        sources: Vec::new(),
        symbols: Vec::new(),
        trimmed: false,
        created_at: at,
    }
}

fn thread(note_id: &str, id: &str, kind: ThreadKind, quote: &str, body: &str, svg: Option<&str>, at: i64) -> Thread {
    Thread {
        id: id.into(),
        note_id: note_id.into(),
        kind,
        quote: quote.into(),
        status: ThreadStatus::Open,
        pinned: false,
        created_at: at,
        messages: vec![msg(note_id, id, body, svg, at)],
    }
}

fn open_note_id(h: &mut Harness) -> String {
    h.snapshot().open_note_id.expect("open note")
}

const WRONG_CLAIM: &str = "A segment tree answers a range-sum query in O(n), the same as a plain loop.";
const PROMPT: &str = "Duragon, draw a segment tree for [2, 5, 1, 4]";

fn range_notes() -> Vec<(String, Value)> {
    let scratch = doc(vec![
        title("Binary indexed tree"),
        para("A Fenwick tree keeps prefix sums in one flat array. Each index covers a block of the elements before it, sized by its lowest set bit."),
        para("Updates and prefix queries both walk at most log n indices."),
    ]);
    let main = doc(vec![
        title("Range queries"),
        para("Last week's problem set asked for the sum of any slice of an array, many times over, with point updates in between."),
        para("The naive way is to loop over the slice. That is O(n) per query, which is fine for a few thousand queries and hopeless for a few million."),
        para(WRONG_CLAIM),
        para(""),
    ]);
    vec![("Binary indexed tree".into(), scratch), ("Range queries".into(), main)]
}

fn fixture(notes: Vec<(String, Value)>) -> Fixture {
    Fixture { appearance: Some(Appearance::Light), notes, replace_default_note: true, ..Fixture::default() }
}

/// The three-step segment-tree sketch the model's reply carries.
fn segment_tree_svg() -> String {
    let node = |cx: i32, cy: i32, label: &str, range: &str, leaf: bool| {
        format!(
            r#"<rect x="{}" y="{}" width="46" height="28" rx="7" stroke="var(--ink)" stroke-width="1.4" style="fill:var(--riddle-wash)"/><text x="{cx}" y="{}" font-size="15" text-anchor="middle" fill="var(--ink)" style="font-family:var(--font-sans)">{label}</text><text x="{}" y="{}" font-size="11" text-anchor="{}" fill="var(--graphite)" style="font-family:var(--font-sans)">{range}</text>"#,
            cx - 23,
            cy - 14,
            cy + 5,
            if leaf { cx } else { cx - 30 },
            if leaf { cy + 30 } else { cy + 4 },
            if leaf { "middle" } else { "end" }
        )
    };
    let edge = |x1: i32, y1: i32, x2: i32, y2: i32| format!(r#"<path d="M{x1} {y1} L{x2} {y2}" stroke="var(--ink)" stroke-width="1.3"/>"#);
    let leaves: String = [(70, "2"), (150, "5"), (230, "1"), (310, "4")]
        .iter()
        .enumerate()
        .map(|(i, (x, v))| node(*x, 200, v, &format!("[{i}]"), true))
        .collect();
    let mid = format!(
        "{}{}{}{}{}{}",
        edge(110, 134, 70, 176),
        edge(110, 134, 150, 176),
        edge(270, 134, 230, 176),
        edge(270, 134, 310, 176),
        node(110, 120, "7", "[0..1]", false),
        node(270, 120, "5", "[2..3]", false),
    );
    let root = format!("{}{}{}", edge(190, 64, 110, 106), edge(190, 64, 270, 106), node(190, 50, "12", "[0..3]", false));
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 380 240" style="fill:none;stroke-linecap:round;stroke-linejoin:round"><g data-step="1" data-caption="Each leaf holds one array element">{leaves}</g><g data-step="2" data-caption="Internal nodes store the sum of their two children">{mid}</g><g data-step="3" data-caption="The root holds the sum of the whole array">{root}</g></svg>"#
    )
}

const MARGIN_Q: &str = "Is that right? What does each node store, and how many nodes does one query have to visit?";
const SKETCH_REPLY: &str = "A segment tree stores the sum of a range at each node, so a query only combines a handful of nodes instead of walking the slice. Here is the tree for [2, 5, 1, 4], built from the leaves up.";

fn writing_and_margin(dir: &Path) {
    let mut r = Rec::new(dir, fixture(range_notes()));
    let note = open_note_id(&mut r.h);
    r.h.advance(Duration::from_millis(900));
    r.shot();
    r.hold(900);
    // Thinks with you: the pencil reads the paragraph, then a question arrives in the margin.
    r.threads(|t, cx| t.seed_thinking(AiTask::Read, WRONG_CLAIM.into(), cx));
    r.run(1300);
    r.threads(|t, cx| {
        t.thinking.clear();
        t.apply(CoreEvent::Thread(thread(&note, "q1", ThreadKind::Question, WRONG_CLAIM, MARGIN_Q, None, 1)), cx);
    });
    r.run(1500);
    r.hold(1000);
    // Address it by name.
    r.caret_to_end();
    r.run(300);
    r.type_text(PROMPT, 28);
    r.hold(500);
    r.threads(|t, cx| t.seed_thinking(AiTask::Answer, PROMPT.into(), cx));
    r.run(1400);
    let svg = segment_tree_svg();
    r.threads(|t, cx| {
        t.apply(CoreEvent::Thread(thread(&note, "a1", ThreadKind::Reply, PROMPT, SKETCH_REPLY, Some(&svg), 2)), cx);
    });
    r.run(500);
    r.scroll_to(0.0, 120.0, 700);
    r.run(3200);
    r.hold(1500);
}

fn note_id(h: &mut Harness, title: &str) -> String {
    h.snapshot().notes.iter().find(|n| n.title == title).map(|n| n.id.clone()).expect("note")
}

fn link_notes() -> Vec<(String, Value)> {
    let other = doc(vec![
        title("Binary indexed tree"),
        para("A Fenwick tree keeps prefix sums in one flat array. Each index covers a block of the elements before it, sized by its lowest set bit."),
        para("Updates and prefix queries both walk at most log n indices, and the whole tree fits in n + 1 integers."),
    ]);
    let main = doc(vec![
        title("Range queries"),
        para("The problem set asked for the sum of any slice of an array, many times over, with point updates in between."),
        para("A segment tree stores the sum of a range at each node. A query combines at most two nodes per level, so it costs O(log n), and an update rewrites one root-to-leaf path."),
        para("The tree is easy to extend: swap the sum for a minimum or a maximum and nothing else changes."),
        para(""),
    ]);
    vec![("Binary indexed tree".into(), other), ("Range queries".into(), main)]
}

fn open(r: &mut Rec, id: &str) {
    r.h.drive(&DriveCommand::Action { name: "open_note".into(), data: Some(json!({ "id": id })) });
    r.run(600);
}

fn links_and_find(dir: &Path) {
    let mut r = Rec::new(dir, fixture(link_notes()));
    let main = note_id(&mut r.h, "Range queries");
    let other = note_id(&mut r.h, "Binary indexed tree");
    r.h.advance(Duration::from_millis(900));
    r.shot();
    r.hold(700);
    // Link to another note with [[.
    r.caret_to_end();
    r.run(300);
    r.type_text("A lighter option is the ", 14);
    r.type_text("[[", 6);
    r.run(500);
    r.type_text("bin", 5);
    r.run(700);
    r.keys("enter", 500);
    r.hold(900);
    // Follow it; the other note lists where it is mentioned.
    r.h.advance(Duration::from_millis(2500));
    open(&mut r, &other);
    r.hold(2200);
    open(&mut r, &main);
    r.hold(700);
    // Find in the note.
    r.keys("ctrl-f", 400);
    r.type_text("tree", 5);
    r.hold(900);
    r.keys("enter", 400);
    r.hold(600);
    r.keys("enter", 400);
    r.hold(600);
    r.keys("escape", 500);
    r.hold(600);
}

/// An earlier draft of "Range queries" for the history list.
fn draft(body: &[&str]) -> (Value, String) {
    let mut blocks = vec![title("Range queries")];
    blocks.extend(body.iter().map(|b| para(b)));
    let plain = std::iter::once("Range queries").chain(body.iter().copied()).collect::<Vec<_>>().join("\n");
    (doc(blocks), plain)
}

fn customize_and_history(dir: &Path) {
    let mut r = Rec::new(dir, fixture(link_notes()));
    let note = note_id(&mut r.h, "Range queries");
    let hour = 3_600_000;
    let now = crate::views::time_fmt::now_ms();
    for (ago, body) in [
        (50 * hour, vec!["Sum of a slice, many times, with updates in between."]),
        (27 * hour, vec!["Sum of a slice, many times, with updates in between.", "Looping over the slice is O(n) per query."]),
        (5 * hour, vec!["The problem set asked for the sum of any slice of an array, many times over, with point updates in between.", "A segment tree stores the sum of a range at each node."]),
    ] {
        let (d, plain) = draft(&body);
        r.h.db().maybe_snapshot(&note, "Range queries", &d.to_string(), &plain, now - ago).expect("revision");
    }
    r.h.advance(Duration::from_millis(900));
    r.shot();
    r.hold(700);
    // History: look at an earlier draft, then restore it.
    r.open_layer(Layer::Modal(Modal::History));
    r.run(700);
    r.hold(1200);
    let ws = r.h.workspace.clone().expect("workspace");
    let older = r.h.db().list_revisions(&note).expect("revisions")[1].id.clone();
    r.h.cx.update(|cx| ws.read(cx).history.clone().update(cx, |d, cx| d.select(older, cx)));
    r.run(400);
    r.hold(1500);
    r.h.cx.update_window(r.h.window, |_, window, cx| {
        ws.read(cx).history.clone().update(cx, |d, cx| d.restore_selected(window, cx));
    })
    .expect("restore");
    r.run(900);
    r.hold(1200);
    r.h.cx.update(|cx| Models::cloned(cx).toasts.update(cx, |t, cx| t.hide(cx)));
    r.run(400);
    r.keys("escape", 500);
    r.hold(800);
    // Settings from the sidebar.
    r.h.cx.update_window(r.h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("sidebar");
    r.run(900);
    r.hold(500);
    r.h.cx.update_window(r.h.window, |_, window, cx| {
        let sb = ws.read(cx).sidebar.clone();
        sb.update(cx, |sb, cx| sb.open_settings_menu(true, window, cx));
    })
    .expect("settings menu");
    r.run(500);
    r.hold(1100);
    r.keys("escape", 400);
    r.open_layer(Layer::Modal(Modal::Customize(CustomizePage::Providers)));
    r.run(700);
    r.hold(1200);
    r.h.cx.update_window(r.h.window, |_, window, cx| {
        let cust = ws.read(cx).customize.clone();
        cust.update(cx, |c, cx| c.open_model_picker(JobKind::Read, window, cx));
    })
    .expect("model picker");
    r.run(600);
    r.hold(1800);
    r.keys("escape", 400);
    r.open_layer(Layer::Modal(Modal::Customize(CustomizePage::Keyboard)));
    r.run(600);
    r.hold(1200);
    r.h.cx.update(|cx| Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.vim_mode = true, cx)));
    r.run(600);
    r.hold(2000);
}
