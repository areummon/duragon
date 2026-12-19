//! Repeatable release-mode performance & memory benchmark harness for Duragon.
//!
//! Run with:
//!   nix develop --command cargo run --release -p duragon-app --features test-support --example perf_bench -- [--suite all|editor|core|app] [--json /tmp/out.json] [--sensitivity]
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::hint::black_box;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use duragon_app::editor::math;
use duragon_app::state::Models;
use duragon_app::verify::drive::DriveCommand;
use duragon_app::verify::harness::{launch_with, Fixture, Harness, Root};
use duragon_app::views::ink_text;
use duragon_core::ai::svg;
use duragon_core::db::{Db, NewMessage};
use duragon_core::doc;
use duragon_core::export::export_notebook_markdown;
use duragon_core::model::{Author, DeleteMode, DrawingState, NoteId, Symbol, ThreadKind, ThreadStatus};
use duragon_core::trash::{OsTrash, Trash};
use duragon_editor::anchors::{AnchorKind, AnchorRequest, Anchors};
use duragon_editor::changes::{ChangeWatch, MindNames};
use duragon_editor::commands::{self, Key};
use duragon_editor::decorations::{DecoInputs, Decorations};
use duragon_editor::find::FindState;
use duragon_editor::input_rules;
use duragon_editor::menus::InlineMenus;
use duragon_editor::vim::{NoVisualLines, Vim, VimEnv, VimKey, VimMode, VimOutcome};
use duragon_editor::state::near_at;
use duragon_editor::{parse_doc, to_saved_json, EditorState, Origin, Pos};
use gpui_kit::{px, size};
use serde::Serialize;
use serde_json::{json, Value};

struct CountingAlloc;

static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);
static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_LIVE: AtomicUsize = AtomicUsize::new(0);

