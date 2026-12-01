//! The only place kit themes are written. Kit widgets that remain (the highlighter backend) read what is projected here.
use gpui_kit::App;

use super::theme;

pub(crate) fn project(cx: &mut App) {
    let t = theme(cx);
    cx.global_mut::<gpui_kit::component::Theme>().font_family = t.font.sans.into();
}
