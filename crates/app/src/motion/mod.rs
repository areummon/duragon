//! `motion::*` is the one animation API. Raw `with_animation` is banned outside this module (clippy.toml).
//!
//! Every function here honours reduced motion through `App::reduce_motion`, which gpui-base seeds from the platform
//! (`gpui_base::reduce_motion`). The rule is spec 2.5: opacity keeps its timing, anything that travels, grows, wipes
//! or turns snaps to its end.
//!
//! Which function:
//! - a state change (hover, press, a drawer opening): [`transition_visual`];
//! - mount and unmount (menus, dialogs, toasts, unfolding blocks): [`presence`];
//! - a multi-frame effect (blot splat, breathe, voice bars): [`keyframes`].
mod ease;
mod keyed;
mod reflow;
mod reveal_box;
pub mod scroll;
mod scale_box;
#[cfg(test)]
pub(crate) mod testkit;
pub mod tokens;

use std::time::Duration;

use gpui_kit::base::motion::{self as base, Interpolate, Keyframe, Keyframes, MotionStatus, Timing, Transition};
pub use gpui_kit::base::motion::TransitionId;
use gpui_kit::base::motion::{IterationCount, MotionPhase, ReducedMotion, SignedDuration};
use gpui_kit::*;

pub use ease::{Bezier, Ease};
pub use keyed::{on_switch, reset_switches};
pub use reflow::{Reflow, ReflowItem, ReflowRow};
pub use reveal_box::{reveal_box, RevealBox};
pub use scale_box::{scale_box, ScaleBox};

/// One transition's timing: duration, delay and curve.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Motion {
    pub ms: u32,
    pub delay_ms: u32,
    pub ease: Ease,
}

impl Motion {
    pub const fn new(ms: u32, ease: Ease) -> Self {
        Self { ms, delay_ms: 0, ease }
    }

    pub const fn delay(mut self, ms: u32) -> Self {
        self.delay_ms = ms;
        self
    }

    fn transition(self, reduced: ReducedMotion) -> Transition {
        Transition::new(Duration::from_millis(self.ms as u64))
            .delay(SignedDuration::positive(Duration::from_millis(self.delay_ms as u64)))
            .easing(self.ease.easing())
            .reduced_motion(reduced)
    }
}

/// One visual state of an element: what `VisualExt::visual` draws.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Visual {
    pub opacity: f32,
    pub offset: Point<Pixels>,
    pub scale: f32,
    /// Radians. Drawn only on svg icons (`Transformation::rotate`); a div cannot rotate in gpui.
    pub rotate: f32,
    /// Unfold height, 0..=1.
    pub reveal: f32,
}

impl Visual {
    pub const SHOWN: Visual = Visual { opacity: 1.0, offset: Point { x: Pixels::ZERO, y: Pixels::ZERO }, scale: 1.0, rotate: 0.0, reveal: 1.0 };
    pub const HIDDEN: Visual = Visual { opacity: 0.0, ..Self::SHOWN };

    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    pub fn with_offset(mut self, x: f32, y: f32) -> Self {
        self.offset = point(px(x), px(y));
        self
    }

    pub fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub fn with_reveal(mut self, reveal: f32) -> Self {
        self.reveal = reveal;
        self
    }

    fn spatial(&self) -> Spatial {
        Spatial { offset: self.offset, scale: self.scale, rotate: self.rotate, reveal: self.reveal }
    }
}

/// The parts of a [`Visual`] that travel, grow, turn or wipe. These snap under reduced motion.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Spatial {
    offset: Point<Pixels>,
    scale: f32,
    rotate: f32,
    reveal: f32,
}

impl Interpolate for Spatial {
    fn interpolate(&self, to: &Self, t: f32) -> Self {
        let f = |a: f32, b: f32| a + (b - a) * t;
        Spatial {
            offset: point(px(f(f32::from(self.offset.x), f32::from(to.offset.x))), px(f(f32::from(self.offset.y), f32::from(to.offset.y)))),
            scale: f(self.scale, to.scale),
            rotate: f(self.rotate, to.rotate),
            reveal: f(self.reveal, to.reveal),
        }
    }
}

