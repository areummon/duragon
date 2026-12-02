//! Transient layout state: window width, scrolled threshold, and live page-width drag (spec 5.4).
use duragon_core::model::{QuestionPlacement, Settings};
use gpui_kit::Context;

pub const PAGE_WIDTH_DEFAULT: f32 = 690.0;
pub const PAGE_WIDTH_MIN: f32 = 520.0;
pub const PAGE_WIDTH_MAX: f32 = 1100.0;
pub const MARGIN_GAP: f32 = 40.0;
pub const MARGIN_MAX: f32 = 360.0;
pub const MARGIN_MIN_COLUMN: f32 = 220.0;
pub const SCROLL_PILL_THRESHOLD: f32 = 40.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DragSide {
    Left,
    Right,
}

impl DragSide {
    pub const fn sign(self) -> f32 {
        match self {
            Self::Left => -1.0,
            Self::Right => 1.0,
        }
    }
}

pub struct Layout {
    pub viewport_width: f32,
    pub scrolled: bool,
    pub drag_width: Option<f32>,
    pub drag_side: Option<DragSide>,
    pub scroll_y: f32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            viewport_width: 1280.0,
            scrolled: false,
            drag_width: None,
            drag_side: None,
            scroll_y: 0.0,
        }
    }
}

impl Layout {
    pub fn page_width(&self, settings: &Settings) -> f32 {
        self.drag_width
            .or_else(|| settings.page_width.map(|w| w as f32))
            .unwrap_or(PAGE_WIDTH_DEFAULT)
            .clamp(PAGE_WIDTH_MIN, PAGE_WIDTH_MAX)
    }

    pub fn rendered_page_width(&self, settings: &Settings) -> f32 {
        self.page_width(settings).min((self.viewport_width - 48.0).max(0.0))
    }

    /// Width each margin column can take, or `0.0` when the window is too narrow.
    pub fn margin_width(&self, settings: &Settings) -> f32 {
        let page = self.rendered_page_width(settings);
        let free = (self.viewport_width - page) * 0.5 - MARGIN_GAP - 24.0;
        if free < MARGIN_MIN_COLUMN { 0.0 } else { free.min(MARGIN_MAX) }
    }

    pub fn use_marks(&self, settings: &Settings) -> bool {
        settings.question_placement == QuestionPlacement::Marks || self.margin_width(settings) == 0.0
    }

    /// Updates `scroll_y` and `scrolled`. Notifies only when `scrolled` crosses the 40px threshold,
    /// avoiding extra redraws on idle frames.
    pub fn set_scroll_y(&mut self, y: f32, cx: &mut Context<Self>) {
        self.scroll_y = y.max(0.0);
        let next = self.scroll_y > SCROLL_PILL_THRESHOLD;
        if next != self.scrolled {
            self.scrolled = next;
            cx.notify();
        }
    }

    pub fn set_viewport_width(&mut self, w: f32, cx: &mut Context<Self>) {
        if (self.viewport_width - w).abs() > 0.5 {
            self.viewport_width = w;
            cx.notify();
        }
    }

    pub fn set_drag(&mut self, side: Option<DragSide>, width: Option<f32>, cx: &mut Context<Self>) {
        if self.drag_side != side || self.drag_width != width {
            self.drag_side = side;
            self.drag_width = width;
            cx.notify();
        }
    }
}
