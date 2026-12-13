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
