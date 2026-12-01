//! Renders named states headless and diffs them against the Svelte app's baseline screenshots.
//!
//!   parity [--baseline DIR] [--out DIR] [--allow FRACTION] <state>...
//!   parity --self-test [--out DIR]     seeds a known-bad state and exits 0 only if it is reported as a mismatch
//!   parity --list
//!
//! Per state it prints `name  MATCH|MISMATCH|NO BASELINE  mismatched=N/T (P%) mean-error=E`, and writes
//! `<out>/<state>-actual.png` and `<out>/<state>-diff.png`. Exit status is 1 when any state mismatches.
use std::path::{Path, PathBuf};

use duragon_app::verify::parity::{compare, seed_bad};
use duragon_app::verify::states;

const BASELINE: &str = "/home/moka/.claude/orchestrate/gpui-migration/baseline";

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let (mut baseline, mut out, mut allow, mut names) = (PathBuf::from(BASELINE), PathBuf::from("parity-out"), 0.01f64, Vec::new());
    let (mut self_test, mut list) = (false, false);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--baseline" => baseline = args.next().map(PathBuf::from).unwrap_or_else(|| fail("--baseline needs a directory")),
            "--out" => out = args.next().map(PathBuf::from).unwrap_or_else(|| fail("--out needs a directory")),
            "--allow" => allow = args.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| fail("--allow needs a fraction")),
            "--self-test" => self_test = true,
            "--list" => list = true,
            name => names.push(name.to_string()),
        }
    }
    if list {
        for s in states::ALL {
            println!("{}", s.name);
        }
        return;
    }
    std::fs::create_dir_all(&out).unwrap_or_else(|e| fail(&format!("{}: {e}", out.display())));
    if self_test {
        std::process::exit(self_test_run(&out));
    }
    if names.is_empty() {
        fail("name at least one state (see --list)");
    }
    let mut bad = false;
    for name in &names {
        bad |= !run_state(name, &baseline, &out, allow);
    }
    std::process::exit(bad as i32);
}

fn render(name: &str, out: &Path) -> image::RgbaImage {
    let state = states::find(name).unwrap_or_else(|| fail(&format!("unknown state {name:?} (see --list)")));
    let mut h = state.launch();
    let path = out.join(format!("{name}-actual.png"));
    h.screenshot(&path).unwrap_or_else(|e| fail(&format!("screenshot: {e}")));
    image::open(&path).unwrap_or_else(|e| fail(&format!("{}: {e}", path.display()))).to_rgba8()
}

fn run_state(name: &str, baseline: &Path, out: &Path, allow: f64) -> bool {
    let actual = render(name, out);
    let base_path = baseline.join(format!("{name}.png"));
    let Ok(base) = image::open(&base_path) else {
        println!("{name:<28} NO BASELINE  ({} not found)", base_path.display());
        return true;
    };
    let (report, diff) = compare(&actual, &base.to_rgba8());
    diff.save(out.join(format!("{name}-diff.png"))).unwrap_or_else(|e| fail(&format!("diff: {e}")));
    let ok = report.matches(allow);
    println!(
        "{name:<28} {}  mismatched={}/{} ({:.2}%) mean-error={:.2}{}",
        if ok { "MATCH   " } else { "MISMATCH" },
        report.mismatched,
        report.total,
        report.fraction() * 100.0,
        report.mean_error,
        if report.size_differs { "  SIZE DIFFERS" } else { "" },
    );
    ok
}

/// A render compared with itself must match, and the same render with a block repainted must not.
fn self_test_run(out: &Path) -> i32 {
    let actual = render("app-default-light", out);
    let (same, _) = compare(&actual, &actual);
    let bad = seed_bad(&actual);
    bad.save(out.join("seeded-bad-actual.png")).ok();
    let (report, diff) = compare(&bad, &actual);
    diff.save(out.join("seeded-bad-diff.png")).ok();
    println!("identical    mismatched={}/{}  -> {}", same.mismatched, same.total, if same.matches(0.0) { "MATCH" } else { "MISMATCH" });
    println!(
        "seeded bad   mismatched={}/{} ({:.2}%) mean-error={:.2}  -> {}",
        report.mismatched,
        report.total,
        report.fraction() * 100.0,
        report.mean_error,
        if report.matches(0.0) { "MATCH" } else { "MISMATCH" },
    );
    if same.matches(0.0) && !report.matches(0.0) {
        println!("self-test ok: the seeded bad state is reported as a mismatch");
        0
    } else {
        println!("self-test FAILED");
        1
    }
}

fn fail(m: &str) -> ! {
    eprintln!("parity: {m}");
    std::process::exit(2);
}
