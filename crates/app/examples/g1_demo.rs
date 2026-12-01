//! G1 demo: custom cursors (hand over the button, col-resize over the strip) and the
//! frozen-snapshot theme cross-fade. Any key toggles light/dark.
//!
//! G1_HOLD_T=0.5 freezes the cross-fade at that progress so a live capture is exact.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::animation::cubic_bezier;
use gpui_kit::*;

const HAND: u16 = 1;
const COL_RESIZE: u16 = 2;
const FADE: Duration = Duration::from_millis(250);

// src/styles/ui.css:55 (--cursor-col-resize, hotspot 12 12) and :58 (--cursor-pointer, hotspot 9 3).
const COL_RESIZE_SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24'><path d='M11 4h2v16h-2zM2 12l5-5v3.5h3v3H7V17zM22 12l-5-5v3.5h-3v3h3V17z' fill='#111' stroke='#fff' stroke-width='1.2' stroke-linejoin='round' paint-order='stroke'/></svg>";
const POINTER_SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24'><path d='M9.5 2.5c.8 0 1.5.7 1.5 1.5v6.2l.6-.1c.9-.1 1.6.5 1.7 1.3l.1.3.4-.1c.9-.1 1.6.4 1.8 1.2l.1.4.4-.1c.9-.1 1.6.5 1.7 1.4V17c0 2.8-2.2 5-5 5h-1.6c-1.6 0-3-.7-4-1.9L4.3 16c-.6-.7-.5-1.7.2-2.2.7-.5 1.6-.4 2.1.2L8 15.6V4c0-.8.7-1.5 1.5-1.5z' fill='#111' stroke='#fff' stroke-width='1.2' stroke-linejoin='round' paint-order='stroke'/></svg>";

#[derive(Clone, Copy)]
struct Pal {
    bg: u32,
    fg: u32,
    panel: u32,
    accent: u32,
}
const LIGHT: Pal = Pal { bg: 0xf8f7f4, fg: 0x1d1c1a, panel: 0xe9e7e1, accent: 0x5c5953 };
const DARK: Pal = Pal { bg: 0x1a1a19, fg: 0xe8e6e0, panel: 0x2a2a28, accent: 0xc9c5bb };

fn rasterise(svg: &str, scale: u32) -> image::RgbaImage {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()).expect("svg");
    let side = 24 * scale;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(side, side).unwrap();
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale as f32, scale as f32), &mut pixmap.as_mut());
    let mut out = image::RgbaImage::new(side, side);
    for (dst, px) in out.pixels_mut().zip(pixmap.pixels()) {
        let c = px.demultiply(); // tiny-skia stores premultiplied; the cursor API takes straight alpha
        dst.0 = [c.red(), c.green(), c.blue(), c.alpha()];
    }
    out
}

fn register_cursor(cx: &App, id: u16, svg: &str, hotspot: (u32, u32)) {
    let variants = [1u32, 2]
        .into_iter()
        .map(|scale| CursorVariant {
            scale,
            image: Arc::new(rasterise(svg, scale)),
            hotspot: (hotspot.0 * scale, hotspot.1 * scale),
        })
        .collect();
    cx.register_cursor(id, variants);
}

struct Fade {
    start: Instant,
    snapshot: Arc<RenderImage>,
}

struct Demo {
    dark: bool,
    focus: FocusHandle,
    fade: Option<Fade>,
    hold: Option<f32>,
}

impl Render for Demo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = if self.dark { DARK } else { LIGHT };
        let alpha = self.fade.as_ref().map(|fade| {
            let raw = (fade.start.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.0);
            let t = self.hold.map_or(raw, |hold| raw.min(hold));
            1.0 - cubic_bezier(0.77, 0., 0.175, 1.)(t)
        });
        match (&self.fade, alpha, self.hold) {
            (Some(_), Some(a), None) if a <= 0.0 => self.fade = None,
            (Some(_), _, _) => window.request_animation_frame(),
            _ => {}
        }
        let button = div()
            .id("button")
            .absolute()
            .left(px(80.))
            .top(px(100.))
            .w(px(220.))
            .h(px(56.))
            .rounded(px(28.))
            .bg(rgb(p.accent))
            .text_color(rgb(p.bg))
            .flex()
            .items_center()
            .justify_center()
            .cursor(CursorStyle::Custom(HAND))
            .child("hand cursor");
        let strip = div()
            .id("strip")
            .absolute()
            .left(px(420.))
            .top(px(40.))
            .w(px(40.))
            .h(px(280.))
            .bg(rgb(p.panel))
            .cursor(CursorStyle::Custom(COL_RESIZE));
        let root = div()
            .id("root")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, _: &KeyDownEvent, window, cx| {
                // Freeze the frame that is on screen, then flip the palette under it.
                let snapshot = match window.render_to_image() {
                    Ok(img) => {
                        let mut bgra = img;
                        for px in bgra.pixels_mut() {
                            px.0.swap(0, 2);
                        }
                        Some(Arc::new(RenderImage::new(vec![image::Frame::new(bgra)])))
                    }
                    Err(e) => {
                        eprintln!("g1: snapshot failed: {e:#}");
                        None
                    }
                };
                this.dark = !this.dark;
                this.fade = snapshot.map(|snapshot| Fade { start: Instant::now(), snapshot });
                eprintln!("g1: toggled, dark={}", this.dark);
                cx.notify();
            }))
            .relative()
            .size_full()
            .bg(rgb(p.bg))
            .text_color(rgb(p.fg))
            .child(div().absolute().left(px(80.)).top(px(40.)).text_size(px(24.)).child("G1 demo"))
            .child(button)
            .child(strip);
        let overlay = self.fade.as_ref().zip(alpha).map(|(fade, a)| {
            div()
                .id("snapshot")
                .absolute()
                .inset_0()
                .opacity(a)
                .child(img(ImageSource::Render(fade.snapshot.clone())).size_full())
        });
        div().size_full().relative().child(root).children(overlay)
    }
}

fn main() {
    if let Some(dir) = std::env::var_os("G1_DUMP") {
        // Writes the rasterised cursors (1x, 2x) for inspection, then exits.
        for (name, svg) in [("hand", POINTER_SVG), ("col", COL_RESIZE_SVG)] {
            for scale in [1, 2] {
                rasterise(svg, scale).save(std::path::Path::new(&dir).join(format!("{name}_{scale}x.png"))).unwrap();
            }
        }
        return;
    }
    let hold = std::env::var("G1_HOLD_T").ok().and_then(|s| s.parse::<f32>().ok());
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        register_cursor(cx, HAND, POINTER_SVG, (9, 3));
        register_cursor(cx, COL_RESIZE, COL_RESIZE_SVG, (12, 12));
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions { title: Some("g1_demo".into()), ..Default::default() }),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(640.), px(360.)), cx))),
            window_background: WindowBackgroundAppearance::Opaque,
            app_id: Some("g1_demo".into()),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            cx.new(|_| Demo { dark: false, focus, fade: None, hold })
        })
        .expect("window");
        cx.activate(true);
    });
}