/// Moves toward `target` by `m` (spec 2.3). The first call adopts `target`. Interrupted, it continues from where it
/// is, and a reversal is shortened as CSS does. Under reduced motion the opacity keeps its timing and everything
/// spatial jumps.
#[allow(clippy::disallowed_methods)]
pub fn transition_visual(id: impl Into<TransitionId>, target: Visual, m: Motion, window: &mut Window, cx: &mut App) -> Visual {
    let _ = crate::theme::sync_reduced_motion(cx);
    let m = snap_while_switching(m, cx);
    let id: TransitionId = id.into();
    let opacity = base::transition((id.clone(), "opacity"), target.opacity, m.transition(ReducedMotion::Continue), window, cx);
    let spatial = base::transition((id.clone(), "spatial"), target.spatial(), m.transition(ReducedMotion::Finish), window, cx);
    let v = Visual { opacity, offset: spatial.offset, scale: spatial.scale, rotate: spatial.rotate, reveal: spatial.reveal };
    record(&id, &v);
    v
}

fn record<T: Clone + 'static>(_id: &TransitionId, _value: &T) {
    #[cfg(feature = "test-support")]
    probe::record(_id, _value);
}

/// A plain number moving toward `target` by `m`, for a CSS transition that reduced motion does not override (a width
/// or level bar that carries data). The first call adopts `target`.
#[allow(clippy::disallowed_methods)]
pub fn transition_value(id: impl Into<TransitionId>, target: f32, m: Motion, window: &mut Window, cx: &mut App) -> f32 {
    let _ = crate::theme::sync_reduced_motion(cx);
    let m = snap_while_switching(m, cx);
    base::transition((id.into(), "value"), target, m.transition(ReducedMotion::Continue), window, cx)
}

/// Press scale (spec 2.3): animates toward `pressed_scale` (e.g. 0.97) while pressed and back to 1.0 on release.
/// Under reduced motion press scales are removed completely (spec 2.5), so the target stays 1.0.
pub fn press_scale(id: impl Into<TransitionId>, pressed: bool, pressed_scale: f32, m: Motion, window: &mut Window, cx: &mut App) -> f32 {
    let reduced = crate::theme::sync_reduced_motion(cx);
    let target = if pressed && !reduced { pressed_scale } else { 1.0 };
    transition_visual(id, Visual::SHOWN.with_scale(target), m, window, cx).scale
}

/// The frame that paints a light/dark switch has transitions off (master `[data-switching] { transition: none }`):
/// state changes adopt their targets. Mount and unmount transitions and keyframes are animations and keep running.
fn snap_while_switching(m: Motion, cx: &App) -> Motion {
    if crate::theme::switching(cx) {
        Motion { ms: 0, delay_ms: 0, ..m }
    } else {
        m
    }
}

/// How an entrance and its exit look. Exits run the same curve toward hidden (spec 2.4).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Enter {
    /// `rise(y, scale, ms)`: `quintOut`; opacity t, translateY((1-t)*y), scale s+(1-s)t. Exits in at most 140ms.
    Rise { y: f32, scale: f32, ms: u32 },
    /// `pop(ms, from)`: `ease-step`; opacity t, scale from+(1-from)t. Exits in 140ms.
    Pop { from: f32, ms: u32 },
    /// `veil(ms)`: `ease-step` opacity.
    Veil { ms: u32 },
    /// `unfold(ms)`: `quintOut` height and opacity. Instant under reduced motion.
    Unfold { ms: u32 },
    Fade(Motion),
    Instant,
}

impl Enter {
    fn motion(self, entering: bool) -> Motion {
        match self {
            Enter::Rise { ms, .. } => Motion::new(if entering { ms } else { ms.min(140) }, Ease::QuintOut),
            Enter::Pop { ms, .. } => Motion::new(if entering { ms } else { 140 }, Ease::Step),
            Enter::Veil { ms } => Motion::new(ms, Ease::Step),
            Enter::Unfold { ms } => Motion::new(ms, Ease::QuintOut),
            Enter::Fade(m) => m,
            Enter::Instant => Motion::new(0, Ease::Linear),
        }
    }

