//! A window that runs one closure each frame on the test clock, for sampling a motion at chosen times.
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{div, px, size, AnyWindowHandle, App, AppContext, Context, HeadlessAppContext, IntoElement, Render, Styled, Window};

type Run<T> = Box<dyn Fn(&mut Window, &mut App) -> T>;

struct Probe<T: 'static> {
    run: Run<T>,
    out: Rc<RefCell<Option<T>>>,
}

impl<T: 'static> Render for Probe<T> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let value = (self.run)(window, cx);
        *self.out.borrow_mut() = Some(value);
        div().size_full()
    }
}

pub struct Rig<T: 'static> {
    pub cx: HeadlessAppContext,
    window: AnyWindowHandle,
    out: Rc<RefCell<Option<T>>>,
}

impl<T: Clone + 'static> Rig<T> {
    pub fn new(reduced: bool, run: impl Fn(&mut Window, &mut App) -> T + 'static) -> Self {
        let mut cx = super::harness::bare();
        cx.update(|cx| cx.set_reduce_motion(reduced));
        let out = Rc::new(RefCell::new(None));
        let probe = Probe { run: Box::new(run), out: out.clone() };
        let window = cx.open_window(size(px(200.), px(100.)), |_, cx| cx.new(|_| probe)).expect("window").into();
        let mut rig = Rig { cx, window, out };
        rig.frame();
        rig
    }

    /// Draws a frame now.
    pub fn frame(&mut self) -> T {
        self.cx.update_window(self.window, |_, window, _| window.refresh()).unwrap();
        self.cx.capture_screenshot(self.window).expect("frame");
        self.out.borrow().clone().expect("rendered")
    }

    /// Draws a frame once the clock has moved `ms`.
    pub fn at(&mut self, ms: u64) -> T {
        self.cx.advance_clock(Duration::from_millis(ms));
        self.frame()
    }
}
