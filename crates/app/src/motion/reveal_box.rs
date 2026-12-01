//! `RevealBox`: the unfold of spec 2.4. The child is laid out at its natural height and clipped to `reveal` of it, so
//! the blocks below it are pushed along as it grows (Svelte's `height: h * t`).
use gpui_kit::*;

#[derive(Clone, Copy, Default)]
struct BoxState {
    natural: Option<Pixels>,
}

pub struct RevealBox {
    id: ElementId,
    reveal: f32,
    child: AnyElement,
}

pub fn reveal_box(id: impl Into<ElementId>, reveal: f32, child: impl IntoElement) -> RevealBox {
    RevealBox { id: id.into(), reveal: reveal.clamp(0.0, 1.0), child: child.into_any_element() }
}

impl Element for RevealBox {
    type RequestLayoutState = ();
    type PrepaintState = Option<Pixels>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let natural = window.with_element_state(id.unwrap(), |s: Option<BoxState>, _| {
            let s = s.unwrap_or_default();
            (s.natural, s)
        });
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        // Before the first measurement the child takes its natural height.
        if let Some(h) = natural {
            style.size.height = (h * self.reveal).into();
        } else if self.reveal < 1.0 {
            style.size.height = px(0.).into();
        }
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Option<Pixels> {
        let avail = size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::MinContent);
        let measured = self.child.layout_as_root(avail, window, cx);
        self.child.prepaint_at(bounds.origin, window, cx);
        let changed = window.with_element_state(id.unwrap(), |st: Option<BoxState>, _| {
            let mut st = st.unwrap_or_default();
            let changed = st.natural.is_none_or(|n| (n - measured.height).abs() > px(0.5));
            st.natural = Some(measured.height);
            (changed, st)
        });
        if changed {
            window.request_animation_frame();
        }
        Some(measured.height)
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), _: &mut Option<Pixels>, window: &mut Window, cx: &mut App) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| self.child.paint(window, cx));
    }
}