    /// The visual at progress `t` (0 hidden, 1 shown), before reduced motion.
    pub fn visual(self, t: f32) -> Visual {
        let shown = Visual::SHOWN;
        match self {
            Enter::Rise { y, scale, .. } => Visual { opacity: t, offset: point(px(0.), px((1.0 - t) * y)), scale: scale + (1.0 - scale) * t, ..shown },
            Enter::Pop { from, .. } => Visual { opacity: t, scale: from + (1.0 - from) * t, ..shown },
            Enter::Veil { .. } | Enter::Fade(_) => Visual { opacity: t, ..shown },
            Enter::Unfold { .. } => Visual { opacity: t, reveal: t, ..shown },
            Enter::Instant => if t > 0.0 { shown } else { Visual::HIDDEN },
        }
    }
}

#[derive(Clone, Copy)]
struct PresenceState {
    from: f32,
    present: bool,
    since: std::time::Instant,
    duration: Duration,
}

fn presence_key(id: TransitionId) -> ElementId {
    ElementId::NamedChild(ElementId::from(id).into(), "__motion-presence".into())
}

/// Whether [`presence`] under `id` still draws: it is shown, or its exit has not finished. A caller that builds the
/// content only while open asks this to keep building it through the exit.
pub fn presence_live(id: impl Into<TransitionId>, window: &mut Window, cx: &mut App) -> bool {
    let now = cx.background_executor().now();
    let state = window.use_keyed_state(presence_key(id.into()), cx, |_, _| PresenceState { from: 0.0, present: false, since: now, duration: Duration::ZERO });
    let s = *state.read(cx);
    s.present || now.saturating_duration_since(s.since) < s.duration
}

/// Mount and unmount with JS-transition semantics. `None` means unmounted: render nothing. While `Some`, draw the
/// element with `.visual(...)`. An interrupted reversal runs from the current eased progress with duration scaled by
/// the remaining distance (`duration * |target - current|`), matching Svelte 5.
pub fn presence(id: impl Into<TransitionId>, present: bool, enter: Enter, window: &mut Window, cx: &mut App) -> Option<Visual> {
    let id: TransitionId = id.into();
    let v = presence_visual(id.clone(), present, enter, false, window, cx);
    record(&id, &v);
    v
}

/// [`presence`] for a block whose transition is local (`{#if}` inside a parent that mounts with it): the first call
/// adopts `present` as it is, and only a change after that plays.
pub fn presence_local(id: impl Into<TransitionId>, present: bool, enter: Enter, window: &mut Window, cx: &mut App) -> Option<Visual> {
    let id: TransitionId = id.into();
    let v = presence_visual(id.clone(), present, enter, true, window, cx);
    record(&id, &v);
    v
}

fn presence_visual(id: TransitionId, present: bool, enter: Enter, adopt_first: bool, window: &mut Window, cx: &mut App) -> Option<Visual> {
    let key = presence_key(id);
    let now = cx.background_executor().now();
    // Never shown yet: already finished hiding, so a closed element mounts nothing.
    let long_ago = now.checked_sub(Duration::from_secs(3600)).unwrap_or(now);
    let state = window.use_keyed_state(key, cx, |_, _| PresenceState { from: if adopt_first && present { 1.0 } else { 0.0 }, present: adopt_first && present, since: long_ago, duration: Duration::ZERO });
    let reduced = crate::theme::sync_reduced_motion(cx);
    let full_duration = |entering: bool| -> Duration {
        let m = enter.motion(entering);
        if reduced && matches!(enter, Enter::Unfold { .. }) {
            Duration::ZERO
        } else {
            Duration::from_millis(m.ms as u64)
        }
    };
    let value_at = |s: &PresenceState, ease: Ease, now: std::time::Instant| {
        let target = if s.present { 1.0 } else { 0.0 };
        let p = if s.duration.is_zero() {
            1.0
        } else {
            (now.saturating_duration_since(s.since).as_secs_f32() / s.duration.as_secs_f32()).clamp(0.0, 1.0)
        };
        (s.from + (target - s.from) * ease.sample(p), p)
    };
    let mut s = *state.read(cx);
    if s.present != present {
        let prev_ease = enter.motion(s.present).ease;
        let (v, _) = value_at(&s, prev_ease, now);
        let target = if present { 1.0 } else { 0.0 };
        let distance = (target - v).abs().clamp(0.0, 1.0);
        let duration = full_duration(present).mul_f32(distance);
        s = PresenceState { from: v, present, since: now, duration };
        state.update(cx, |st, _| *st = s);
    } else if reduced && matches!(enter, Enter::Unfold { .. }) {
        s.duration = Duration::ZERO;
    }
    let ease = enter.motion(s.present).ease;
    let (t, p) = value_at(&s, ease, now);
    if p < 1.0 {
        window.request_animation_frame();
    }
    if !present && p >= 1.0 {
        return None;
    }
    let mut v = enter.visual(t);
    if reduced {
        let keep = v.opacity;
        v = Visual { opacity: keep, ..Visual::SHOWN };
    }
    Some(v)
}