#[inline]
fn record_peak(live: usize) {
    let mut cur = PEAK_LIVE.load(Ordering::Relaxed);
    while live > cur {
        match PEAK_LIVE.compare_exchange_weak(cur, live, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(actual) => cur = actual,
        }
    }
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let sz = layout.size();
        ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        ALLOC_BYTES.fetch_add(sz, Ordering::Relaxed);
        let live = LIVE_BYTES.fetch_add(sz, Ordering::Relaxed) + sz;
        record_peak(live);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        ALLOC_BYTES.fetch_add(new_size, Ordering::Relaxed);
        let old = layout.size();
        if new_size >= old {
            let live = LIVE_BYTES.fetch_add(new_size - old, Ordering::Relaxed) + (new_size - old);
            record_peak(live);
        } else {
            LIVE_BYTES.fetch_sub(old - new_size, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[derive(Clone, Copy)]
struct MemSnap {
    allocs: usize,
    bytes: usize,
    live: usize,
}

impl MemSnap {
    fn now() -> Self {
        let live = LIVE_BYTES.load(Ordering::Relaxed);
        PEAK_LIVE.store(live, Ordering::Relaxed);
        Self {
            allocs: ALLOC_COUNT.load(Ordering::Relaxed),
            bytes: ALLOC_BYTES.load(Ordering::Relaxed),
            live,
        }
    }
}

fn rss_kb() -> usize {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize)]
struct BenchResult {
    name: String,
    runs: usize,
    median_us: f64,
    min_us: f64,
    max_us: f64,
    allocs: usize,
    alloc_bytes: usize,
    peak_live_delta_bytes: usize,
    live_bytes_after: usize,
    rss_kb: usize,
    work_count: usize,
    errors: usize,
}

fn run_bench<F>(name: &str, warmup: usize, runs: usize, mut f: F) -> BenchResult
where
    F: FnMut() -> (usize, usize),
{
    for _ in 0..warmup {
        let _ = black_box(f());
    }
    let mut times_us = Vec::with_capacity(runs);
    let mut allocs_v = Vec::with_capacity(runs);
    let mut bytes_v = Vec::with_capacity(runs);
    let mut peak_v = Vec::with_capacity(runs);
    let mut total_work = 0usize;
    let mut total_errors = 0usize;

    for _ in 0..runs {
        let before = MemSnap::now();
        let t0 = Instant::now();
        let (work, errs) = f();
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        let peak = PEAK_LIVE.load(Ordering::Relaxed);
        let after_allocs = ALLOC_COUNT.load(Ordering::Relaxed);
        let after_bytes = ALLOC_BYTES.load(Ordering::Relaxed);

        times_us.push(dt);
        allocs_v.push(after_allocs.saturating_sub(before.allocs));
        bytes_v.push(after_bytes.saturating_sub(before.bytes));
        peak_v.push(peak.saturating_sub(before.live));
        total_work += work;
        total_errors += errs;
    }

    times_us.sort_by(|a, b| a.partial_cmp(b).unwrap());
    allocs_v.sort_unstable();
    bytes_v.sort_unstable();
    peak_v.sort_unstable();

    let mid = runs / 2;
    let res = BenchResult {
        name: name.to_string(),
        runs,
        median_us: times_us[mid],
        min_us: times_us[0],
        max_us: times_us[runs - 1],
        allocs: allocs_v[mid],
        alloc_bytes: bytes_v[mid],
        peak_live_delta_bytes: peak_v[mid],
        live_bytes_after: LIVE_BYTES.load(Ordering::Relaxed),
        rss_kb: rss_kb(),
        work_count: total_work / runs.max(1),
        errors: total_errors,
    };
    println!(
        "{:<28} med {:>9.1} us (min {:>8.1}, max {:>8.1}) | allocs {:>7} ({:>7.1} KB) | peak+{:>6.1} KB | work {:>5} err {}",
        res.name,
        res.median_us,
        res.min_us,
        res.max_us,
        res.allocs,
        res.alloc_bytes as f64 / 1024.0,
        res.peak_live_delta_bytes as f64 / 1024.0,
        res.work_count,
        res.errors,
    );
    assert_eq!(res.errors, 0, "benchmark {} recorded {} errors", res.name, res.errors);
    assert!(res.work_count > 0, "benchmark {} did zero work", res.name);
    res
}

fn make_doc_json(blocks: usize, title: &str, with_links: bool) -> Value {
    let words = "The light reactions convert photons into chemical energy inside chloroplasts across membranes. ";
    let mut content = Vec::with_capacity(blocks + 1);
    content.push(json!({ "type": "title", "content": [{ "type": "text", "text": title }] }));
    for i in 0..blocks {
        match i % 25 {
            0 => content.push(json!({
                "type": "heading",
                "attrs": { "level": 2 },
                "content": [{ "type": "text", "text": format!("Section {i} Overview") }]
            })),
            7 => content.push(json!({
                "type": "bulletList",
                "content": [{
                    "type": "listItem",
                    "content": [{
                        "type": "paragraph",
                        "content": [{ "type": "text", "text": format!("List item {i} discussing photosynthetic pathways.") }]
                    }]
                }]
            })),
            13 if with_links => content.push(json!({
                "type": "paragraph",
                "content": [
                    { "type": "text", "text": format!("See related note {i} ") },
                    { "type": "noteLink", "attrs": { "id": format!("00000000-0000-4000-8000-{:012}", i % 5 + 1), "title": format!("Ref {i}") } },
                    { "type": "text", "text": " for details." }
                ]
            })),
            _ => content.push(json!({
                "type": "paragraph",
                "content": [
                    { "type": "text", "text": format!("Block {i}. ") },
                    { "type": "text", "marks": [{ "type": "bold" }], "text": "Key point" },
                    { "type": "text", "text": format!(": {words}Paragraph index {i}.") }
                ]
            })),
        }
    }
    json!({ "type": "doc", "content": content })
}

fn seed_editor_with_history(blocks: usize, history_events: usize) -> (EditorState, Vec<AnchorRequest>, Anchors) {
    let doc_json = make_doc_json(blocks, "Bench Note", true);
    let doc = parse_doc(&doc_json, "Bench Note").expect("parse_doc");
    let mut state = EditorState::new(doc);
    // Move cursor to middle of block 2 and build realistic undo history.
    let target_pos = state.doc.content_size() / 2;
    let mut tr = state.tr(Origin::Command, 0);
    tr.set_selection(near_at(&state.doc, Pos::new(target_pos), 1));
    state = state.apply(tr).state;
    for i in 0..history_events {
        let t = (i as u64 + 1) * 1000;
        let ch = if i % 2 == 0 { "a" } else { "b" };
        if let Some(tr) = input_rules::on_text(&state, ch, None, t) {
            state = state.apply(tr).state;
        }
    }
    let mut requests = Vec::new();
    for k in 0..6 {
        let b = (k * (blocks / 7).max(1)).min(blocks.saturating_sub(1));
        let quote = if b.is_multiple_of(25) {
            format!("Section {b} Overview")
        } else {
            format!("Block {b}. Key point")
        };
        requests.push(AnchorRequest {
            thread: Arc::from(format!("t-{k}")),
            kind: AnchorKind::Question,
            quote: Arc::from(quote),
            context: Arc::from(""),
            status: duragon_editor::anchors::AnchorStatus::Open,
        });
    }
    // 2 lost quotes (edited away) — realistic case that stresses anchor re-location.
    for k in 6..8 {
        requests.push(AnchorRequest {
            thread: Arc::from(format!("t-lost-{k}")),
            kind: AnchorKind::Question,
            quote: Arc::from(format!("A removed sentence number {k} that no longer exists in the note.")),
            context: Arc::from(""),
            status: duragon_editor::anchors::AnchorStatus::Open,
        });
    }
    let mut anchors = Anchors::default();
    anchors.sync(&state.doc, &requests);
    (state, requests, anchors)
}

fn bench_editor_suite(results: &mut Vec<BenchResult>, blocks: usize, suffix: &str) {
    let (base_state, requests, base_anchors) = seed_editor_with_history(blocks, 80);

    // 1. Typing keystrokes (on_text + apply + Anchors::update + Decorations + InlineMenus + ChangeWatch)
    results.push(run_bench(&format!("editor_typing_{suffix}"), 1, 7, || {
        let mut state = base_state.clone();
        let mut anchors = base_anchors.clone();
        let mut menus = InlineMenus::default();
        let mut watch = ChangeWatch::new(&state);
        let find = FindState::default();
        let empty_counts = HashMap::new();
        let minds = MindNames::new("Duragon");
        let mut work = 0usize;
        let mut errs = 0usize;
        for i in 0..100u64 {
            let t = 100_000 + i * 50;
            let ch = match i % 5 {
                0 => "h",
                1 => "e",
                2 => "l",
                3 => "l",
                _ => "o",
            };
            if let Some(tr) = input_rules::on_text(&state, ch, None, t) {
                let applied = state.apply(tr);
                state = applied.state.clone();
                anchors.update(&requests, &applied);
                let _ = black_box(menus.current(&state, true));
                let _ = black_box(watch.on_edit(&state, &minds, false, &empty_counts));
                let decos = Decorations::compute(&DecoInputs {
                    state: &state,
                    find: &find,
                    threads: &requests,
                    anchors: &anchors,
                    open_thread: None,
                    hover_thread: None,
                    fresh_threads: &[],
                    reading_targets: &[],
                    marks_mode: false,
                    just_my_words: false,
                    sel_pin: None,
                });
                work += decos.inline.len().max(1);
            } else {
                errs += 1;
            }
        }
        (work, errs)
    }));

    // 2. Backspace keystrokes
    results.push(run_bench(&format!("editor_backspace_{suffix}"), 1, 7, || {
        let mut state = base_state.clone();
        // Insert 120 chars first so we can backspace 100 times mid-word.
        for i in 0..120u64 {
            if let Some(tr) = commands::insert_text(&state, "x", 200_000 + i).tr {
                state = state.apply(tr).state;
            }
        }
        let mut work = 0usize;
        let mut errs = 0usize;
        for i in 0..100u64 {
            let out = commands::key(&state, Key::Backspace, 300_000 + i * 50);
            if let Some(tr) = out.tr {
                state = state.apply(tr).state;
                work += 1;
            } else {
                errs += 1;
            }
        }
        (work, errs)
    }));

    // 3. Cursor & Vim navigation
    results.push(run_bench(&format!("editor_vim_nav_{suffix}"), 1, 7, || {
        let mut state = base_state.clone();
        let mut vim = Vim::new();
        vim.reset(VimMode::Normal);
        let keys = ["h", "h", "l", "l", "j", "j", "k", "w", "b", "^"];
        let mut work = 0usize;
        for i in 0..200usize {
            let k = VimKey::plain(keys[i % keys.len()]);
            let env = VimEnv::new(400_000 + i as u64, &NoVisualLines);
            match vim.key(&k, &state, &env) {
                VimOutcome::Edit { tr, .. } => {
                    state = state.apply(*tr).state;
                    work += 1;
                }
                VimOutcome::Handled => work += 1,
                _ => {}
            }
        }
        // Also cross-block step_char_pos
        let mut pos = state.selection.head(&state.doc);
        for i in 0..50 {
            pos = commands::step_char_pos(&state.doc, pos, if i % 2 == 0 { 1 } else { -1 });
            work += 1;
        }
        black_box(pos);
        (work, 0)
    }));

    // 4. Find open + query + 50 steps
    results.push(run_bench(&format!("editor_find_step_{suffix}"), 1, 7, || {
        let mut find = FindState::default();
        find.open(&base_state);
        find.set_query("Section", &base_state);
        let mut work = 0usize;
        let mut errs = 0usize;
        for _ in 0..50 {
            if find.step(true, &base_state).is_some() {
                work += 1;
            } else {
                errs += 1;
            }
        }
        (work, errs)
    }));

    // 5. to_saved_json + serde_json::to_string
    results.push(run_bench(&format!("editor_saved_json_{suffix}"), 1, 7, || {
        let saved = to_saved_json(&base_state.doc);
        let s = serde_json::to_string(&saved).expect("json");
        black_box(&s);
        (s.len(), 0)
    }));
}

fn sample_svg() -> String {
    let mut s = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 360" width="640" height="360">
<rect x="0" y="0" width="640" height="360" fill="var(--bg)" stroke="var(--ink)" stroke-width="1.5"/>"#,
    );
    for i in 0..60 {
        s.push_str(&format!(
            r#"<g data-step="{}" data-caption="Step {} details"><path d="M {} {} L {} {} Q {} {} {} {}" fill="none" stroke="var(--accent)" stroke-width="2" style="opacity:0.85;stroke-linecap:round"/><text x="{}" y="{}" fill="var(--ink)" font-size="13">Node {}</text></g>"#,
            i % 4,
            i % 4,
            10 + i * 8,
            20 + (i % 10) * 25,
            50 + i * 8,
            40 + (i % 10) * 25,
            30 + i * 8,
            10 + (i % 10) * 25,
            70 + i * 8,
            50 + (i % 10) * 25,
            15 + i * 8,
            35 + (i % 10) * 25,
            i,
        ));
    }
    s.push_str("</svg>");
    s
}

fn bench_core_suite(results: &mut Vec<BenchResult>, note_count: usize, suffix: &str) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("bench.db");
    let db = Db::open(&db_path).expect("db open");

    let folder_a = db.create_folder("Subfolder").expect("folder");
    let folder_b = db.create_folder("Archive").expect("folder");

    let small_doc = make_doc_json(15, "Note", false);
    let large_doc = make_doc_json(200, "Large Note", true);
    let large_plain = doc::plain_text(&large_doc);
    let large_json_str = serde_json::to_string(&large_doc).expect("json");

    let mut note_ids = Vec::with_capacity(note_count);
    for i in 0..note_count {
        let fid = if i < 5 {
            Some(folder_a.id.as_str())
        } else if i % 3 == 0 {
            Some(folder_b.id.as_str())
        } else {
            None
        };
        let title = format!("Note {i}");
        let doc_val = if i == 0 { large_doc.clone() } else { small_doc.clone() };
        let n = db.create_note_in_folder(&title, doc_val, fid).expect("create note");
        note_ids.push(n.meta.id);
    }

    let primary_id = note_ids[0].clone();
    // Seed a recent revision on primary note (within 3-minute window).
    db.save_note_raw(&primary_id, "Large Note", &large_json_str, &large_plain)
        .expect("initial save");

    // Seed 100 chat messages + 20 threads (5 open, 15 resolved) on primary note.
    for i in 0..100 {
        let text = format!("Chat turn {i}: discussing chloroplasts, ATP synthase, and carbon fixation.");
        db.add_message(&primary_id, None, if i % 2 == 0 { Author::You } else { Author::Riddled }, &text, DrawingState::None)
            .expect("chat msg");
    }
    for i in 0..20 {
        let t = db.create_thread(&primary_id, ThreadKind::Question, &format!("Block {i}. Key point")).expect("thread");
        for turn in 0..3 {
            db.add_message(
                &primary_id,
                Some(&t.id),
                if turn % 2 == 0 { Author::Riddled } else { Author::You },
                &format!("Thread {i} turn {turn} reply content."),
                DrawingState::None,
            )
            .expect("thread msg");
        }
        if i >= 5 {
            db.set_thread_status(&t.id, ThreadStatus::Resolved).expect("resolve");
        }
    }

    // Seed 20 trashed notes, each with 6 revisions of a 100-block note.
    let trash_dir = tmp.path().join("trash");
    let trash = Trash::new(db.clone(), trash_dir, Arc::new(OsTrash));
    let med_doc = make_doc_json(80, "Trashed", false);
    let med_plain = doc::plain_text(&med_doc);
    let med_str = serde_json::to_string(&med_doc).expect("med json");
    for i in 0..20 {
        let n = db.create_note_with_doc(&format!("Trashed Note {i}"), med_doc.clone()).expect("trash note");
        // Insert 6 revisions directly via save_note_raw with distinct timestamps if possible, or initial revision.
        db.save_note_raw(&n.meta.id, &format!("Trashed Note {i}"), &med_str, &med_plain).expect("save");
        let nid: NoteId = n.meta.id.parse().expect("id");
        trash.delete(&nid, DeleteMode::Duragon).expect("trash delete");
    }

    // 1. Autosave (same text / formatting edit within revision window)
    results.push(run_bench(&format!("db_autosave_same_text_{suffix}"), 1, 7, || {
        let mut work = 0usize;
        let mut errs = 0usize;
        for _ in 0..20 {
            match db.save_note_raw(&primary_id, "Large Note", &large_json_str, &large_plain) {
                Ok(meta) => {
                    black_box(meta);
                    work += 1;
                }
                Err(_) => errs += 1,
            }
        }
        (work, errs)
    }));

    // 2. list_notes
    results.push(run_bench(&format!("db_list_notes_{suffix}"), 2, 7, || {
        match db.list_notes() {
            Ok(list) => {
                let len = list.len();
                black_box(list);
                (len, 0)
            }
            Err(_) => (0, 1),
        }
    }));

    // 3. list_chat + list_threads
    results.push(run_bench(&format!("db_chat_threads_{suffix}"), 2, 7, || {
        let c = db.list_chat(&primary_id);
        let t = db.list_threads(&primary_id);
        match (c, t) {
            (Ok(chat), Ok(threads)) => {
                let w = chat.len() + threads.len();
                black_box((chat, threads));
                (w, 0)
            }
            _ => (0, 1),
        }
    }));

    // 4. Trash::list over 20 trashed notes
    results.push(run_bench(&format!("trash_list_20_{suffix}"), 1, 7, || {
        match trash.list() {
            Ok(items) => {
                let len = items.notes.len();
                black_box(items);
                (len, 0)
            }
            Err(_) => (0, 1),
        }
    }));

    // 5. Bulk export of 5-note subfolder inside large notebook (latency + peak RAM)
    results.push(run_bench(&format!("bulk_export_sub_{suffix}"), 1, 7, || {
        let out = tempfile::tempdir().expect("export tmp");
        match export_notebook_markdown(&db, out.path(), out.path(), Some(&folder_a.id)) {
            Ok(n) => (n, 0),
            Err(_) => (0, 1),
        }
    }));

    // 6. SVG sanitize + doc::plain_text
    let svg_raw = sample_svg();
    let big_doc = make_doc_json(1000, "Plain Bench", true);
    results.push(run_bench(&format!("core_svg_plain_{suffix}"), 1, 7, || {
        let mut work = 0usize;
        let mut errs = 0usize;
        for _ in 0..20 {
            match svg::sanitize(&svg_raw) {
                Ok(out) => work += out.len(),
                Err(_) => errs += 1,
            }
        }
        for _ in 0..5 {
            let p = doc::plain_text(&big_doc);
            work += p.len();
        }
        (work, errs)
    }));
}

