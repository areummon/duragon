//! One toast at a time, with an optional action button (e.g. Undo) and 6000ms lifetime (spec 4.7, 5.8).
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{App, Context, Task, Window};

use crate::motion::tokens;

pub type ToastRun = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
pub struct ToastAction {
    pub label: String,
    pub run: ToastRun,
}

impl ToastAction {
    pub fn new(label: impl Into<String>, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { label: label.into(), run: Rc::new(run) }
    }
}

#[derive(Default)]
pub struct Toasts {
    text: Option<String>,
    action: Option<ToastAction>,
    seq: u64,
    timer: Option<Task<()>>,
}

impl Toasts {
    pub fn show(&mut self, text: impl Into<String>, action: Option<ToastAction>, cx: &mut Context<Self>) {
        self.text = Some(text.into());
        self.action = action;
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        // Dropping any prior timer cancels its expiry.
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(tokens::TOAST_LIFETIME_MS)).await;
            let _ = this.update(cx, |this, cx| {
                if this.seq == seq {
                    this.hide(cx);
                }
            });
        }));
        cx.notify();
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        if self.text.is_some() || self.action.is_some() {
            self.text = None;
            self.action = None;
            cx.notify();
        }
    }

    /// Runs the current toast's action (if any) and hides the toast.
    pub fn trigger_action(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(action) = self.action.take() else {
            return false;
        };
        self.text = None;
        self.timer = None;
        cx.notify();
        let run = action.run;
        window.defer(cx, move |window, cx| run(window, cx));
        true
    }

    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    pub fn action_label(&self) -> Option<&str> {
        self.action.as_ref().map(|a| a.label.as_str())
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }
}
