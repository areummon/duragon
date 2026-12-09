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
        self.cx.advance_clock(Duration::from_millis(ms));
        self.frame()
    }

    /// Samples `value` at the start, 25%, 50% and the end of `ms`, after setting `open`.
    pub fn quartiles(&mut self, open: bool, ms: u64, value: impl Fn(&T) -> f32) -> [f32; 4] {
        self.open.set(open);
        let a = value(&self.frame());
        let b = value(&self.at(ms / 4));
        let c = value(&self.at(ms / 4));
        let d = value(&self.at(ms - ms / 2));
        [a, b, c, d]
    }
}

pub fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 3e-3
}

pub fn assert_close(label: &str, got: &[f32], want: &[f32]) {
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| close(*a, *b)), "{label}: got {got:?}, want {want:?}");
}
