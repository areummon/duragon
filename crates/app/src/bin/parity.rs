//! Renders named states headless and diffs them against baseline screenshots.
//!
//!   parity [--baseline DIR] [--out DIR] [--allow FRACTION] [--max-region-px N] <state>...
//!   parity --gallery [--out DIR]
//!   parity --compare <actual.png> <baseline.png> [--out DIR] [--allow FRACTION] [--max-region-px N]
//!   parity --calibrate [--baseline DIR] [--out DIR] [--allow FRACTION] [--max-region-px N]
//!   parity --self-test [--out DIR]     checks identical (PASS), 1px shift (PASS), seeded local & bad (FAIL)
//!   parity --list
//!
//! Baseline directory is `--baseline` or `$DURAGON_BASELINE_DIR` (no default; state comparison and --calibrate need one).
//! Missing baselines (`NO BASELINE`) are failures (exit status 1).
use std::path::{Path, PathBuf};

use duragon_app::verify::parity::{
    baseline_dir, compare, compare_masked, format_regions, seed_bad, seed_local, shift, DEFAULT_ALLOW, DEFAULT_MAX_REGION_PX,
};
use duragon_app::verify::states::{self, State};

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let (mut baseline, mut out, mut allow, mut max_region_px, mut names) =
        (baseline_dir(), PathBuf::from("parity-out"), DEFAULT_ALLOW, DEFAULT_MAX_REGION_PX, Vec::new());
    let (mut self_test, mut list, mut gallery, mut calibrate) = (false, false, false, false);
    let mut compare_pair: Option<(PathBuf, PathBuf)> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--baseline" => baseline = args.next().map(PathBuf::from).map(Some).unwrap_or_else(|| fail("--baseline needs a directory")),
            "--out" => out = args.next().map(PathBuf::from).unwrap_or_else(|| fail("--out needs a directory")),
            "--allow" => allow = args.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| fail("--allow needs a fraction")),
            "--max-region-px" => {
                max_region_px = args.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| fail("--max-region-px needs an integer"));
            }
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
        std::process::exit(compare_files(&actual_path, &base_path, &out, allow, max_region_px));
    }
    if self_test {
        std::process::exit(self_test_run(&out, allow, max_region_px));
    }
    if gallery {
        render_gallery(&out);
        return;
    }
    let baseline = baseline.unwrap_or_else(|| fail("no baseline directory: pass --baseline DIR or set DURAGON_BASELINE_DIR"));
    if calibrate {
        calibrate_run(&baseline, &out, allow, max_region_px);
        return;
    }
    if names.is_empty() {
        fail("name at least one state (see --list)");
    }
    let mut bad = false;
    for name in &names {
        bad |= !run_state(name, &baseline, &out, allow, max_region_px);
    }
    std::process::exit(bad as i32);
}

fn render_state(state: &State, out: &Path) -> image::RgbaImage {
    let mut h = state.launch();
    let path = out.join(format!("{}-actual.png", state.name));
    h.screenshot(&path).unwrap_or_else(|e| fail(&format!("screenshot: {e}")));
    image::open(&path).unwrap_or_else(|e| fail(&format!("{}: {e}", path.display()))).to_rgba8()
}

fn render_gallery(out: &Path) {
    for state in states::GALLERY {
        let mut h = state.launch();
        let path = out.join(format!("{}-actual.png", state.name));
        h.screenshot(&path).unwrap_or_else(|e| fail(&format!("screenshot: {e}")));
        println!("{:<28} RENDERED  {}", state.name, path.display());
    }
}

fn compare_files(actual_path: &Path, base_path: &Path, out: &Path, allow: f64, max_region_px: u64) -> i32 {
    let actual = image::open(actual_path).unwrap_or_else(|e| fail(&format!("{}: {e}", actual_path.display()))).to_rgba8();
    let base = image::open(base_path).unwrap_or_else(|e| fail(&format!("{}: {e}", base_path.display()))).to_rgba8();
    let (report, diff) = compare(&actual, &base);
    let diff_path = out.join("compare-diff.png");
    diff.save(&diff_path).unwrap_or_else(|e| fail(&format!("diff: {e}")));
    let ok = report.matches_with(allow, max_region_px);
    println!(
        "{} vs {}  {}  mismatched={}/{} ({:.3}%) largest={}px mean-error={:.2}  {}{}",
        actual_path.display(),
        base_path.display(),
        if ok { "MATCH   " } else { "MISMATCH" },
        report.mismatched,
        report.total,
        report.fraction() * 100.0,
        report.largest_region(),
        report.mean_error,
        format_regions(&report.regions, 8),
        if report.size_differs { "  SIZE DIFFERS" } else { "" },
    );
    (!ok) as i32
}

