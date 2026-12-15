//! Renders the README demo journeys headless, one PNG per 1/15 s.
//!
//!   demos [--out DIR] [journey]
//!
//! `docs/demos/render.sh` runs this, then assembles the GIFs.
use std::path::PathBuf;

fn main() {
    let mut out = PathBuf::from("demo-frames");
    let mut only = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => out = args.next().map(PathBuf::from).unwrap_or_else(|| fail("--out needs a directory")),
            name => only = Some(name.to_string()),
        }
    }
    if let Err(e) = duragon_app::verify::demos::render(&out, only.as_deref()) {
        fail(&format!("{e:#}"));
    }
}

fn fail(msg: &str) -> ! {
    eprintln!("demos: {msg}");
    std::process::exit(1);
}