fn open_note_in(h: &mut Harness, id: &str) {
    h.cx.update(|cx| Models::cloned(cx).session.update(cx, |s, cx| s.open_note(id.to_string(), cx)));
    h.settle();
    for _ in 0..3 {
        h.draw();
    }
    h.advance(Duration::from_millis(500));
}

fn bench_app_suite(results: &mut Vec<BenchResult>) {
    // 1. Typing & Scrolling in full Workspace with 200 library notes, 400-block open note, 6 open margin threads
    let big_doc = make_doc_json(400, "Active Note", true);
    let mut notes = Vec::with_capacity(200);
    for i in 0..199 {
        notes.push((
            format!("Library Note {i}"),
            json!({ "type": "doc", "content": [
                { "type": "title", "content": [{ "type": "text", "text": format!("Library Note {i}") }] },
                { "type": "paragraph", "content": [{ "type": "text", "text": format!("Body of note {i}.") }] }
            ] }),
        ));
    }
    notes.push(("Active Note".to_string(), big_doc));

    let mut open_threads = Vec::new();
    for k in 0..6 {
        let b = k * 3 + 1;
        open_threads.push(("Active Note".to_string(), format!("Block {b}. Key point")));
    }

    let mut h = launch_with(
        Fixture {
            notes,
            open_threads,
            replace_default_note: true,
            ..Fixture::default()
        },
        Root::App,
        size(px(1280.), px(860.)),
    );
    h.draw();
    h.advance(Duration::from_millis(400));

    // Focus editor & move to end of title / block 1
    h.keys("down");
    h.draw();

    // Benchmark 20 real typing frames per run (median of 5 runs)
    results.push(run_bench("app_typing_20frames", 1, 5, || {
        let mut work = 0usize;
        for i in 0..20 {
            let ch = if i % 2 == 0 { "a" } else { "b" };
            h.type_text(ch);
            h.draw();
            work += 1;
        }
        (work, 0)
    }));

    // Benchmark 20 real scroll frames per run (median of 5 runs)
    results.push(run_bench("app_scroll_20frames", 1, 5, || {
        let mut work = 0usize;
        for i in 0..20 {
            let y = (i as f64) * 35.0;
            h.drive(&DriveCommand::Action {
                name: "scroll_note".into(),
                data: Some(json!({ "y": y })),
            });
            h.draw();
            work += 1;
        }
        // Reset scroll to top
        h.drive(&DriveCommand::Action {
            name: "scroll_note".into(),
            data: Some(json!({ "y": 0.0 })),
        });
        h.draw();
        (work, 0)
    }));

    drop(h);

    // 2. Reply rendering + math + drawing memory & speed curve
    let threads = 10usize;
    let mut alpha_content = vec![json!({ "type": "title", "content": [{ "type": "text", "text": "Alpha" }] })];
    for i in 0..threads {
        alpha_content.push(json!({
            "type": "paragraph",
            "content": [{ "type": "text", "text": format!("Start. Claim number {i} about light and sugar. End.") }]
        }));
    }
    let alpha_doc = json!({ "type": "doc", "content": alpha_content });
    let beta_doc = json!({ "type": "doc", "content": [
        { "type": "title", "content": [{ "type": "text", "text": "Beta" }] },
        { "type": "paragraph", "content": [{ "type": "text", "text": "Empty note." }] }
    ] });

    let mut hm = launch_with(
        Fixture {
            notes: vec![("Alpha".into(), alpha_doc), ("Beta".into(), beta_doc)],
            replace_default_note: true,
            ..Fixture::default()
        },
        Root::App,
        size(px(1280.), px(860.)),
    );
    let snap = hm.snapshot();
    let alpha_id = snap.notes.iter().find(|n| n.title == "Alpha").unwrap().id.clone();
    let beta_id = snap.notes.iter().find(|n| n.title == "Beta").unwrap().id.clone();
    open_note_in(&mut hm, &beta_id);

    let db = hm.db();
    let drawing_svg = sample_svg();
    for i in 0..threads {
        let t = db.create_thread(&alpha_id, ThreadKind::Question, &format!("Claim number {i} about light and sugar.")).expect("t");
        let text = format!(
            "Case {i}: $v_{{{i}}} = \\alpha_{{{i}}} x + \\beta_{{{i}}}$ and\n\n\
             $$\\int_0^{{{i}}} \\frac{{\\alpha_{{{i}}} x^2 + \\beta_{{{i}}}}}{{\\sqrt{{1 + x^{{{i}}}}}}}\\,dx$$\n\n\
             ```rust\nfn rate(x: f64) -> f64 {{ {i}.0 * x + 1.0 }}\n```\n"
        );
        let syms = vec![
            Symbol { tex: format!("\\alpha_{{{i}}}"), meaning: "absorption".into() },
            Symbol { tex: format!("\\beta_{{{i}}}"), meaning: "offset".into() },
        ];
        let drawing = if i < 2 {
            DrawingState::Done
        } else {
            DrawingState::None
        };
        let msg = db
            .add_message_with(&NewMessage {
                note_id: &alpha_id,
                thread_id: Some(&t.id),
                author: Author::Riddled,
                text: &text,
                drawing,
                sources: &[],
                symbols: &syms,
                trimmed: false,
            })
            .expect("msg");
        if i < 2 {
            db.set_message_drawing(&msg.id, DrawingState::Done, Some(&drawing_svg)).expect("svg");
        }
    }

    open_note_in(&mut hm, &alpha_id);
    let tids: Vec<String> = hm.cx.update(|cx| {
        Models::get(cx)
            .session
            .read(cx)
            .scope()
            .unwrap()
            .threads
            .read(cx)
            .list
            .iter()
            .map(|t| t.id.clone())
            .collect()
    });

    results.push(run_bench("app_reply_churn_10", 0, 3, || {
        let mut work = 0usize;
        for tid in &tids {
            hm.cx
                .update_window(hm.window, |_, window, cx| {
                    let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
                    th.update(cx, |t, cx| t.open_thread_in(Some(tid.clone()), window, cx));
                })
                .expect("open");
            hm.draw();
            hm.keys("escape");
            hm.draw();
            work += 1;
        }
        (work, 0)
    }));

    println!(
        "MEMORY_SUMMARY live_heap={:.2} MB math_cache={:.2} MB locate_cache={:.3} MB rss={:.1} MB",
        LIVE_BYTES.load(Ordering::Relaxed) as f64 / 1e6,
        math::cache_bytes() as f64 / 1e6,
        ink_text::symbol_locate_cache_bytes() as f64 / 1e6,
        rss_kb() as f64 / 1e3,
    );
}