/// What a keyframe animation does under reduced motion (spec 2.5 redefines most as opacity only or static).
pub enum Reduced<T> {
    /// Play unchanged. For opacity-only keyframes.
    Same,
    /// Hold this value for the whole animation.
    Value(T),
    /// Play these frames in place of the full ones, with the same timing.
    Frames(Keyframes<T>),
}

/// Builds frames where `ease` shapes every segment, as CSS `animation-timing-function` does.
pub fn frames<T: Interpolate>(ease: Ease, frames: impl IntoIterator<Item = (f32, T)>) -> Keyframes<T> {
    Keyframes::try_new(frames.into_iter().map(|(offset, value)| Keyframe::new(offset, value).ease(ease.easing()))).expect("valid keyframes")
}

/// Plays `frames` over `m`, once or forever. The id owns the start time: to replay, change the id.
pub fn keyframes<T: Interpolate + Clone + 'static>(
    id: impl Into<TransitionId>,
    frames: &Keyframes<T>,
    m: Motion,
    repeat: bool,
    reduced: Reduced<T>,
    window: &mut Window,
    cx: &mut App,
) -> T {
    let id: TransitionId = id.into();
    let v = match (crate::theme::sync_reduced_motion(cx), reduced) {
        (false, _) | (true, Reduced::Same) => play(id.clone(), frames, m, repeat, window, cx),
        (true, Reduced::Value(v)) => v,
        (true, Reduced::Frames(alt)) => play(id.clone(), &alt, m, repeat, window, cx),
    };
    record(&id, &v);
    v
}

#[allow(clippy::disallowed_methods)]
fn play<T: Interpolate + Clone + 'static>(id: TransitionId, frames: &Keyframes<T>, m: Motion, repeat: bool, window: &mut Window, cx: &mut App) -> T {
    let mut timing = Timing::new(Duration::from_millis(m.ms as u64)).delay(SignedDuration::positive(Duration::from_millis(m.delay_ms as u64)));
    if repeat {
        timing = timing.iterations(IterationCount::Infinite);
    }
    let key: ElementId = ElementId::NamedChild(ElementId::from(id).into(), "__motion-keyframes".into());
    let now = cx.background_executor().now();
    let started = window.use_keyed_state(key, cx, |_, _| now);
    let elapsed = now.saturating_duration_since(*started.read(cx));
    let sample = timing.sample(elapsed);
    if !matches!(sample.phase, MotionPhase::After) {
        window.request_animation_frame();
    }
    frames.sample(sample.directed_progress)
}


/// The last value each keyed motion drew, by its id as text (`ElementId`'s `Display`), so tests can sample motion
/// over time.
#[cfg(feature = "test-support")]
pub mod probe {
    use std::any::Any;
    use std::cell::RefCell;
    use std::collections::HashMap;

    thread_local! {
        static SEEN: RefCell<HashMap<String, Box<dyn Any>>> = RefCell::new(HashMap::new());
    }

