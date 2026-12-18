//! The one custom element of the editor view. It wraps the flow of blocks, collects the geometry of every leaf while the
//! flow prepaints, registers the IME `EntityInputHandler`, and paints what gpui-base has no style for: selection washes,
//! underlines (note links, underlined runs, IME marked composition), and the caret.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use duragon_editor::{BlockKey, Pos};
use gpui_kit::base::text::editor_host::collect_leaf_geometry;
use gpui_kit::{
    fill, point, px, size, AnyElement, App, Bounds, Element, ElementId, ElementInputHandler, Entity, FocusHandle, Font,
    FontFeatures, FontStyle, FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId,
    Pixels, Window,
};

use super::caret::{CaretPaint, CaretSlot};
use super::geometry::{FrameGeometry, FrameLeaf, LeafGeo};
use super::leafmap::LeafMap;
use super::project::Underline;
use super::view::NoteEditor;

/// A leaf that is on screen, with what the element needs to place and decorate it.
pub struct LeafInfo {
    pub key: u64,
    pub block: BlockKey,
    pub map: LeafMap,
    pub text: Arc<str>,
    pub underlines: Vec<Underline>,
    pub font: &'static str,
    pub font_size: f32,
}

/// Shared sink for the caret's painted window bounds (used for scroll-into-view).
pub type CaretBoundsCell = Rc<Cell<Option<Bounds<Pixels>>>>;

/// An underline painted from `FrameGeometry::line_rects` (anchored quotes: dotted when resting, solid when active).
#[derive(Clone, Debug)]
pub struct DottedUnderline {
    pub range: Range<Pos>,
    pub color: Hsla,
    pub thickness: f32,
    pub solid: bool,
}

pub struct EditorElement {
    child: AnyElement,
    leaves: Vec<LeafInfo>,
    /// Background washes by leaf and byte range, painted behind the text (selection, find matches, anchor washes).
    decorations: HashMap<u64, Vec<(Range<usize>, Hsla)>>,
    /// Dotted underlines painted over `FrameGeometry::line_rects` (anchored quotes, reading-along targets).
    pub dotted_underlines: Vec<DottedUnderline>,
    /// Inline ranges that show the custom hand cursor on hover (note links, inline math atoms, Question anchors).
    pub hand_ranges: Vec<Range<Pos>>,
    geometry: Rc<RefCell<FrameGeometry>>,
    /// Caret position and color: when focused and blink-visible, or for `caret_slot`, whenever focused.
    pub caret: Option<(Pos, Hsla)>,
    /// When true (Vim normal mode), paints a 7px, 1.5px-radius, 28%-opacity block caret.
    pub caret_block: bool,
    /// Hands the caret to the workspace caret layer instead of painting it: the slot, the editor focus, and whether
    /// the blink currently shows it.
    pub caret_slot: Option<(CaretSlot, FocusHandle, bool)>,
    /// IME marked composition range and underline color.
    pub marked: Option<(Range<Pos>, Hsla)>,
    /// Optional IME input handler registration `(focus_handle, editor_entity)`.
    pub input_handler: Option<(FocusHandle, Entity<NoteEditor>)>,
    /// Optional caret bounds sink for scroll-into-view.
    pub caret_bounds_out: Option<(Pos, CaretBoundsCell)>,
    /// Where a dragged selection would land: a 1px line in the ink colour (ProseMirror's dropcursor).
    pub drop_cursor: Option<(Pos, Hsla)>,
    /// Top margin (`tops[first]`) applied to `flow` inside `NoteEditor`, so `FrameGeometry::origin`
    /// records the true top of the document rather than the top of the virtualized slice.
    pub flow_offset_y: f32,
    /// Set by prepaint and paint, for the frame-time bench.
    pub frame_done: Option<Rc<dyn Fn()>>,
}

impl EditorElement {
    pub fn new(child: AnyElement, leaves: Vec<LeafInfo>, geometry: Rc<RefCell<FrameGeometry>>) -> Self {
        Self {
            child,
            leaves,
            decorations: HashMap::new(),
            dotted_underlines: Vec::new(),
            hand_ranges: Vec::new(),
            geometry,
            caret: None,
            caret_block: false,
            caret_slot: None,
            marked: None,
            input_handler: None,
            caret_bounds_out: None,
            drop_cursor: None,
            flow_offset_y: 0.0,
            frame_done: None,
        }
    }

    pub fn with_decorations(mut self, decorations: HashMap<u64, Vec<(Range<usize>, Hsla)>>) -> Self {
        self.decorations = decorations;
        self
    }
}

