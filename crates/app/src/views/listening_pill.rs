//! Floating listening indicator (`src/lib/components/ListeningPill.svelte`, spec 4.1).
//!
//! Replaces the bottom-right voice hint while push-to-talk or hands-free listening is active.
//! When idle (`VoiceMode::Off` and exit transition finished), returns `None` so zero animation
//! frames are requested.
use gpui_kit::base::motion::Keyframes;
use gpui_kit::*;

use crate::motion::{frames, keyframes, presence, transition_visual, Ease, Enter, Motion, Reduced, Visual, VisualExt};
use crate::state::{Models, VoiceMode, LEVEL_BARS};
use crate::theme::{theme, Theme, ThemeState};
use crate::verify::test_id::{TestId, TestIdExt};

fn voice_bar_frames() -> Keyframes<f32> {
    frames(Ease::InOut, [(0.0, 0.25_f32), (0.5, 1.0_f32), (1.0, 0.25_f32)])
}

/// Renders the floating listening pill when active (or exiting), returning `None` when idle.
pub fn render_listening_pill(
    mode: VoiceMode,
    last_mode: VoiceMode,
    levels: [f32; LEVEL_BARS],
    t: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let active = mode != VoiceMode::Off;
    let vis = presence("listening-pill", active, Enter::Rise { y: 4.0, scale: 1.0, ms: 160 }, window, cx)?;

    let shown_mode = if active { mode } else { last_mode };
    let label = if shown_mode == VoiceMode::Hands { "Listening, hands-free" } else { "Listening" };
    let bars_idle = levels.iter().copied().fold(0.0_f32, f32::max) < 0.02;
    let bar_keyframes = bars_idle.then(voice_bar_frames);

    const IDLE_IDS: [&str; LEVEL_BARS] = ["voice-bar-0", "voice-bar-1", "voice-bar-2", "voice-bar-3", "voice-bar-4"];
    const LEVEL_IDS: [&str; LEVEL_BARS] = ["voice-bar-lvl-0", "voice-bar-lvl-1", "voice-bar-lvl-2", "voice-bar-lvl-3", "voice-bar-lvl-4"];

    let mut bars = div().flex().items_center().gap(px(2.)).h(px(14.));
    for (i, &level) in levels.iter().enumerate() {
        let scale_y = if let Some(ref kf) = bar_keyframes {
            keyframes(
                IDLE_IDS[i],
                kf,
                Motion::new(900, Ease::InOut).delay(i as u32 * 110),
                true,
                Reduced::Value(0.6),
                window,
                cx,
            )
        } else {
            let target = 0.2 + 0.8 * level.clamp(0.0, 1.0);
            transition_visual(
                LEVEL_IDS[i],
                Visual::SHOWN.with_reveal(target),
                Motion::new(90, Ease::Linear),
                window,
                cx,
            )
            .reveal
        };
        bars = bars.child(
            div()
                .w(px(2.))
                .h(px(14.0 * scale_y))
                .rounded(px(1.))
                .bg(t.c.riddle),
        );
    }

    let pill = div()
        .test_id(TestId::ListeningPill)
        .flex()
        .items_center()
        .gap(px(9.))
        .h(px(30.))
        .pl(px(12.))
        .pr(px(14.))
        .border_1()
        .border_color(t.c.rule)
        .rounded_full()
        .bg(t.c.paper)
        .text_size(px(12.5))
        .line_height(relative(1.0))
        .text_color(t.c.graphite)
        .child(bars)
        .child(label);

    Some(
        div()
            .absolute()
            .right(px(24.))
            .bottom(px(20.))
            .child(pill.visual("listening-pill-vis", vis))
            .into_any_element(),
    )
}

/// The pill as its own view, so the ~20 mic-level events a second redraw only this and not the workspace.
pub struct ListeningPillView {
    last_mode: VoiceMode,
    mounted: bool,
}

impl ListeningPillView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        cx.observe(&models.voice, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.mic, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        Self { last_mode: VoiceMode::Hold, mounted: false }
    }

    pub fn mounted(&self) -> bool {
        self.mounted
    }
}

impl Render for ListeningPillView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let models = Models::get(cx).clone();
        let mode = models.voice.read(cx).mode;
        let levels = models.mic.read(cx).levels;
        if mode != VoiceMode::Off {
            self.last_mode = mode;
        }
        let t = theme(cx);
        let pill = render_listening_pill(mode, self.last_mode, levels, &t, window, cx);
        self.mounted = pill.is_some();
        pill.unwrap_or_else(|| div().absolute().into_any_element())
    }
}
