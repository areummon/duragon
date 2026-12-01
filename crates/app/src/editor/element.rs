//! The one custom element of the editor view. It wraps the flow of blocks, collects the geometry of every leaf while the
//! flow prepaints, and paints what gpui-base has no style for: the underline of a note link or an underlined run.
//! Selection, the caret and the dotted anchor underlines join it with E3 and E7.
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use duragon_editor::BlockKey;
use gpui_kit::base::text::editor_host::collect_leaf_geometry;
use gpui_kit::{
    fill, point, px, size, AnyElement, App, Bounds, Element, ElementId, Font, FontFeatures, FontStyle, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, Pixels, Window,
};

use super::geometry::{FrameGeometry, FrameLeaf, LeafGeo};
use super::leafmap::LeafMap;
use super::project::Underline;
use super::tracked::Sink;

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

pub struct EditorElement {
    child: AnyElement,
    leaves: Vec<LeafInfo>,
    /// Background washes by leaf and byte range, painted behind the text (selection, find matches). None in E2.
    decorations: HashMap<u64, Vec<(Range<usize>, Hsla)>>,
    tracked: Sink,
    geometry: Rc<RefCell<FrameGeometry>>,
    /// Set by prepaint and paint, for the frame-time bench.
    pub frame_done: Option<Rc<dyn Fn()>>,
}

impl EditorElement {
    pub fn new(child: AnyElement, leaves: Vec<LeafInfo>, tracked: Sink, geometry: Rc<RefCell<FrameGeometry>>) -> Self {
        Self { child, leaves, decorations: HashMap::new(), tracked, geometry, frame_done: None }
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.tracked.borrow_mut().clear();
        let (_, host) = collect_leaf_geometry(std::mem::take(&mut self.decorations), || self.child.prepaint(window, cx));
        let mut host = host;
        let mut tracked = std::mem::take(&mut *self.tracked.borrow_mut());
        let mut frame = self.geometry.borrow_mut();
        frame.leaves.clear();
        for leaf in &self.leaves {
            let geo = match (host.remove(&leaf.key), tracked.remove(&leaf.key)) {
                (Some(g), _) => LeafGeo::Host(g),
                (None, Some(g)) => LeafGeo::Tracked(g),
                (None, None) => continue,
            };
            frame.leaves.insert(leaf.key, FrameLeaf { geo, map: leaf.map.clone(), block: leaf.block, text: leaf.text.clone() });
        }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.paint(window, cx);
        let frame = self.geometry.borrow();
        let ts = window.text_system().clone();
        for leaf in &self.leaves {
            let Some(fl) = frame.leaves.get(&leaf.key) else { continue };
            if leaf.underlines.is_empty() {
                continue;
            }
            let ascent = match &fl.geo {
                LeafGeo::Tracked(g) => g.ascent(),
                LeafGeo::Host(_) => {
                    let font = Font { family: leaf.font.into(), features: FontFeatures::default(), fallbacks: None, weight: FontWeight::NORMAL, style: FontStyle::Normal };
                    ts.ascent(ts.resolve_font(&font), px(leaf.font_size))
                }
            };
            for u in &leaf.underlines {
                for r in fl.geo.line_rects(&leaf.text, u.bytes.clone()) {
                    let baseline = r.origin.y + ascent;
                    let thickness = px(u.thickness.unwrap_or(1.0));
                    window.paint_quad(fill(Bounds::new(point(r.origin.x, baseline + px(u.offset)), size(r.size.width, thickness)), u.color));
                }
            }
        }
        if let Some(done) = &self.frame_done {
            done();
        }
    }
}