pub struct EditorPrepaint {
    hand_hitboxes: Vec<Hitbox>,
    dotted_rects: Vec<Vec<Bounds<Pixels>>>,
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = EditorPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> EditorPrepaint {
        let (_, mut host) = collect_leaf_geometry(std::mem::take(&mut self.decorations), || self.child.prepaint(window, cx));
        let mut frame = self.geometry.borrow_mut();
        frame.origin = Some(point(bounds.origin.x, bounds.origin.y - px(self.flow_offset_y)));
        frame.leaves.clear();
        for leaf in &self.leaves {
            let Some(g) = host.remove(&leaf.key) else { continue };
            frame.leaves.insert(leaf.key, FrameLeaf { geo: LeafGeo(g), map: leaf.map.clone(), block: leaf.block, text: leaf.text.clone() });
        }
        if let Some((pos, out)) = &self.caret_bounds_out {
            out.set(frame.caret(*pos));
        }
        let mut hand_hitboxes = Vec::new();
        for range in &self.hand_ranges {
            for rect in frame.line_rects(range.clone()) {
                hand_hitboxes.push(window.insert_hitbox(rect, HitboxBehavior::Normal));
            }
        }
        let mut dotted_rects = Vec::with_capacity(self.dotted_underlines.len());
        for d in &self.dotted_underlines {
            let rects = frame.line_rects(d.range.clone());
            for &rect in &rects {
                hand_hitboxes.push(window.insert_hitbox(rect, HitboxBehavior::Normal));
            }
            dotted_rects.push(rects);
        }
        EditorPrepaint { hand_hitboxes, dotted_rects }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), prepaint: &mut EditorPrepaint, window: &mut Window, cx: &mut App) {
        if let Some((focus, entity)) = &self.input_handler {
            window.handle_input(focus, ElementInputHandler::new(bounds, entity.clone()), cx);
        }
        self.child.paint(window, cx);
        for hitbox in prepaint.hand_hitboxes.iter() {
            window.set_cursor_style(crate::cursors::hand(), hitbox);
        }
        let frame = self.geometry.borrow();
        let ts = window.text_system().clone();
        // Anchor underlines paint 2-3px below the last line box, past the flow's bottom edge.
        let mut under = bounds;
        under.size.height += px(4.0);
        let clip = gpui_kit::ContentMask { bounds: under.intersect(&window.content_mask().bounds) };
        window.with_content_mask(Some(clip), |window| {
            for leaf in &self.leaves {
                let Some(fl) = frame.leaves.get(&leaf.key) else { continue };
                if leaf.underlines.is_empty() {
                    continue;
                }
                let font = Font { family: leaf.font.into(), features: FontFeatures::default(), fallbacks: None, weight: FontWeight::NORMAL, style: FontStyle::Normal };
                let ascent = ts.ascent(ts.resolve_font(&font), px(leaf.font_size));
                for u in &leaf.underlines {
                    for r in fl.geo.line_rects(&leaf.text, u.bytes.clone()) {
                        let baseline = r.origin.y + ascent;
                        let thickness = px(u.thickness.unwrap_or(1.0));
                        window.paint_quad(fill(Bounds::new(point(r.origin.x, baseline + px(u.offset)), size(r.size.width, thickness)), u.color));
                    }
                }
            }
            for (d, rects) in self.dotted_underlines.iter().zip(&prepaint.dotted_rects) {
                for &r in rects {
                    let y = r.bottom() + px(2.0);
                    if d.solid {
                        window.paint_quad(fill(Bounds::new(point(r.left(), y), size(r.size.width, px(d.thickness))), d.color));
                    } else {
                        let dot = px(d.thickness.max(1.0));
                        let step = px((d.thickness * 3.0).max(3.5));
                        let mut x = r.left();
                        let right = r.right();
                        while x < right {
                            let w = dot.min(right - x);
                            let mut quad = fill(Bounds::new(point(x, y), size(w, dot)), d.color);
                            quad.corner_radii = gpui_kit::Corners::all(dot * 0.5);
                            window.paint_quad(quad);
                            x += step;
                        }
                    }
                }
            }
            if let Some((range, color)) = &self.marked {
                for r in frame.line_rects(range.clone()) {
                    let y = r.bottom() - px(1.0);
                    window.paint_quad(fill(Bounds::new(point(r.origin.x, y), size(r.size.width, px(1.5))), *color));
                }
            }
        });
        if let Some((slot, focus, visible)) = &self.caret_slot {
            let paint = self.caret.and_then(|(pos, color)| {
                Some(CaretPaint {
                    rect: frame.caret(pos)?,
                    color,
                    block: self.caret_block,
                    mask: window.content_mask(),
                    opacity: window.element_opacity(),
                    focus: focus.clone(),
                })
            });
            let mut state = slot.0.borrow_mut();
            if paint.is_some() || state.paint.as_ref().is_some_and(|p| p.focus == *focus) {
                state.paint = paint;
                state.visible = *visible;
            }
        } else if let Some((pos, color)) = self.caret {
            if let Some(mut rect) = frame.caret(pos) {
                if self.caret_block {
                    rect.size.width = px(7.0);
                    let mut quad = fill(rect, color.opacity(0.28));
                    quad.corner_radii = gpui_kit::Corners::all(px(1.5));
                    window.paint_quad(quad);
                } else {
                    window.paint_quad(fill(rect, color));
                }
            }
        }
        if let Some(rect) = self.drop_cursor.and_then(|(pos, color)| Some((frame.caret(pos)?, color))) {
            let (mut rect, color) = rect;
            rect.size.width = px(1.0);
            window.paint_quad(fill(rect, color));
        }
        if let Some(done) = &self.frame_done {
            done();
        }
    }
}
