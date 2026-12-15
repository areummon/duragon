//! A one-view rig for sampling a motion at chosen times: the view calls `f(open, window, cx)` every draw and the rig
//! stores what it returned, advancing the test clock between draws.
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::*;

use crate::verify::harness::bare;

type Draw<T> = Rc<dyn Fn(bool, &mut Window, &mut App) -> T>;

pub struct Probe<T: Clone + 'static> {
    open: Rc<Cell<bool>>,
    out: Rc<RefCell<Option<T>>>,
    f: Draw<T>,
}

impl<T: Clone + 'static> Render for Probe<T> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let v = (self.f)(self.open.get(), window, cx);
        *self.out.borrow_mut() = Some(v);
        div().size_full()
    }
}

pub struct Rig<T: Clone + 'static> {
    pub cx: HeadlessAppContext,
    window: AnyWindowHandle,
    pub open: Rc<Cell<bool>>,
    out: Rc<RefCell<Option<T>>>,
}

impl<T: Clone + 'static> Rig<T> {
    pub fn new(reduced: bool, f: impl Fn(bool, &mut Window, &mut App) -> T + 'static) -> Self {
        let mut cx = bare();
        cx.update(|cx| cx.set_reduce_motion(reduced));
        let (open, out) = (Rc::new(Cell::new(false)), Rc::new(RefCell::new(None)));
        let probe = Probe { open: open.clone(), out: out.clone(), f: Rc::new(f) };
        let window = cx.open_window(size(px(400.), px(300.)), |_, cx| cx.new(|_| probe)).expect("window").into();
        let mut rig = Rig { cx, window, open, out };
        rig.frame();
        rig
    }

    pub fn frame(&mut self) -> T {
        self.cx.update_window(self.window, |_, window, _| window.refresh()).unwrap();
        self.cx.capture_screenshot(self.window).expect("frame");
        self.out.borrow().clone().expect("drawn")
    }

    pub fn at(&mut self, ms: u64) -> T {
        self.after(Duration::from_millis(ms))
    }

    pub fn after(&mut self, d: Duration) -> T {
        self.cx.advance_clock(d);
        self.frame()
    }

    /// Samples `value` at the start, 25%, 50% and the end of `ms`, after setting `open`.
    pub fn quartiles(&mut self, open: bool, ms: u64, value: impl Fn(&T) -> f32) -> [f32; 4] {
        self.open.set(open);
        let a = value(&self.frame());
        let quarter = Duration::from_micros(ms * 250);
        let b = value(&self.after(quarter));
        let c = value(&self.after(quarter));
        let d = value(&self.after(quarter * 2));
        [a, b, c, d]
    }
}

pub fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 3e-3
}

pub fn assert_close(label: &str, got: &[f32], want: &[f32]) {
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| close(*a, *b)), "{label}: got {got:?}, want {want:?}");
}

type Build = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

struct SceneView(Build);

impl Render for SceneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        (self.0)(window, cx)
    }
}

/// A window drawing one element, for tests that press it and read pixels.
pub struct Scene {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
}

impl Scene {
    pub fn new(reduced: bool, w: f32, h: f32, build: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> Self {
        let mut cx = bare();
        cx.update(|cx| cx.set_reduce_motion(reduced));
        let view = SceneView(Rc::new(build));
        let window = cx.open_window(size(px(w), px(h)), |_, cx| cx.new(|_| view)).expect("window").into();
        Self { cx, window }
    }

    pub fn shot(&mut self, ms: u64) -> image::RgbaImage {
        self.cx.advance_clock(Duration::from_millis(ms));
        self.cx.update_window(self.window, |_, window, _| window.refresh()).unwrap();
        self.cx.capture_screenshot(self.window).expect("frame")
    }

    pub fn mouse(&mut self, x: f32, y: f32, down: bool) {
        let position = point(px(x), px(y));
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: down.then_some(MouseButton::Left), modifiers: Modifiers::default() }), cx);
                let event = if down {
                    PlatformInput::MouseDown(MouseDownEvent { position, modifiers: Modifiers::default(), button: MouseButton::Left, click_count: 1, first_mouse: false })
                } else {
                    PlatformInput::MouseUp(MouseUpEvent { position, modifiers: Modifiers::default(), button: MouseButton::Left, click_count: 1 })
                };
                window.dispatch_event(event, cx);
            })
            .unwrap();
    }
}

/// Left and right ink edges (differing from the top-left pixel) on one row.
pub fn row_extent(img: &image::RgbaImage, y: u32) -> (u32, u32) {
    let bg = *img.get_pixel(0, 0);
    let ink = |x: u32| (0..3).any(|i| (img.get_pixel(x, y)[i] as i16 - bg[i] as i16).abs() > 6);
    let lo = (0..img.width()).find(|&x| ink(x)).unwrap_or(0);
    let hi = (0..img.width()).rev().find(|&x| ink(x)).unwrap_or(0);
    (lo, hi)
}
