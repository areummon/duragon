//! Renders named states headless and diffs them against the Svelte app's baseline screenshots.
//!
//!   parity [--baseline DIR] [--out DIR] [--allow FRACTION] <state>...
//!   parity --gallery [--out DIR]
//!   parity --compare <actual.png> <baseline.png> [--out DIR] [--allow FRACTION]
//!   parity --calibrate [--baseline DIR] [--out DIR] [--allow FRACTION]
//!   parity --self-test [--out DIR]     checks identical (PASS), 1px shift (PASS) and seeded bad (FAIL)
//!   parity --list
//!
//! Baseline directory defaults to `$DURAGON_BASELINE_DIR`, or `DEFAULT_BASELINE_DIR` if unset.
//! Missing baselines (`NO BASELINE`) are failures (exit status 1).
use std::path::{Path, PathBuf};

use duragon_app::verify::parity::{baseline_dir, compare, format_regions, seed_bad, shift, DEFAULT_ALLOW};
use duragon_app::verify::states::{self, State};

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let (mut baseline, mut out, mut allow, mut names) = (baseline_dir(), PathBuf::from("parity-out"), DEFAULT_ALLOW, Vec::new());
    let (mut self_test, mut list, mut gallery, mut calibrate) = (false, false, false, false);
    let mut compare_pair: Option<(PathBuf, PathBuf)> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--baseline" => baseline = args.next().map(PathBuf::from).unwrap_or_else(|| fail("--baseline needs a directory")),
            "--out" => out = args.next().map(PathBuf::from).unwrap_or_else(|| fail("--out needs a directory")),
            "--allow" => allow = args.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| fail("--allow needs a fraction")),
            "--self-test" => self_test = true,
            "--list" => list = true,
            "--gallery" => gallery = true,
            "--calibrate" => calibrate = true,
            "--compare" => {
                let actual = args.next().map(PathBuf::from).unwrap_or_else(|| fail("--compare needs <actual.png> <baseline.png>"));
                let base = args.next().map(PathBuf::from).unwrap_or_else(|| fail("--compare needs <actual.png> <baseline.png>"));
                compare_pair = Some((actual, base));
            }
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
    if let Some((actual_path, base_path)) = compare_pair {
        std::process::exit(compare_files(&actual_path, &base_path, &out, allow));
    }
    if self_test {
        std::process::exit(self_test_run(&out, allow));
    }
    if gallery {
        render_gallery(&out);
        return;
    }
    if calibrate {
        calibrate_run(&baseline, &out, allow);
        return;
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

fn render_state(state: &State, out: &Path) -> image::RgbaImage {
    let mut h = state.launch();
    let path = out.join(format!("{}-actual.png", state.name));
    h.screenshot(&path).unwrap_or_else(|e| fail(&format!("screenshot: {e}")));
    image::open(&path).unwrap_or_else(|e| fail(&format!("{}: {e}", path.display()))).to_rgba8()
}

fn render(name: &str, out: &Path) -> image::RgbaImage {
    let state = states::find(name).unwrap_or_else(|| fail(&format!("unknown state {name:?} (see --list)")));
    render_state(state, out)
}

fn render_gallery(out: &Path) {
    for state in states::GALLERY {
        let mut h = state.launch();
        let path = out.join(format!("{}-actual.png", state.name));
        h.screenshot(&path).unwrap_or_else(|e| fail(&format!("screenshot: {e}")));
        println!("{:<28} RENDERED  {}", state.name, path.display());
    }
}

fn compare_files(actual_path: &Path, base_path: &Path, out: &Path, allow: f64) -> i32 {
    let actual = image::open(actual_path).unwrap_or_else(|e| fail(&format!("{}: {e}", actual_path.display()))).to_rgba8();
    let base = image::open(base_path).unwrap_or_else(|e| fail(&format!("{}: {e}", base_path.display()))).to_rgba8();
    let (report, diff) = compare(&actual, &base);
    let diff_path = out.join("compare-diff.png");
    diff.save(&diff_path).unwrap_or_else(|e| fail(&format!("diff: {e}")));
    let ok = report.matches(allow);
    println!(
        "{} vs {}  {}  mismatched={}/{} ({:.3}%) mean-error={:.2}  {}{}",
        actual_path.display(),
        base_path.display(),
        if ok { "MATCH   " } else { "MISMATCH" },
        report.mismatched,
        report.total,
        report.fraction() * 100.0,
        report.mean_error,
        format_regions(&report.regions, 8),
        if report.size_differs { "  SIZE DIFFERS" } else { "" },
    );
    (!ok) as i32
}

fn run_state(name: &str, baseline: &Path, out: &Path, allow: f64) -> bool {
    let actual = render(name, out);
    let base_path = baseline.join(format!("{name}.png"));
    let Ok(base) = image::open(&base_path) else {
        println!("{name:<28} NO BASELINE  ({} not found)", base_path.display());
        return false;
    };
    let (report, diff) = compare(&actual, &base.to_rgba8());
    diff.save(out.join(format!("{name}-diff.png"))).unwrap_or_else(|e| fail(&format!("diff: {e}")));
    let ok = report.matches(allow);
    println!(
        "{name:<28} {}  mismatched={}/{} ({:.3}%) mean-error={:.2}  {}{}",
        if ok { "MATCH   " } else { "MISMATCH" },
        report.mismatched,
        report.total,
        report.fraction() * 100.0,
        report.mean_error,
        format_regions(&report.regions, 6),
        if report.size_differs { "  SIZE DIFFERS" } else { "" },
    );
    ok
}

fn calibrate_run(baseline: &Path, out: &Path, allow: f64) {
    println!("Calibration (bidirectional 3x3 neighbourhood, tol=12, allow={:.2}%):", allow * 100.0);
    for name in ["app-default-light", "app-default-dark", "header-mind-menu-light", "customize-general-dark", "toast-undo-light", "palette-open-light"] {
        let base_path = baseline.join(format!("{name}.png"));
        let base = image::open(&base_path).unwrap_or_else(|e| fail(&format!("{}: {e}", base_path.display()))).to_rgba8();
        for (label, dx, dy) in [("1px x", 1, 0), ("1px y", 0, 1), ("2px x", 2, 0)] {
            let (r, _) = compare(&shift(&base, dx, dy), &base);
            println!(
                "  {name:<26} {label:<6} {}  mismatched={}/{} ({:.4}%) mean-error={:.2}  {}",
                if r.matches(allow) { "PASS" } else { "FAIL" },
                r.mismatched,
                r.total,
                r.fraction() * 100.0,
                r.mean_error,
                format_regions(&r.regions, 4),
            );
        }
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(baseline)
        .unwrap_or_else(|e| fail(&format!("{}: {e}", baseline.display())))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "png"))
        .collect();
    files.sort();
    let (mut worst, mut worst_name, mut failing) = (0f64, String::new(), 0usize);
    for p in &files {
        let base = image::open(p).unwrap_or_else(|e| fail(&format!("{}: {e}", p.display()))).to_rgba8();
        for (dx, dy) in [(1, 0), (0, 1), (1, 1)] {
            let (r, _) = compare(&shift(&base, dx, dy), &base);
            if !r.matches(allow) {
                failing += 1;
            }
            if r.fraction() > worst {
                (worst, worst_name) = (r.fraction(), p.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    println!("All {} baselines shifted 1px (x, y, diagonal): {failing} fail, worst {:.4}% ({worst_name})", files.len(), worst * 100.0);
    println!("Placeholder renders vs baselines:");
    for name in ["app-default-light", "app-default-dark"] {
        let _ = run_state(name, baseline, out, allow);
    }
}

/// Identical and 1px-shifted renders must pass, and a seeded bad block must fail with regions.
fn self_test_run(out: &Path, allow: f64) -> i32 {
    let actual = render("app-default-light", out);
    let (same, _) = compare(&actual, &actual);
    let (shifted, _) = compare(&shift(&actual, 1, 0), &actual);
    let bad = seed_bad(&actual);
    bad.save(out.join("seeded-bad-actual.png")).ok();
    let (report, diff) = compare(&bad, &actual);
    diff.save(out.join("seeded-bad-diff.png")).ok();
    println!("identical    mismatched={}/{} ({:.3}%)  -> {}", same.mismatched, same.total, same.fraction() * 100.0, if same.matches(0.0) { "MATCH" } else { "MISMATCH" });
    println!(
        "1px shift    mismatched={}/{} ({:.3}%)  -> {}",
        shifted.mismatched,
        shifted.total,
        shifted.fraction() * 100.0,
        if shifted.matches(allow) { "MATCH" } else { "MISMATCH" },
    );
    println!(
        "seeded bad   mismatched={}/{} ({:.3}%) mean-error={:.2}  {}  -> {}",
        report.mismatched,
        report.total,
        report.fraction() * 100.0,
        report.mean_error,
        format_regions(&report.regions, 4),
        if report.matches(allow) { "MATCH" } else { "MISMATCH" },
    );
    if same.matches(0.0) && shifted.matches(allow) && !report.matches(allow) && !report.regions.is_empty() {
        println!("self-test ok: identical and 1px shift match; seeded bad state is reported as a mismatch");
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
