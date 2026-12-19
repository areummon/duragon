//! Runs one real Draw task (the app's Draw prompt, schema and model slot, no database) for the README demo's
//! request and writes the sanitized SVG.
//!
//!   draw-demo [OUT.svg]     default: crates/app/src/verify/fixtures/segment-tree.svg
use std::path::PathBuf;

use duragon_core::ai::{prompts, run_ai, AiRequest, WebAccess};
use duragon_core::model::{AiTask, Settings};
use duragon_core::{ai::budget::Section, doc};

fn main() {
    let out = PathBuf::from(
        std::env::args().nth(1).unwrap_or_else(|| "crates/app/src/verify/fixtures/segment-tree.svg".into()),
    );
    let (title, note, brief) = duragon_app::verify::demos::draw_inputs();
    let settings = Settings::default();
    let task = AiTask::Draw;
    let spec = task.spec();
    let provider = settings.provider(spec.model.provider_of(&settings));
    let payload: String = prompts::draw_payload(&title, &doc::blocks(&note), brief).iter().map(|s: &Section| s.text.as_str()).collect();
    let req = AiRequest {
        model: spec.model.of(&settings).to_string(),
        thinking: spec.model.thinking_of(&settings),
        api_key: None,
        system_prompt: prompts::system_prompt(task, &dummy_riddler(), "", "", false),
        schema: prompts::schema(task, false),
        payload,
        web: WebAccess::Off,
        timeout: spec.timeout,
        provider,
        cancel: None,
        bin: None,
        notes_exclude: None,
        mcp_server: None,
        db: None,
        images: vec![],
    };
    eprintln!("draw-demo: model {}", req.model);
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let value = rt.block_on(run_ai(req)).unwrap_or_else(|e| fail(&format!("{e:?}")));
    let svg = value.get("svg").and_then(|v| v.as_str()).unwrap_or_else(|| fail("no svg in reply"));
    let clean = duragon_core::ai::svg::sanitize(svg).unwrap_or_else(|m| fail(&m));
    std::fs::create_dir_all(out.parent().unwrap()).expect("mkdir");
    std::fs::write(&out, clean).expect("write");
    eprintln!("draw-demo: wrote {}", out.display());
}

fn dummy_riddler() -> duragon_core::model::Riddler {
    use duragon_core::model::{Frequency, Riddler, Tone};
    Riddler { id: "x".into(), name: "Duragon".into(), description: String::new(), how_it_thinks: String::new(), tone: Tone::Plain, frequency: Frequency::Matters, builtin: true }
}

fn fail(msg: &str) -> ! {
    eprintln!("draw-demo: {msg}");
    std::process::exit(1);
}
