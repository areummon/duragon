//! Memory curve for AI replies: live heap (counting allocator) and RSS after each phase of rendering and churn.
#![cfg(all(feature = "test-support", target_os = "linux"))]

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use common::replies::{alpha_with_replies, churn, open_note};
use duragon_app::editor::math;
use duragon_app::views::ink_text;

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

#[test]
fn reply_memory_curve() {
    let (mut h, alpha, beta) = alpha_with_replies(THREADS);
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
