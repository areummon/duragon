//! `ScaleBox`: element scale without a gpui patch (spike S1). gpui has no paint transform for divs, so the child is laid
//! out and painted under a scaled rem size. Everything the child sizes in rems (width, padding, text, radius, border)
//! scales with it. A length written in px does not.
//!
//! **The rule: anything that animates scale is authored in rems.** Use `rems()`, `.p_2()`-style helpers or
//! `Styled::w(rems(..))` inside a `ScaleBox`, never `px()`. The unscaled rem size is the window's (16px by default).
use gpui_kit::*;

#[derive(Clone, Copy, Default)]
struct BoxState {
    natural: Option<Size<Pixels>>,
}

pub struct ScaleBox {
    id: ElementId,
    scale: f32,
    origin: Point<f32>,
    dy: Pixels,
    fill_width: bool,
    child: AnyElement,
}

pub fn scale_box(id: impl Into<ElementId>, scale: f32, child: impl IntoElement) -> ScaleBox {
    ScaleBox {
        id: id.into(),
        scale,
        origin: point(0.5, 0.5),
        dy: px(0.),
        fill_width: false,
        child: child.into_any_element(),
    }
}

impl ScaleBox {
    fn is_identity(&self) -> bool {
        (self.scale - 1.0).abs() <= f32::EPSILON && self.dy == px(0.)
    }

    pub fn origin(mut self, x: f32, y: f32) -> Self {
        self.origin = point(x, y);
        self
    }

    pub fn translate_y(mut self, dy: Pixels) -> Self {
        self.dy = dy;
        self
    }

    /// Take the parent's full width instead of shrinking to the child's intrinsic width (e.g. menu rows).
    pub fn fill_width(mut self) -> Self {
        self.fill_width = true;
        self
    }
}

impl Element for ScaleBox {
    type RequestLayoutState = bool;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, bool) {
        if self.is_identity() {
            let child_layout = self.child.request_layout(window, cx);
            return (child_layout, true);
        }
        let natural = window.with_element_state(id.unwrap(), |s: Option<BoxState>, _| {
            let s = s.unwrap_or_default();
            (s.natural, s)
        });
        let mut style = Style::default();
        if self.fill_width {
            style.size.width = relative(1.0).into();
        }
        if let Some(n) = natural {
            if !self.fill_width {
                style.size.width = n.width.into();
            }
            style.size.height = n.height.into();
        }
        (window.request_layout(style, None, cx), false)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        fast_path: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if *fast_path {
            self.child.prepaint(window, cx);
            window.with_element_state(id.unwrap(), |st: Option<BoxState>, _| {
                let mut st = st.unwrap_or_default();
                st.natural = Some(bounds.size);
                ((), st)
            });
            return;
        }
        let s = self.scale;
        let rem = window.rem_size();
        let scaled = window.with_rem_size(Some(rem * s), |window| {
            let avail = match f32::from(bounds.size.width) > 0.0 {
                true => AvailableSpace::Definite(bounds.size.width * s),
                false => AvailableSpace::MaxContent,
            };
            let measured = self
                .child
                .layout_as_root(size(avail, AvailableSpace::MinContent), window, cx);
            // transform-origin: the point (ox,oy) of the unscaled box stays fixed
            let natural = if self.fill_width && f32::from(bounds.size.width) > 0.0 {
                size(bounds.size.width, measured.height / s)
            } else {
                size(measured.width / s, measured.height / s)
            };
            let o = point(
                bounds.origin.x + natural.width * self.origin.x * (1.0 - s),
                bounds.origin.y + natural.height * self.origin.y * (1.0 - s) + self.dy,
            );
            self.child.prepaint_at(o, window, cx);
            natural
        });
        let changed = window.with_element_state(id.unwrap(), |st: Option<BoxState>, _| {
            let mut st = st.unwrap_or_default();
            let c = st.natural.is_none_or(|n| {
                (n.width - scaled.width).abs() > px(0.5) || (n.height - scaled.height).abs() > px(0.5)
            });
            st.natural = Some(scaled);
            (c, st)
        });
        if changed {
            window.request_animation_frame();
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        fast_path: &mut bool,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if *fast_path {
            self.child.paint(window, cx);
            return;
        }
        let rem = window.rem_size();
        window.with_rem_size(Some(rem * self.scale), |window| self.child.paint(window, cx));
    }
}