fn bench_noreadback_suite(results: &mut Vec<BenchResult>) {
    // 1. Measure SYNTAXES static memory delta cleanly before anything highlights code.
    let heap_before_syn = LIVE_BYTES.load(Ordering::Relaxed);
    let t0 = Instant::now();
    let syn = duragon_app::editor::code::syntax_for("rust");
    let syn_ms = t0.elapsed().as_secs_f64() * 1e3;
    let heap_after_syn = LIVE_BYTES.load(Ordering::Relaxed);
    assert!(syn.is_some(), "rust syntax must resolve");
    println!(
        "SYNTAXES_INIT time={:.2} ms live_heap_delta={:.2} MB (before={:.2} MB after={:.2} MB)",
        syn_ms,
        heap_after_syn.saturating_sub(heap_before_syn) as f64 / 1e6,
        heap_before_syn as f64 / 1e6,
        heap_after_syn as f64 / 1e6,
    );

    // 2. Real GPUI frame render without forced window.refresh() or 4.3 MB capture_screenshot() readback.
    let big_doc = make_doc_json(400, "Active Note", true);
    let mut notes = Vec::with_capacity(200);
    for i in 0..199 {
        notes.push((
            format!("Library Note {i}"),
            json!({ "type": "doc", "content": [
                { "type": "title", "content": [{ "type": "text", "text": format!("Library Note {i}") }] },
                { "type": "paragraph", "content": [{ "type": "text", "text": format!("Body of note {i}.") }] }
            ] }),
        ));
    }
    notes.push(("Active Note".to_string(), big_doc));

    let mut open_threads = Vec::new();
    for k in 0..6 {
        let b = k * 3 + 1;
        open_threads.push(("Active Note".to_string(), format!("Block {b}. Key point")));
    }

    let mut h = launch_with(
        Fixture {
            notes,
            open_threads,
            replace_default_note: true,
            ..Fixture::default()
        },
        Root::App,
        size(px(1280.), px(860.)),
    );
    h.draw();
    h.advance(Duration::from_millis(400));
    h.keys("down");
    h.draw();

    results.push(run_bench("app_typing_20f_real", 1, 7, || {
        let mut work = 0usize;
        for i in 0..20 {
            let ch = if i % 2 == 0 { "a" } else { "b" };
            h.type_text(ch);
            h.cx.update(|cx| cx.refresh_windows());
            h.settle();
            work += 1;
        }
        (work, 0)
    }));

    results.push(run_bench("app_scroll_20f_real", 1, 7, || {
        let mut work = 0usize;
        for i in 0..20 {
            let y = (i as f64) * 35.0;
            h.drive(&DriveCommand::Action {
                name: "scroll_note".into(),
                data: Some(json!({ "y": y })),
            });
            h.cx.update(|cx| cx.refresh_windows());
            h.settle();
            work += 1;
        }
        h.drive(&DriveCommand::Action {
            name: "scroll_note".into(),
            data: Some(json!({ "y": 0.0 })),
        });
        h.cx.update(|cx| cx.refresh_windows());
        h.settle();
        (work, 0)
    }));
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut suite = String::from("all");
    let mut json_out: Option<PathBuf> = None;
    let mut sensitivity = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--suite" => suite = args.next().unwrap_or_else(|| "all".into()),
            "--json" => json_out = args.next().map(PathBuf::from),
            "--sensitivity" => sensitivity = true,
            _ => {}
        }
    }

    let mut results = Vec::new();
    if sensitivity {
        bench_editor_suite(&mut results, 100, "100b");
        bench_editor_suite(&mut results, 1000, "1000b");
        bench_core_suite(&mut results, 50, "50n");
        bench_core_suite(&mut results, 500, "500n");
    } else {
        if suite == "all" || suite == "editor" {
            bench_editor_suite(&mut results, 1000, "1k");
        }
        if suite == "all" || suite == "core" {
            bench_core_suite(&mut results, 500, "500n");
        }
        if suite == "all" || suite == "app" {
            bench_app_suite(&mut results);
        }
        if suite == "noreadback" {
            bench_noreadback_suite(&mut results);
        }
    }

    if let Some(path) = json_out {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let body = serde_json::to_string_pretty(&results).expect("serialize results");
        std::fs::write(&path, body).expect("write json");
        println!("WROTE_JSON {}", path.display());
    }
}
