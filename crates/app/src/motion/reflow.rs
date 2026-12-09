//! `Reflow`: master's `reflow.ts`. When a wrapping row reflows, each item that changed line glides from where it was to
//! where it is, 260ms `ease-step`. An item that only slides along its own line because an auto margin follows the row's
//! edge (`tracks_edge`) jumps with it. Reduced motion turns it off.
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::*;

use super::tokens;

const SETTLE_PX: f32 = 0.5;

#[derive(Clone, Copy)]
struct Glide {
    from: Point<Pixels>,
    since: Instant,
}

#[derive(Clone, Copy, Default)]
struct ItemState {
    last: Option<Point<Pixels>>,
    glide: Option<Glide>,
}

impl ItemState {
    fn offset(&self, now: Instant) -> Point<Pixels> {
        let Some(g) = self.glide else { return Point::default() };
        let elapsed = now.saturating_duration_since(g.since);
        let total = Duration::from_millis(tokens::REFLOW.ms as u64);
        if elapsed >= total {
            return Point::default();
        }
        let left = 1.0 - tokens::REFLOW.ease.sample(elapsed.as_secs_f32() / total.as_secs_f32());
        point(g.from.x * left, g.from.y * left)
    }
}

/// The row a group of [`ReflowItem`]s lives in. Items measure themselves against the row's origin, so a row that moves
/// as a whole is not a reflow.
#[derive(Clone, Default)]
pub struct Reflow {
    origin: Rc<Cell<Point<Pixels>>>,
}

impl Reflow {
    pub fn row(&self, child: impl IntoElement) -> ReflowRow {
        ReflowRow { origin: self.origin.clone(), child: child.into_any_element() }
    }

    pub fn item(&self, id: impl Into<ElementId>, tracks_edge: bool, child: impl IntoElement) -> ReflowItem {
        ReflowItem { id: id.into(), origin: self.origin.clone(), tracks_edge, child: child.into_any_element() }
    }
}

pub struct ReflowRow {
    origin: Rc<Cell<Point<Pixels>>>,
    child: AnyElement,
}

impl Element for ReflowRow {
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

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.origin.set(bounds.origin);
        self.child.prepaint(window, cx);
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.paint(window, cx);
    }
}

pub struct ReflowItem {
    id: ElementId,
    origin: Rc<Cell<Point<Pixels>>>,
    tracks_edge: bool,
    child: AnyElement,
}

impl Element for ReflowItem {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        let now_at = bounds.origin - self.origin.get();
        let now = cx.background_executor().now();
        let reduced = crate::theme::sync_reduced_motion(cx);
        let tracks_edge = self.tracks_edge;
        let offset = window.with_element_state(id.unwrap(), |st: Option<ItemState>, _| {
            let mut st = st.unwrap_or_default();
            if let Some(was) = st.last {
                let same_line = (was.y - now_at.y).abs() < px(SETTLE_PX);
                let moved = !same_line || (was.x - now_at.x).abs() >= px(SETTLE_PX);
                if reduced {
                    st.glide = None;
                } else if moved && !(same_line && tracks_edge) {
                    let running = st.offset(now);
                    let from = point(was.x + running.x - now_at.x, was.y + running.y - now_at.y);
                    st.glide = (from.x.abs() >= px(SETTLE_PX) || from.y.abs() >= px(SETTLE_PX)).then_some(Glide { from, since: now });
                }
            }
            st.last = Some(now_at);
            let offset = st.offset(now);
            if offset == Point::default() {
                st.glide = None;
            }
            (offset, st)
        });
        #[cfg(feature = "test-support")]
        super::probe::record(&super::TransitionId::from(self.id.clone()), &offset);
        if offset != Point::default() {
            window.request_animation_frame();
        }
        window.with_element_offset(offset, |window| self.child.prepaint(window, cx));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.paint(window, cx);
    }
}
