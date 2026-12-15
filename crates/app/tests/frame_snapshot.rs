//! Proves V1 on the headless/test path: `Window::render_to_image` returns true RGBA pixels, and
//! `Window::snapshot_frame` returns a BGRA `RenderImage` that paints back with matching colors.
use std::sync::Arc;

use gpui::{
    div, img, point, px, rgb, size, AppContext as _, Bounds, Context, HeadlessAppContext,
    ImageSource, IntoElement, ParentElement as _, Render, RenderImage, Styled as _, Window,
    WindowBounds, WindowOptions,
};
use gpui_wgpu::CosmicTextSystem;

struct SolidView {
    bg: u32,
    overlay: Option<Arc<RenderImage>>,
}

impl Render for SolidView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .bg(rgb(self.bg))
            .children(self.overlay.as_ref().map(|snap| {
                div()
                    .absolute()
                    .inset_0()
                    .child(img(ImageSource::Render(snap.clone())).size_full())
            }))
    }
}

fn open_solid(bg: u32) -> (HeadlessAppContext, gpui::WindowHandle<SolidView>) {
    let text = Arc::new(CosmicTextSystem::new(duragon_app::fonts::SANS));
    let mut cx =
        HeadlessAppContext::with_platform(text, Arc::new(()), gpui_platform::current_headless_renderer);
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(64.), px(64.)),
                ))),
                ..Default::default()
            },
            |_window, cx| cx.new(|_| SolidView { bg, overlay: None }),
        )
        .expect("open headless window")
    });
    cx.run_until_parked();
    (cx, window)
}

#[test]
fn render_to_image_returns_rgba_on_headless_path() {
    let (mut cx, window) = open_solid(0xff0000);
    let image = cx
        .update_window(window.into(), |_, window, _| window.render_to_image())
        .expect("window")
        .expect("render_to_image");
    let (w, h) = image.dimensions();
    assert!(w > 0 && h > 0, "expected non-empty capture, got {w}x{h}");
    let px = image.get_pixel(w / 2, h / 2).0;
    assert_eq!(px, [255, 0, 0, 255], "expected RGBA solid red, got {px:?}");
}

#[test]
fn snapshot_frame_paints_matching_colors_on_headless_path() {
    let (mut cx, window) = open_solid(0xff0000);
    let snapshot = cx
        .update_window(window.into(), |_, window, _| window.snapshot_frame())
        .expect("window")
        .expect("snapshot_frame");

    // RenderImage stores BGRA bytes internally.
    let bytes = snapshot.as_bytes(0).expect("frame 0 bytes");
    let size = snapshot.size(0);
    let center = ((size.height.0 as usize / 2) * size.width.0 as usize + size.width.0 as usize / 2) * 4;
    assert_eq!(
        &bytes[center..center + 4],
        &[0, 0, 255, 255],
        "snapshot_frame RenderImage bytes must be BGRA"
    );

    // Paint the frozen red snapshot over a solid green background and read back RGBA.
    let snap_for_view = snapshot.clone();
    cx.update(|cx| {
        window
            .update(cx, |view, _window, cx| {
                view.bg = 0x00ff00;
                view.overlay = Some(snap_for_view);
                cx.notify();
            })
            .expect("update view");
    });
    cx.run_until_parked();

    let repainted = cx
        .update_window(window.into(), |_, window, _| window.render_to_image())
        .expect("window")
        .expect("render_to_image after painting snapshot");
    let (w, h) = repainted.dimensions();
    let px = repainted.get_pixel(w / 2, h / 2).0;
    assert_eq!(px, [255, 0, 0, 255], "painted snapshot must reproduce solid red, got {px:?}");

    cx.update_window(window.into(), |_, window, _| window.drop_image(snapshot))
        .expect("window")
        .expect("drop_image");
}
