//! The motion of one thread (`Thread.svelte` styles and `motion.css`). Each function is one CSS rule: its duration,
//! curve, properties and reduced-motion form. `ThreadCard` draws what they return.
use gpui_kit::*;

use super::thread_card::ThreadVariant;
use gpui_kit::base::motion::Keyframes;

use crate::motion::{frames, keyframes, transition_color, transition_visual, Ease, Motion, Reduced, TransitionId, Visual};
use crate::theme::sync_reduced_motion;

/// `settle`: `--dur-settle` `--ease-settle`.
pub const SETTLE: Motion = Motion::new(200, Ease::Settle);
/// `unfold`: `--dur-unfold` `--ease-step`.
pub const UNFOLD: Motion = Motion::new(340, Ease::Step);
/// `reply-in`: `--dur-reply-in` `--ease-settle`.
pub const REPLY_IN: Motion = Motion::new(180, Ease::Settle);
/// `.write::after` transform: `--dur-reply-underline` `--ease-reply`.
pub const UNDERLINE_GROW: Motion = Motion::new(460, Ease::Reply);
/// `.write::after` opacity: `180ms ease-out`.
pub const UNDERLINE_FADE: Motion = Motion::new(180, Ease::Settle);
/// `.lucide-pin` rotate: `150ms --ease-ui`.
pub const PIN_TURN: Motion = Motion::new(150, Ease::Ui);
/// `.earlier` opacity and colour: `200ms --ease-ui`.
pub const EARLIER: Motion = Motion::new(200, Ease::Ui);
/// `tether-draw` on the edge line: `--dur-tether-2` `--ease-tether` after `--delay-tether-2`.
pub const EDGE: Motion = Motion::new(700, Ease::Tether).delay(640);

pub const PIN_ANGLE: f32 = std::f32::consts::FRAC_PI_4;

/// What the last frame of a thread drew. Tests read it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ThreadMotion {
    pub opacity: f32,
    pub y: f32,
    /// How much of the card the unfold clip shows, top down.
    pub wipe: f32,
    pub composer: f32,
    pub underline_scale: f32,
    pub underline_opacity: f32,
    pub pin_turn: f32,
    pub earlier_opacity: f32,
    pub edge_height: f32,
    pub edge_alpha: f32,
}

impl Default for ThreadMotion {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            y: 0.0,
            wipe: 1.0,
            composer: 1.0,
            underline_scale: 0.0,
            underline_opacity: 0.0,
            pin_turn: PIN_ANGLE,
            earlier_opacity: 0.0,
            edge_height: 1.0,
            edge_alpha: 1.0,
        }
    }
}

fn rise_from_zero() -> Keyframes<f32> {
    frames(Ease::Settle, [(0.0, 0.0f32), (1.0, 1.0f32)])
}

