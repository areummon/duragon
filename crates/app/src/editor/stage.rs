//! A note drawn the way the page will draw it, in a headless window, for tests and for the frame-time bench: the paper
//! colour, and the column 690 wide and centred, with the note scrolling inside it.
use std::sync::Arc;

use duragon_core::model::Appearance;
use duragon_editor::Node;
use gpui_kit::{div, px, size, AnyWindowHandle, AppContext, Context, Entity, HeadlessAppContext, IntoElement, ParentElement, Pixels, Render, Size, Styled, Window};
use gpui_wgpu::CosmicTextSystem;

use super::view::NoteEditor;
use crate::dirs::DataDirs;
use crate::fonts;
use crate::theme::{theme, update_inputs};

pub struct Stage {
    view: Entity<NoteEditor>,
    left: f32,
    width: f32,
}

impl Render for Stage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme::paint_switch(window, cx);
        let t = theme(cx);
        div().size_full().bg(t.c.paper).child(div().absolute().left(px(self.left)).top(px(0.)).w(px(self.width)).h_full().child(self.view.clone()))
    }
}

pub struct StageHarness {
    pub cx: HeadlessAppContext,
    pub window: AnyWindowHandle,
    pub view: Entity<NoteEditor>,
    _rt: tokio::runtime::Runtime,
    _tmp: tempfile::TempDir,
}

/// Opens `doc` in a window of `size`, in the light or the dark theme.
pub fn launch_stage(doc: Node, size_px: Size<Pixels>, dark: bool) -> StageHarness {
    let tmp = tempfile::tempdir().expect("temp dir");
    let dirs = DataDirs::resolve(Some(tmp.path().to_path_buf())).expect("data dirs");
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("runtime");
    let text = Arc::new(CosmicTextSystem::new(fonts::SANS));
    let mut cx = HeadlessAppContext::with_platform(text, Arc::new(()), gpui_platform::current_headless_renderer);
    let handle = rt.handle().clone();
    let (_, view) = cx.update(|cx| {
        crate::boot::start(cx, &dirs, handle).expect("boot");
        update_inputs(cx, |i| i.appearance = if dark { Appearance::Dark } else { Appearance::Light });
        let view = cx.new(|cx| NoteEditor::new(doc, cx).with_bottom_pad(2.0));
        (view.clone(), view)
    });
    let width = 690.0f32.min(f32::from(size_px.width) - 48.0);
    let left = (f32::from(size_px.width) - width) / 2.0;
    let opened = cx
        .open_window(size(size_px.width, size_px.height), {
            let view = view.clone();
            move |_, cx| cx.new(|_| Stage { view, left, width })
        })
        .expect("window");
    let window: AnyWindowHandle = opened.into();
    cx.simulate_window_scale_factor_change(window, 1.0);
    let mut h = StageHarness { cx, window, view, _rt: rt, _tmp: tmp };
    h.settle();
    // Loading the notebook's settings resets the appearance, so it is set again once they are in.
    h.cx.update(|cx| update_inputs(cx, |i| i.appearance = if dark { Appearance::Dark } else { Appearance::Light }));
    h.settle();
    h
}

impl StageHarness {
    pub fn settle(&mut self) -> &mut Self {
        self.cx.run_until_parked();
        self
    }

    /// Draws the window, as a frame would.
    pub fn draw(&mut self) -> &mut Self {
        self.cx.update_window(self.window, |_, window, _| window.refresh()).ok();
        self.settle()
    }

    pub fn screenshot(&mut self) -> image::RgbaImage {
        self.settle();
        let first = self.cx.capture_screenshot(self.window).expect("screenshot");
        // A frame can change the heights the next one lays out from; one more settles it.
        drop(first);
        self.settle();
        self.cx.capture_screenshot(self.window).expect("screenshot")
    }

    pub fn scroll_to(&mut self, y: f32) -> &mut Self {
        let view = self.view.clone();
        self.cx.update(|cx| view.update(cx, |v, cx| v.set_scroll_y(y, cx)));
        self.settle()
    }
}