fn run_state(name: &str, baseline: &Path, out: &Path, allow: f64, max_region_px: u64) -> bool {
    let state = states::find(name).unwrap_or_else(|| fail(&format!("unknown state {name:?} (see --list)")));
    let actual = render_state(state, out);
    let base_path = baseline.join(format!("{name}.png"));
    let Ok(base) = image::open(&base_path) else {
        println!("{name:<28} NO BASELINE  ({} not found)", base_path.display());
        return false;
    };
    let (report, diff) = compare_masked(&actual, &base.to_rgba8(), None, state.masks);
    diff.save(out.join(format!("{name}-diff.png"))).unwrap_or_else(|e| fail(&format!("diff: {e}")));
    let ok = report.matches_with(allow, max_region_px);
    println!(
        "{name:<28} {}  mismatched={}/{} ({:.3}%) largest={}px mean-error={:.2}  {}{}",
        if ok { "MATCH   " } else { "MISMATCH" },
        report.mismatched,
        report.total,
        report.fraction() * 100.0,
        report.largest_region(),
        report.mean_error,
        format_regions(&report.regions, 6),
        if report.size_differs { "  SIZE DIFFERS" } else { "" },
    );
    ok
}

fn calibrate_run(baseline: &Path, out: &Path, allow: f64, max_region_px: u64) {
    println!(
        "Calibration (bidirectional 3x3 neighbourhood, tol=12, allow={:.2}%, max-region={}px):",
        allow * 100.0,
        max_region_px,
    );
    for name in ["app-default-light", "app-default-dark", "header-mind-menu-light", "customize-general-dark", "toast-undo-light", "palette-open-light"] {
        let base_path = baseline.join(format!("{name}.png"));
        let base = image::open(&base_path).unwrap_or_else(|e| fail(&format!("{}: {e}", base_path.display()))).to_rgba8();
        for (label, dx, dy) in [("1px x", 1, 0), ("1px y", 0, 1), ("2px x", 2, 0)] {
            let (r, _) = compare(&shift(&base, dx, dy), &base);
            println!(
                "  {name:<26} {label:<6} {}  mismatched={}/{} ({:.4}%) largest={}px mean-error={:.2}  {}",
                if r.matches_with(allow, max_region_px) { "PASS" } else { "FAIL" },
                r.mismatched,
                r.total,
                r.fraction() * 100.0,
                r.largest_region(),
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
            if !r.matches_with(allow, max_region_px) {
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
        let _ = run_state(name, baseline, out, allow, max_region_px);
    }
}

/// Identical and 1px-shifted renders must pass, and both a small local patch and a large seeded bad block must fail.
fn self_test_run(out: &Path, allow: f64, max_region_px: u64) -> i32 {
    let state = states::find("app-default-light").expect("app-default-light state");
    let actual = render_state(state, out);
    let (same, _) = compare(&actual, &actual);
    let (shifted, _) = compare(&shift(&actual, 1, 0), &actual);
    let local = seed_local(&actual);
    let (local_report, local_diff) = compare(&local, &actual);
    local_diff.save(out.join("seeded-local-diff.png")).ok();
    let bad = seed_bad(&actual);
    bad.save(out.join("seeded-bad-actual.png")).ok();
    let (report, diff) = compare(&bad, &actual);
    diff.save(out.join("seeded-bad-diff.png")).ok();
    println!(
        "identical    mismatched={}/{} ({:.3}%) largest={}px  -> {}",
        same.mismatched,
        same.total,
        same.fraction() * 100.0,
        same.largest_region(),
        if same.matches_with(0.0, 0) { "MATCH" } else { "MISMATCH" },
    );
    println!(
        "1px shift    mismatched={}/{} ({:.3}%) largest={}px  -> {}",
        shifted.mismatched,
        shifted.total,
        shifted.fraction() * 100.0,
        shifted.largest_region(),
        if shifted.matches_with(allow, max_region_px) { "MATCH" } else { "MISMATCH" },
    );
    println!(
        "seeded local mismatched={}/{} ({:.4}%) largest={}px  {}  -> {}",
        local_report.mismatched,
        local_report.total,
        local_report.fraction() * 100.0,
        local_report.largest_region(),
        format_regions(&local_report.regions, 4),
        if local_report.matches_with(allow, max_region_px) { "MATCH" } else { "MISMATCH" },
    );
    println!(
        "seeded bad   mismatched={}/{} ({:.3}%) largest={}px mean-error={:.2}  {}  -> {}",
        report.mismatched,
        report.total,
        report.fraction() * 100.0,
        report.largest_region(),
        report.mean_error,
        format_regions(&report.regions, 4),
        if report.matches_with(allow, max_region_px) { "MATCH" } else { "MISMATCH" },
    );
    if same.matches_with(0.0, 0)
        && shifted.matches_with(allow, max_region_px)
        && !local_report.matches_with(allow, max_region_px)
        && local_report.fraction() < allow
        && !report.matches_with(allow, max_region_px)
        && !report.regions.is_empty()
    {
        println!("self-test ok: identical and 1px shift match; seeded local and bad states fail");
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
