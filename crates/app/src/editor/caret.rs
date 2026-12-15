//! The note caret, painted above the page by its own view so that a blink redraws only the caret.
//!
//! `EditorElement` writes where the caret goes into the shared [`CaretSlot`] as it paints; the blink timer flips
//! [`CaretState::visible`] and notifies [`CaretLayer`], whose paint reads the slot. The page keeps its cached frame.
use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::*;

/// A caret as its editor last painted it, in window coordinates.
pub struct CaretPaint {
    pub rect: Bounds<Pixels>,
    pub color: Hsla,
    /// Vim normal mode: a 7px, 1.5px-radius, 28%-opacity block (spec 7.9).
    pub block: bool,
    pub mask: ContentMask<Pixels>,
    pub opacity: f32,
    /// The editor's focus: a caret whose editor lost focus or left the window is not drawn.
    pub focus: FocusHandle,
}

#[derive(Default)]
pub struct CaretState {
    pub paint: Option<CaretPaint>,
    pub visible: bool,
}

#[derive(Clone, Default)]
pub struct CaretSlot(pub Rc<RefCell<CaretState>>);

/// Set by the workspace: where editors leave their caret, and the view that draws it.
#[derive(Clone)]
pub struct CaretOverlay {
    pub slot: CaretSlot,
    pub layer: WeakEntity<CaretLayer>,
}

impl Global for CaretOverlay {}

impl CaretOverlay {
    /// Shows or hides the caret, redrawing only the caret layer.
    pub fn set_visible(&self, visible: bool, cx: &mut App) {
        self.slot.0.borrow_mut().visible = visible;
        if let Some(layer) = self.layer.upgrade() {
            layer.update(cx, |_, cx| cx.notify());
        }
    }
}

pub struct CaretLayer {
    slot: CaretSlot,
}

impl CaretLayer {
    /// Creates the layer and installs it as the window's [`CaretOverlay`].
    pub fn install(cx: &mut App) -> Entity<Self> {
        let slot = CaretSlot::default();
        let layer = cx.new(|_| Self { slot: slot.clone() });
        cx.set_global(CaretOverlay { slot, layer: layer.downgrade() });
        layer
    }
}

impl Render for CaretLayer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let slot = self.slot.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let state = slot.0.borrow();
                let Some(p) = state.paint.as_ref().filter(|p| state.visible && p.focus.is_focused(window)) else {
                    return;
                };
                window.with_content_mask(Some(p.mask), |window| {
                    let mut rect = p.rect;
                    rect.origin.x = rect.origin.x.round();
                    rect.origin.y = rect.origin.y.round();
                    rect.size.height = rect.size.height.round();
                    if p.block {
                        rect.size.width = px(7.0);
                        let mut quad = fill(rect, p.color.opacity(0.28 * p.opacity));
                        quad.corner_radii = Corners::all(px(1.5));
                        window.paint_quad(quad);
                    } else {
                        window.paint_quad(fill(rect, p.color.opacity(p.opacity)));
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }
}

/// Geometry and inherited text style of one placeholder, recorded during the editor's prepaint.
#[derive(Clone)]
pub struct PlaceholderPaint {
    pub bounds: Bounds<Pixels>,
    pub mask: ContentMask<Pixels>,
    pub text_style: TextStyle,
    pub line_height: Pixels,
    pub rem_size: Pixels,
    pub element_opacity: f32,
}

/// One empty-block placeholder queued by `NoteEditor::render` and positioned during prepaint.
#[derive(Clone)]
pub struct PlaceholderEntry {
    pub leaf_key: u64,
    pub text: SharedString,
    pub opacity: f32,
    pub faint: Rgba,
    pub paint: Option<PlaceholderPaint>,
}

#[derive(Default)]
pub struct PlaceholderState {
    pub entries: Vec<PlaceholderEntry>,
}

#[derive(Clone, Default)]
pub struct PlaceholderSlot(pub Rc<RefCell<PlaceholderState>>);

/// Set by the workspace: where editors leave their empty-block placeholders, and the view that fades them in.
#[derive(Clone)]
pub struct PlaceholderOverlay {
    pub slot: PlaceholderSlot,
    pub layer: WeakEntity<PlaceholderLayer>,
}

impl Global for PlaceholderOverlay {}

impl PlaceholderOverlay {
    /// Clears all recorded placeholders.
    pub fn clear(&self) {
        self.slot.0.borrow_mut().entries.clear();
    }
}

/// Paints empty-block placeholders above the page so the 200ms `placeholder_in` fade does not repaint `NoteEditor`.
pub struct PlaceholderLayer {
    slot: PlaceholderSlot,
}

impl PlaceholderLayer {
    /// Creates the layer and installs it as the window's [`PlaceholderOverlay`].
    pub fn install(cx: &mut App) -> Entity<Self> {
        let slot = PlaceholderSlot::default();
        let layer = cx.new(|_| Self { slot: slot.clone() });
        cx.set_global(PlaceholderOverlay { slot, layer: layer.downgrade() });
        layer
    }
}

impl Render for PlaceholderLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fades: Vec<(u64, f32)> = {
            let state = self.slot.0.borrow();
            state
                .entries
                .iter()
                .map(|e| {
                    let fade = crate::views::thread_motion::placeholder_in(
                        SharedString::from(format!("placeholder-{}", e.leaf_key)),
                        window,
                        cx,
                    );
                    (e.leaf_key, fade)
                })
                .collect()
        };
        let slot = self.slot.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let state = slot.0.borrow();
                for entry in &state.entries {
                    let Some(p) = entry.paint.as_ref() else {
                        continue;
                    };
                    let fade = fades
                        .iter()
                        .find_map(|(k, f)| (*k == entry.leaf_key).then_some(*f))
                        .unwrap_or(1.0);
                    let alpha = entry.opacity * p.element_opacity * fade;
                    if alpha <= 0.001 {
                        continue;
                    }
                    let font_size = p.text_style.font_size.to_pixels(p.rem_size);
                    let color = Hsla::from(entry.faint).opacity(alpha);
                    let run = TextRun {
                        len: entry.text.len(),
                        font: p.text_style.font(),
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let spacing = p.text_style.letter_spacing.to_pixels(font_size.into(), p.rem_size);
                    let line = if spacing == Pixels::ZERO {
                        window.text_system().shape_line(entry.text.clone(), font_size, &[run], None)
                    } else {
                        window.text_system().shape_line_spaced(entry.text.clone(), font_size, &[run], None, spacing)
                    };
                    window.with_content_mask(Some(p.mask), |window| {
                        let _ = line.paint(p.bounds.origin, p.line_height, TextAlign::Left, None, window, cx);
                    });
                }
            },
        )
        .absolute()
        .inset_0()
    }
}