    pub(super) fn record<T: Clone + 'static>(id: &super::TransitionId, value: &T) {
        let key = gpui_kit::ElementId::from(id.clone()).to_string();
        let key = key.strip_suffix("-__base-transition-state").map(String::from).unwrap_or(key);
        SEEN.with(|s| s.borrow_mut().insert(key, Box::new(value.clone())));
    }

    /// The ids that have drawn, for finding the one a test wants.
    pub fn keys() -> Vec<String> {
        SEEN.with(|s| s.borrow().keys().cloned().collect())
    }

    /// What the motion keyed `id` drew last, if it drew a `T`.
    pub fn get<T: Clone + 'static>(id: &str) -> Option<T> {
        SEEN.with(|s| s.borrow().get(id).and_then(|v| v.downcast_ref::<T>()).cloned())
    }
}

/// Draws an element in a [`Visual`] state.
pub trait VisualExt: IntoElement + Sized {
    /// Opacity and offset always. Scale needs the content authored in rems (see [`ScaleBox`]). `id` keys the measuring
    /// state of the scale and reveal wrappers.
    fn visual(self, id: impl Into<ElementId>, v: Visual) -> AnyElement {
        self.visual_with_origin(id, v, point(0.5, 0.5))
    }

    /// Like [`VisualExt::visual`], pinning scale around `origin` (0..=1 in each axis, e.g. `(0.0, 0.0)` for top-left).
    /// Always keeps `RevealBox` and `ScaleBox` mounted (both fast-path at identity `1.0`) so child
    /// `GlobalElementId` paths never shift mid-click as an entrance or press animation settles.
    fn visual_with_origin(self, id: impl Into<ElementId>, v: Visual, origin: Point<f32>) -> AnyElement {
        let id: ElementId = id.into();
        let el = reveal_box((id.clone(), "reveal"), v.reveal, self).into_any_element();
        let el = scale_box((id, "scale"), v.scale, el).origin(origin.x, origin.y).into_any_element();
        div().relative().left(v.offset.x).top(v.offset.y).opacity(v.opacity).child(el).into_any_element()
    }
}

impl<T: IntoElement> VisualExt for T {}

