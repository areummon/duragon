//! Frame time of the note view while it scrolls, in a live window. Run it in a release build:
//!
//!   cargo run --release -p duragon-app --features test-support --example e2_bench -- [blocks] [frames] [all]
//!
//! A frame is the time from the start of the view's render to the end of its paint, the same span the editor-host
//! spike measured. `all` draws every block instead of the ones in view, which is what the spike's 43 ms was.
use duragon_app::dirs::DataDirs;
use duragon_app::editor::view::NoteEditor;
use duragon_editor::parse_doc;
use gpui_kit::*;
use serde_json::json;

struct Bench {
    view: Entity<NoteEditor>,
    frame: usize,
    frames: usize,
}

impl Render for Bench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.frame += 1;
        if self.frame > 5 {
            let step = 27.0 + (self.frame % 7) as f32;
            self.view.update(cx, |v, cx| {
                let y = v.scroll_y() + step;
                v.set_scroll_y(y, cx);
            });
        }
        if self.frame >= self.frames {
            let stats = self.view.read(cx).stats.borrow().clone();
            let mut ms: Vec<f64> = stats.frames.iter().skip(20).map(|d| d.as_secs_f64() * 1e3).collect();
            ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let mean = ms.iter().sum::<f64>() / ms.len() as f64;
            println!(
                "blocks {} rendered {}..{} projected {} | {} frames: mean {:.2} ms, p50 {:.2}, p95 {:.2}, max {:.2}",
                stats.blocks, stats.rendered.first, stats.rendered.end, stats.projected, ms.len(), mean, ms[ms.len() / 2], ms[ms.len() * 95 / 100], ms[ms.len() - 1]
            );
            cx.quit();
        }
        window.request_animation_frame();
        div().size_full().bg(rgb(0xf8f7f4)).child(div().absolute().left(px(105.)).w(px(690.)).h_full().child(self.view.clone()))
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().and_then(|a| a.parse().ok()).unwrap_or(2000);
    let frames: usize = args.next().and_then(|a| a.parse().ok()).unwrap_or(600);
    let all = args.next().is_some_and(|a| a == "all");
    let tmp = tempfile::tempdir().expect("temp dir");
    let dirs = DataDirs::resolve(Some(tmp.path().to_path_buf())).expect("data dirs");
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("runtime");
    let handle = rt.handle().clone();
    gpui_kit::application().with_assets(duragon_app::assets::Assets).run(move |cx| {
        duragon_app::boot::start(cx, &dirs, handle).expect("boot");
        let words = "lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor ".repeat(3);
        let blocks: Vec<_> = (0..n)
            .map(|i| match i % 25 {
                0 => json!({ "type": "heading", "attrs": { "level": 2 }, "content": [{ "type": "text", "text": format!("Section {i}") }] }),
                7 => json!({ "type": "bulletList", "content": [{ "type": "listItem", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "an item" }] }] }] }),
                _ => json!({ "type": "paragraph", "content": [
                    { "type": "text", "text": format!("Block {i}. ") },
                    { "type": "text", "marks": [{ "type": "bold" }], "text": "bold" },
                    { "type": "text", "text": format!(" {words}") },
                ] }),
            })
            .collect();
        let mut content = vec![json!({ "type": "title", "content": [{ "type": "text", "text": "Bench" }] })];
        content.extend(blocks);
        let doc = parse_doc(&json!({ "type": "doc", "content": content }), "Bench").expect("doc");
        let view = cx.new(|cx| {
            let v = NoteEditor::new(doc, cx).with_bottom_pad(0.34);
            if all { v.rendering_everything() } else { v }
        });
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(900.), px(800.)), cx))),
            window_background: WindowBackgroundAppearance::Opaque,
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |_, cx| cx.new(|_| Bench { view, frame: 0, frames })).expect("window");
    });
    drop(rt);
}