/// `.thread { animation: settle ... both }`: opacity 0 to 1 and translateY(-2px) to 0, held at the end, so a leaving
/// margin or card thread keeps showing. Reduced motion keeps the opacity only.
pub fn settle(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> (f32, f32) {
    let v = keyframes(id.into(), &rise_from_zero(), SETTLE, false, Reduced::Same, window, cx);
    (v, if sync_reduced_motion(cx) { 0.0 } else { -2.0 * (1.0 - v) })
}

/// `.thread.inline { animation: unfold ... backwards }`: the card is clipped to inset(0 0 100% 0) and opens to
/// inset(0) while its opacity goes 0.4 to 1. Reduced motion has no clip and fades 0 to 1. Returns `(wipe, opacity)`.
pub fn unfold(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> (f32, f32) {
    let v = keyframes(id.into(), &frames(Ease::Step, [(0.0, 0.0f32), (1.0, 1.0f32)]), UNFOLD, false, Reduced::Same, window, cx);
    if sync_reduced_motion(cx) {
        (1.0, v)
    } else {
        (v, 0.4 + 0.6 * v)
    }
}

/// `.write { animation: reply-in ... both }`.
pub fn composer_in(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> f32 {
    keyframes(id.into(), &rise_from_zero(), REPLY_IN, false, Reduced::Same, window, cx)
}

/// `.thread.leaving { opacity: 0; transform: translateY(4px) }` with the `.thread` transition. The settle
/// animation's end fill outranks it, so only the variants without that fill show it: inline (`backwards`) and
/// dialog (`animation: none`). Returns `(opacity, y)`.
pub fn leave(id: impl Into<ElementId>, variant: ThreadVariant, leaving: bool, window: &mut Window, cx: &mut App) -> (f32, f32) {
    let shows = matches!(variant, ThreadVariant::Inline | ThreadVariant::Dialog);
    let drop = if sync_reduced_motion(cx) { 0.0 } else { 4.0 };
    let target = if leaving && shows { Visual::HIDDEN.with_offset(0.0, drop) } else { Visual::SHOWN };
    let v = transition_visual(id.into(), target, SETTLE, window, cx);
    (v.opacity, f32::from(v.offset.y))
}

/// `.write::after`: `scaleX` 0 to 1 on focus over 460ms and opacity over 180ms, each with its own timing. Reduced
/// motion pins the scale at 1. Returns `(scale, opacity)`.
pub fn underline(id: impl Into<ElementId>, focused: bool, window: &mut Window, cx: &mut App) -> (f32, f32) {
    let id: ElementId = id.into();
    let rm = sync_reduced_motion(cx);
    let scale_to = if focused || rm { 1.0 } else { 0.0 };
    let grow = transition_visual((id.clone(), "scale"), Visual::SHOWN.with_scale(scale_to), UNDERLINE_GROW, window, cx);
    let fade = transition_visual((id, "fade"), Visual::SHOWN.with_opacity(if focused { 1.0 } else { 0.0 }), UNDERLINE_FADE, window, cx);
    (grow.scale, fade.opacity)
}

/// `.icon .lucide-pin { rotate: 45deg; transition: rotate 150ms }` and `0deg` when pinned. None under reduced motion.
pub fn pin_turn(id: impl Into<ElementId>, pinned: bool, window: &mut Window, cx: &mut App) -> f32 {
    let target = Visual { rotate: if pinned { 0.0 } else { PIN_ANGLE }, ..Visual::SHOWN };
    transition_visual(id.into(), target, PIN_TURN, window, cx).rotate
}

/// `.earlier` opacity, 0 to 1 once the list is scrolled.
pub fn earlier_opacity(id: impl Into<ElementId>, shown: bool, window: &mut Window, cx: &mut App) -> f32 {
    transition_visual(id.into(), Visual::SHOWN.with_opacity(if shown { 1.0 } else { 0.0 }), EARLIER, window, cx).opacity
}

/// `.earlier` colour on hover.
pub fn earlier_color(id: impl Into<TransitionId>, hovered: bool, faint: Rgba, ink: Rgba, window: &mut Window, cx: &mut App) -> Rgba {
    transition_color(id, if hovered { ink } else { faint }, EARLIER, window, cx)
}

/// `tether-draw` on the edge line. It draws top down, and in reduced motion it is full height and fades in. Returns
/// `(height fraction, opacity)`.
pub fn edge(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> (f32, f32) {
    let v = keyframes(id.into(), &frames(Ease::Tether, [(0.0, 0.0f32), (1.0, 1.0f32)]), EDGE, false, Reduced::Same, window, cx);
    if sync_reduced_motion(cx) {
        (1.0, v)
    } else {
        (v, 1.0)
    }
}

/// The `unfold` clip: the child keeps its layout and shows only its top `frac`, as `clip-path: inset(0 0 100% 0)` does.
pub struct ClipWipe {
    frac: f32,
    child: AnyElement,
}

pub fn clip_wipe(frac: f32, child: impl IntoElement) -> ClipWipe {
    ClipWipe { frac: frac.clamp(0.0, 1.0), child: child.into_any_element() }
}

impl Element for ClipWipe {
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
        self.child.prepaint(window, cx);
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        if self.frac >= 1.0 {
            self.child.paint(window, cx);
            return;
        }
        let shown = Bounds::new(bounds.origin, size(bounds.size.width, bounds.size.height * self.frac));
        window.with_content_mask(Some(ContentMask { bounds: shown }), |window| self.child.paint(window, cx));
    }
}

/// `anchor-in`: the dotted underline of a fresh open anchor goes from transparent over 500ms `ease-out`.
pub const ANCHOR_IN: Motion = Motion::new(500, Ease::Settle);

pub fn anchor_in(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> f32 {
    keyframes(id.into(), &rise_from_zero(), ANCHOR_IN, false, Reduced::Same, window, cx)
}

/// `.q-mark { animation: ui-fade --dur-ink-in ease-out both }`. The end fill holds opacity 1, so the mark rests at 1
/// and its `opacity: 0.6` and hover rule never show.
pub const Q_MARK_IN: Motion = Motion::new(240, Ease::Settle);

pub fn q_mark_in(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> f32 {
    keyframes(id.into(), &rise_from_zero(), Q_MARK_IN, false, Reduced::Same, window, cx)
}

/// `.is-empty::before { animation: placeholder-in --dur-settle --ease-settle }`: the placeholder fades in from 0 each
/// time a block becomes empty, and has no end fill.
pub fn placeholder_in(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> f32 {
    keyframes(id.into(), &rise_from_zero(), SETTLE, false, Reduced::Same, window, cx)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use core::prelude::v1::test;

    use super::*;
    use crate::verify::probe::Rig;

    fn near(got: f32, want: f32, what: &str) {
        assert!((got - want).abs() < 2e-3, "{what}: got {got}, want {want}");
    }

    fn settle_at(reduced: bool, ms: &[u64]) -> Vec<(f32, f32)> {
        let mut rig = Rig::new(reduced, |w, cx| settle("t", w, cx));
        let mut out = vec![rig.frame()];
        let mut at = 0;
        for &m in ms {
            out.push(rig.at(m - at));
            at = m;
        }
        out
    }

    #[test]
    fn settle_rises_2px_over_200ms_ease_out_and_keeps_only_the_fade_when_reduced() {
        let got = settle_at(false, &[50, 100, 200]);
        for (i, ms) in [0.0f32, 50.0, 100.0, 200.0].into_iter().enumerate() {
            let want = Ease::Settle.sample(ms / 200.0);
            near(got[i].0, want, &format!("opacity at {ms}ms"));
            near(got[i].1, -2.0 * (1.0 - want), &format!("y at {ms}ms"));
        }
        let got = settle_at(true, &[100, 200]);
        near(got[0].0, 0.0, "reduced opacity at 0");
        near(got[1].0, Ease::Settle.sample(0.5), "reduced opacity at 100ms");
        assert!(got.iter().all(|(_, y)| *y == 0.0), "reduced motion does not travel");
        near(got[2].0, 1.0, "reduced opacity at the end");
    }

    #[test]
    fn unfold_wipes_top_down_over_340ms_and_fades_from_0_4() {
        for (reduced, ms) in [(false, 170u64), (false, 340), (true, 170)] {
            let mut rig = Rig::new(reduced, |w, cx| unfold("t", w, cx));
            let (w0, o0) = rig.frame();
            let (w, o) = rig.at(ms);
            let v = Ease::Step.sample(ms as f32 / 340.0);
            if reduced {
                near(w0, 1.0, "reduced has no clip");
                near(o0, 0.0, "reduced fades from 0");
                near(w, 1.0, "reduced clip at 170ms");
                near(o, v, "reduced opacity at 170ms");
            } else {
                near(w0, 0.0, "clip at 0");
                near(o0, 0.4, "opacity at 0");
                near(w, v, &format!("clip at {ms}ms"));
                near(o, 0.4 + 0.6 * v, &format!("opacity at {ms}ms"));
            }
        }
    }

    #[test]
    fn the_reply_composer_fades_in_over_180ms() {
        let mut rig = Rig::new(false, |w, cx| composer_in("t", w, cx));
        near(rig.frame(), 0.0, "start");
        near(rig.at(90), Ease::Settle.sample(0.5), "half");
        near(rig.at(90), 1.0, "end");
    }

    #[test]
    fn leaving_fades_and_drops_4px_over_200ms_only_where_the_settle_fill_does_not_hold_it() {
        for (variant, shows) in [(ThreadVariant::Inline, true), (ThreadVariant::Dialog, true), (ThreadVariant::Card, false), (ThreadVariant::Margin(super::super::thread_card::MarginSide::Right), false)] {
            let leaving = Rc::new(Cell::new(false));
            let flag = leaving.clone();
            let mut rig = Rig::new(false, move |w, cx| leave("t", variant, flag.get(), w, cx));
            assert_eq!(rig.frame(), (1.0, 0.0));
            leaving.set(true);
            rig.frame();
            let (o, y) = rig.at(100);
            let e = Ease::Settle.sample(0.5);
            if shows {
                near(o, 1.0 - e, &format!("{variant:?} opacity at 100ms"));
                near(y, 4.0 * e, &format!("{variant:?} y at 100ms"));
                let (o, y) = rig.at(100);
                near(o, 0.0, "opacity at 200ms");
                near(y, 4.0, "y at 200ms");
            } else {
                assert_eq!((o, y), (1.0, 0.0), "{variant:?} stays as drawn");
            }
        }
        let leaving = Rc::new(Cell::new(false));
        let flag = leaving.clone();
        let mut rig = Rig::new(true, move |w, cx| leave("t", ThreadVariant::Inline, flag.get(), w, cx));
        rig.frame();
        leaving.set(true);
        rig.frame();
        let (o, y) = rig.at(100);
        near(o, 1.0 - Ease::Settle.sample(0.5), "reduced opacity at 100ms");
        assert_eq!(y, 0.0, "reduced motion does not drop");
    }

    #[test]
    fn the_underline_grows_over_460ms_while_its_opacity_takes_180ms() {
        let focused = Rc::new(Cell::new(false));
        let flag = focused.clone();
        let mut rig = Rig::new(false, move |w, cx| underline("t", flag.get(), w, cx));
        assert_eq!(rig.frame(), (0.0, 0.0));
        focused.set(true);
        rig.frame();
        let (s, o) = rig.at(90);
        near(s, Ease::Reply.sample(90.0 / 460.0), "scale at 90ms");
        near(o, Ease::Settle.sample(0.5), "opacity at 90ms");
        let (s, o) = rig.at(90);
        near(s, Ease::Reply.sample(180.0 / 460.0), "scale at 180ms");
        near(o, 1.0, "opacity at 180ms");
        let (s, o) = rig.at(280);
        near(s, 1.0, "scale at 460ms");
        near(o, 1.0, "opacity at 460ms");
    }

    #[test]
    fn the_underline_is_full_width_when_reduced_and_only_its_opacity_moves() {
        let focused = Rc::new(Cell::new(false));
        let flag = focused.clone();
        let mut rig = Rig::new(true, move |w, cx| underline("t", flag.get(), w, cx));
        assert_eq!(rig.frame(), (1.0, 0.0));
        focused.set(true);
        rig.frame();
        let (s, o) = rig.at(90);
        near(s, 1.0, "scale");
        near(o, Ease::Settle.sample(0.5), "opacity at 90ms");
        focused.set(false);
        rig.frame();
        let (s, o) = rig.at(90);
        near(s, 1.0, "scale after blur");
        assert!(o < 1.0 && o > 0.0, "opacity is fading out: {o}");
    }

    #[test]
    fn the_pin_turns_45_degrees_over_150ms_and_not_at_all_when_reduced() {
        for reduced in [false, true] {
            let pinned = Rc::new(Cell::new(false));
            let flag = pinned.clone();
            let mut rig = Rig::new(reduced, move |w, cx| pin_turn("t", flag.get(), w, cx));
            near(rig.frame(), PIN_ANGLE, "unpinned rests at 45deg");
            pinned.set(true);
            rig.frame();
            let half = rig.at(75);
            if reduced {
                near(half, 0.0, "reduced snaps");
            } else {
                near(half, PIN_ANGLE * (1.0 - Ease::Ui.sample(0.5)), "turn at 75ms");
                near(rig.at(75), 0.0, "turn at 150ms");
            }
        }
    }

    #[test]
    fn the_earlier_pill_fades_over_200ms_ease_ui() {
        let shown = Rc::new(Cell::new(false));
        let flag = shown.clone();
        let mut rig = Rig::new(false, move |w, cx| earlier_opacity("t", flag.get(), w, cx));
        near(rig.frame(), 0.0, "hidden");
        shown.set(true);
        rig.frame();
        near(rig.at(100), Ease::Ui.sample(0.5), "opacity at 100ms");
        near(rig.at(100), 1.0, "opacity at 200ms");
    }

    #[test]
    fn the_edge_line_draws_700ms_after_640ms_and_fades_in_instead_when_reduced() {
        for reduced in [false, true] {
            let mut rig = Rig::new(reduced, |w, cx| edge("t", w, cx));
            let (h, a) = rig.frame();
            near(h, if reduced { 1.0 } else { 0.0 }, "height at 0");
            near(a, if reduced { 0.0 } else { 1.0 }, "alpha at 0");
            let (h, a) = rig.at(640);
            near(h, if reduced { 1.0 } else { 0.0 }, "height at the delay");
            near(a, if reduced { 0.0 } else { 1.0 }, "alpha at the delay");
            let v = Ease::Tether.sample(0.5);
            let (h, a) = rig.at(350);
            near(h, if reduced { 1.0 } else { v }, "height at 990ms");
            near(a, if reduced { v } else { 1.0 }, "alpha at 990ms");
            let (h, a) = rig.at(350);
            near(h, 1.0, "height at the end");
            near(a, 1.0, "alpha at the end");
        }
    }

    #[test]
    fn placeholder_anchor_and_q_mark_fade_in_from_zero() {
        let mut rig = Rig::new(false, |w, cx| (placeholder_in("p", w, cx), anchor_in("a", w, cx), q_mark_in("q", w, cx)));
        assert_eq!(rig.frame(), (0.0, 0.0, 0.0));
        let (p, a, q) = rig.at(120);
        near(p, Ease::Settle.sample(120.0 / 200.0), "placeholder at 120ms");
        near(a, Ease::Settle.sample(120.0 / 500.0), "anchor underline at 120ms");
        near(q, Ease::Settle.sample(0.5), "q mark at 120ms");
        let (p, a, q) = rig.at(400);
        near(p, 1.0, "placeholder at 520ms");
        near(a, 1.0, "anchor at 520ms");
        near(q, 1.0, "q mark at 520ms");
    }
}
