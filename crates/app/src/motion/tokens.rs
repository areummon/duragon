//! Spec 2.1 durations crossed with the curves, as the `Motion` each surface uses.
use super::{Ease, Motion};

const fn m(ms: u32, ease: Ease) -> Motion {
    Motion { ms, delay_ms: 0, ease }
}

/// Hover colours and fades: 150ms `ease-ui` (spec 2.3 default).
pub const UI: Motion = m(150, Ease::Ui);
/// Menu item hover: 100ms.
pub const UI_FAST: Motion = m(100, Ease::Ui);
/// Pills and header rows: 200ms `ease-ui`.
pub const PILL: Motion = m(200, Ease::Ui);
/// Switch and toggle track colour: 180ms.
pub const TRACK: Motion = m(180, Ease::Ui);
/// Switch (16px) and toggle (10px) knob travel: 220ms `ease-step`.
pub const KNOB: Motion = m(220, Ease::Step);
/// Press scale 0.97 on solid and pill buttons: 160ms `ease-step`.
pub const PRESS: Motion = m(160, Ease::Step);
pub const PRESS_CLOSE: Motion = m(140, Ease::Step);
/// Sidebar, chat panel and stage: 380ms `ease-drawer`.
pub const DRAWER: Motion = m(380, Ease::Drawer);
/// Margin slots, reflow: 340ms / 260ms `ease-step`.
pub const SLOT: Motion = m(340, Ease::Step);
pub const REFLOW: Motion = m(260, Ease::Step);
pub const SETTLE: Motion = m(200, Ease::Settle);
/// Theme cross-fade: 250ms `ease-theme`.
pub const THEME: Motion = m(250, Ease::Theme);
/// Chevrons: 160ms `ease-ui`.
pub const CHEVRON: Motion = m(160, Ease::Ui);
pub const TOAST_LIFETIME_MS: u64 = 6000;
/// Anchor wash, `--dur-quote` with the default `ease`.
pub const QUOTE: Motion = m(180, Ease::Css);
