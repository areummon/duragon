//! One toast at a time, with an optional action button (e.g. Undo) and 6000ms lifetime (spec 4.7, 5.8).
//! The lifetime runs only while the pointer is off the toast and the window is active.
use std::rc::Rc;
use std::time::{Duration, Instant};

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

pub struct Toasts {
    text: Option<String>,
    action: Option<ToastAction>,
    seq: u64,
    timer: Option<Task<()>>,
    remaining: Duration,
    running_since: Option<Instant>,
    hovered: bool,
    window_active: bool,
}

impl Default for Toasts {
    fn default() -> Self {
        Self { text: None, action: None, seq: 0, timer: None, remaining: Duration::ZERO, running_since: None, hovered: false, window_active: true }
    }
}

impl Toasts {
    pub fn show(&mut self, text: impl Into<String>, action: Option<ToastAction>, cx: &mut Context<Self>) {
        self.text = Some(text.into());
        self.action = action;
        self.seq = self.seq.wrapping_add(1);
        self.remaining = Duration::from_millis(tokens::TOAST_LIFETIME_MS);
        self.hovered = false;
        self.running_since = None;
        // Dropping any prior timer cancels its expiry.
        self.timer = None;
        self.sync_timer(cx);
        cx.notify();
    }

    fn sync_timer(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let paused = self.hovered || !self.window_active || self.text.is_none();
        match (paused, self.running_since) {
            (true, Some(since)) => {
                self.remaining = self.remaining.saturating_sub(now.saturating_duration_since(since));
                self.running_since = None;
                self.timer = None;
            }
            (false, None) => {
                self.running_since = Some(now);
                let (seq, remaining) = (self.seq, self.remaining);
                self.timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(remaining).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.seq == seq {
                            this.hide(cx);
                        }
                    });
                }));
            }
            _ => {}
        }
    }

    pub fn set_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if self.hovered != hovered {
            self.hovered = hovered;
            self.sync_timer(cx);
        }
    }

    pub fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.window_active != active {
            self.window_active = active;
            self.sync_timer(cx);
        }
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        self.running_since = None;
        self.hovered = false;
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
        self.running_since = None;
        self.hovered = false;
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