/// Whether a status still needs frames. Exposed for the tests.
pub fn running(status: MotionStatus) -> bool {
    matches!(status, MotionStatus::Delayed | MotionStatus::Running)
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Srgb([f32; 4]);

impl Interpolate for Srgb {
    fn interpolate(&self, to: &Self, t: f32) -> Self {
        Srgb(std::array::from_fn(|i| self.0[i] + (to.0[i] - self.0[i]) * t))
    }
}

/// A colour that moves to `target` by `m`. Colour changes keep their timing under reduced motion (spec 2.5).
#[allow(clippy::disallowed_methods)]
pub fn transition_color(id: impl Into<TransitionId>, target: Rgba, m: Motion, window: &mut Window, cx: &mut App) -> Rgba {
    let m = snap_while_switching(m, cx);
    let id: TransitionId = id.into();
    let v = base::transition(id.clone(), Srgb([target.r, target.g, target.b, target.a]), m.transition(ReducedMotion::Continue), window, cx).0;
    let c = Rgba { r: v[0], g: v[1], b: v[2], a: v[3] };
    record(&id, &c);
    c
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::{px, AnyWindowHandle, HeadlessAppContext};

    use super::*;
    use crate::verify::harness::bare;
    // gpui_kit exports its own `test` macro, which the glob would otherwise put in front of the built-in one.
    use core::prelude::v1::test;

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Kind {
        Rise,
        Pop,
        Unfold,
        Drawer,
        Press,
    }

    const RISE: Enter = Enter::Rise { y: 4.0, scale: 0.97, ms: 180 };
    const POP: Enter = Enter::Pop { from: 0.98, ms: 200 };
    const UNFOLD: Enter = Enter::Unfold { ms: 260 };

    struct Probe {
        kind: Kind,
        open: Rc<Cell<bool>>,
        out: Rc<Cell<Option<Visual>>>,
    }

    impl Render for Probe {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let open = self.open.get();
            let seen = match self.kind {
                Kind::Rise => presence("probe", open, RISE, window, cx),
                Kind::Pop => presence("probe", open, POP, window, cx),
                Kind::Unfold => presence("probe", open, UNFOLD, window, cx),
                Kind::Drawer => {
                    let target = if open { Visual::SHOWN } else { Visual::HIDDEN.with_offset(-24., 0.) };
                    Some(transition_visual("probe", target, tokens::DRAWER, window, cx))
                }
                Kind::Press => {
                    let s = press_scale("probe", open, 0.97, tokens::PRESS, window, cx);
                    Some(Visual::SHOWN.with_scale(s))
                }
            };
            self.out.set(seen);
            div().size_full()
        }
    }

    struct Rig {
        cx: HeadlessAppContext,
        window: AnyWindowHandle,
        open: Rc<Cell<bool>>,
        out: Rc<Cell<Option<Visual>>>,
    }

    impl Rig {
        fn new(kind: Kind, reduced: bool) -> Rig {
            let mut cx = bare();
            cx.update(|cx| cx.set_reduce_motion(reduced));
            let (open, out) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(None)));
            let probe = Probe { kind, open: open.clone(), out: out.clone() };
            let window = cx.open_window(gpui_kit::size(px(200.), px(100.)), |_, cx| cx.new(|_| probe)).expect("window").into();
            let mut rig = Rig { cx, window, open, out };
            rig.frame();
            rig
        }

        fn frame(&mut self) -> Option<Visual> {
            self.cx.update_window(self.window, |_, window, _| window.refresh()).unwrap();
            self.cx.capture_screenshot(self.window).expect("frame");
            self.out.get()
        }

        /// The visual when the motion has run `ms` of the way in, drawn once the clock reaches it.
        fn at(&mut self, ms: u64) -> Option<Visual> {
            self.cx.advance_clock(Duration::from_millis(ms));
            self.frame()
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 2e-3
    }

    /// Samples one motion at 0, 50% and 100% of `ms`, as it enters and as it leaves.
    fn samples(kind: Kind, reduced: bool, ms: u64) -> [Visual; 3] {
        let mut rig = Rig::new(kind, reduced);
        rig.open.set(true);
        let start = rig.frame().expect("mounted when opened");
        let half = rig.at(ms / 2).expect("mounted at half");
        let end = rig.at(ms - ms / 2).expect("mounted at the end");
        [start, half, end]
    }

    fn assert_visual(label: &str, got: Visual, opacity: f32, y: f32, scale: f32, reveal: f32) {
        assert!(
            close(got.opacity, opacity) && close(f32::from(got.offset.y), y) && close(got.scale, scale) && close(got.reveal, reveal),
            "{label}: got opacity {} y {} scale {} reveal {}, want {opacity} {y} {scale} {reveal}",
            got.opacity,
            f32::from(got.offset.y),
            got.scale,
            got.reveal,
        );
    }

    #[test]
    fn rise_runs_quint_out_and_snaps_its_travel_under_reduced_motion() {
        let q = Ease::QuintOut.sample(0.5);
        let [a, b, c] = samples(Kind::Rise, false, 180);
        assert_visual("rise 0%", a, 0.0, 4.0, 0.97, 1.0);
        assert_visual("rise 50%", b, q, (1.0 - q) * 4.0, 0.97 + 0.03 * q, 1.0);
        assert_visual("rise 100%", c, 1.0, 0.0, 1.0, 1.0);
        let [a, b, c] = samples(Kind::Rise, true, 180);
        assert_visual("rise 0% reduced", a, 0.0, 0.0, 1.0, 1.0);
        assert_visual("rise 50% reduced", b, q, 0.0, 1.0, 1.0);
        assert_visual("rise 100% reduced", c, 1.0, 0.0, 1.0, 1.0);
    }

    #[test]
    fn rise_leaves_in_at_most_140ms() {
        let q = Ease::QuintOut.sample(0.5);
        let mut rig = Rig::new(Kind::Rise, false);
        rig.open.set(true);
        rig.frame();
        rig.at(180);
        rig.open.set(false);
        assert_visual("rise exit starts shown", rig.frame().unwrap(), 1.0, 0.0, 1.0, 1.0);
        let mid = rig.at(70).unwrap();
        assert!(close(mid.opacity, 1.0 - q), "exit at half of 140ms: {}", mid.opacity);
        assert!(rig.at(70).is_none(), "unmounted when the 140ms exit ends");
    }

    #[test]
    fn pop_runs_ease_step_in_and_leaves_in_140ms() {
        let s = Ease::Step.sample(0.5);
        let [a, b, c] = samples(Kind::Pop, false, 200);
        assert_visual("pop 0%", a, 0.0, 0.0, 0.98, 1.0);
        assert_visual("pop 50%", b, s, 0.0, 0.98 + 0.02 * s, 1.0);
        assert_visual("pop 100%", c, 1.0, 0.0, 1.0, 1.0);
        let [a, b, c] = samples(Kind::Pop, true, 200);
        assert_visual("pop 0% reduced", a, 0.0, 0.0, 1.0, 1.0);
        assert_visual("pop 50% reduced", b, s, 0.0, 1.0, 1.0);
        assert_visual("pop 100% reduced", c, 1.0, 0.0, 1.0, 1.0);

        let mut rig = Rig::new(Kind::Pop, false);
        rig.open.set(true);
        rig.frame();
        rig.at(200);
        rig.open.set(false);
        assert_visual("pop exit starts shown", rig.frame().unwrap(), 1.0, 0.0, 1.0, 1.0);
        let mid = rig.at(70).unwrap();
        assert!(close(mid.opacity, 1.0 - s), "exit at half of 140ms: {}", mid.opacity);
        assert!(rig.at(70).is_none(), "unmounted when the 140ms exit ends");
    }

    #[test]
    fn unfold_grows_by_quint_out_and_is_instant_under_reduced_motion() {
        let q = Ease::QuintOut.sample(0.5);
        let [a, b, c] = samples(Kind::Unfold, false, 260);
        assert_visual("unfold 0%", a, 0.0, 0.0, 1.0, 0.0);
        assert_visual("unfold 50%", b, q, 0.0, 1.0, q);
        assert_visual("unfold 100%", c, 1.0, 0.0, 1.0, 1.0);
        let [a, b, c] = samples(Kind::Unfold, true, 260);
        for (label, v) in [("0%", a), ("50%", b), ("100%", c)] {
            assert_visual(&format!("unfold {label} reduced"), v, 1.0, 0.0, 1.0, 1.0);
        }
    }

    #[test]
    fn drawer_slides_in_380ms_and_keeps_only_the_fade_under_reduced_motion() {
        let d = Ease::Drawer.sample(0.5);
        let [a, b, c] = samples(Kind::Drawer, false, 380);
        assert_visual("drawer 0%", a, 0.0, 0.0, 1.0, 1.0);
        assert!(close(f32::from(a.offset.x), -24.0), "drawer starts 24px away: {:?}", a.offset);
        assert!(close(b.opacity, d) && close(f32::from(b.offset.x), -24.0 * (1.0 - d)), "drawer 50%: {b:?}");
        assert!(close(c.opacity, 1.0) && close(f32::from(c.offset.x), 0.0), "drawer 100%: {c:?}");
        let [a, b, c] = samples(Kind::Drawer, true, 380);
        assert!(close(a.opacity, 0.0) && close(f32::from(a.offset.x), 0.0), "drawer 0% reduced: {a:?}");
        assert!(close(b.opacity, d) && close(f32::from(b.offset.x), 0.0), "drawer 50% reduced: {b:?}");
        assert!(close(c.opacity, 1.0) && close(f32::from(c.offset.x), 0.0), "drawer 100% reduced: {c:?}");
    }

    #[test]
    fn a_closed_presence_mounts_nothing() {
        for kind in [Kind::Rise, Kind::Pop, Kind::Unfold] {
            let mut rig = Rig::new(kind, false);
            assert!(rig.frame().is_none(), "{kind:?} closed at mount");
        }
    }

    #[test]
    fn interrupted_reversal_shortens_duration_proportionally() {
        // Cut a 180ms quintOut rise at 30% (54ms): eased progress is 1 - 0.7^5 = 0.83193.
        // The exit is capped at 140ms, so it reverses over 140 * 0.83193 = 116.5ms.
        let mut rig = Rig::new(Kind::Rise, false);
        rig.open.set(true);
        rig.frame();
        let cut = rig.at(54).expect("mounted at 54ms");
        let expected_v = Ease::QuintOut.sample(54.0 / 180.0);
        assert!(close(cut.opacity, expected_v), "opacity at 30%: got {}, want {expected_v}", cut.opacity);

        rig.open.set(false);
        let rev_start = rig.frame().expect("still mounted at reversal start");
        assert!(close(rev_start.opacity, expected_v), "reversal starts from current eased progress");

        let still_there = rig.at(110);
        assert!(still_there.is_some(), "expected still mounted at 110ms of ~116ms reversal");

        let gone = rig.at(10);
        assert!(gone.is_none(), "expected unmounted at 120ms, got {gone:?}");
    }

    #[test]
    fn press_scale_animates_normally_and_stays_identity_under_reduced_motion() {
        let s = Ease::Step.sample(0.5);
        let [a, b, c] = samples(Kind::Press, false, 160);
        assert_visual("press 0%", a, 1.0, 0.0, 1.0, 1.0);
        assert_visual("press 50%", b, 1.0, 0.0, 1.0 - 0.03 * s, 1.0);
        assert_visual("press 100%", c, 1.0, 0.0, 0.97, 1.0);

        let [a, b, c] = samples(Kind::Press, true, 160);
        for (label, v) in [("0%", a), ("50%", b), ("100%", c)] {
            assert_visual(&format!("press {label} reduced"), v, 1.0, 0.0, 1.0, 1.0);
        }
    }

    #[test]
    fn reduced_motion_override_and_live_refresh_reach_motion() {
        // 1. DURAGON_REDUCED_MOTION path: install_with_reduced_override(..., true) sets both Theme.reduced_motion and motion.
        let mut cx = bare();
        cx.update(|cx| crate::theme::install_with_reduced_override(cx, crate::theme::ThemeInputs::default(), true));
        assert!(cx.update(|cx| crate::theme::theme(cx).reduced_motion));
        let (open, out) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(None)));
        let probe = Probe { kind: Kind::Rise, open: open.clone(), out: out.clone() };
        let window: AnyWindowHandle = cx.open_window(gpui_kit::size(px(200.), px(100.)), |_, cx| cx.new(|_| probe)).expect("window").into();
        let mut rig = Rig { cx, window, open, out };
        rig.frame();
        rig.open.set(true);
        let v = rig.frame().expect("mounted");
        assert_visual("override rise 0%", v, 0.0, 0.0, 1.0, 1.0);

        // 2. Live change on App::reduce_motion refreshes Theme.reduced_motion and affects motion.
        let mut rig = Rig::new(Kind::Rise, false);
        assert!(!rig.cx.update(|cx| crate::theme::theme(cx).reduced_motion));
        rig.cx.update(|cx| cx.set_reduce_motion(true));
        assert!(rig.cx.update(|cx| crate::theme::theme(cx).reduced_motion));
        rig.open.set(true);
        let v = rig.frame().expect("mounted");
        assert_visual("refreshed rise 0%", v, 0.0, 0.0, 1.0, 1.0);
        assert!(rig.cx.update(|cx| cx.global::<crate::theme::ThemeState>().current().reduced_motion));
    }
}

#[cfg(test)]
mod value_tests {
    use core::prelude::v1::test;

    use super::testkit::{assert_close, Rig};
    use super::*;

    fn samples(reduced: bool, ms: u32) -> [f32; 4] {
        let mut rig = Rig::new(reduced, move |open, window, cx| transition_value("probe", if open { 1.0 } else { 0.0 }, Motion::new(ms, Ease::Linear), window, cx));
        rig.quartiles(true, ms as u64, |v| *v)
    }

    /// `ListeningPill.svelte:43` (90ms) and `VoicePage.svelte:337` (120ms): linear, and not removed by reduced motion.
    #[test]
    fn a_data_bar_moves_linearly_and_keeps_its_timing_under_reduced_motion() {
        for ms in [90u32, 120] {
            let want = [0.0, 0.25, 0.5, 1.0];
            assert_close(&format!("{ms}ms"), &samples(false, ms), &want);
            assert_close(&format!("{ms}ms rm"), &samples(true, ms), &want);
        }
    }
}
