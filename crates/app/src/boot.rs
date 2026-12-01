//! Wires the app together: the kit, fonts, theme, the core's services, the event pump and the models.
use gpui_kit::{
    px, size, AnyWindowHandle, App, AppContext, Bounds, Entity, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowOptions,
};

use crate::dirs::DataDirs;
use crate::events;
use crate::fonts;
use crate::services::Services;
use crate::state::Models;
use crate::theme;
use crate::view::Home;

/// Everything but the window. Call once, inside the application's run closure.
pub fn start(cx: &mut App, dirs: &DataDirs, rt: tokio::runtime::Handle) -> anyhow::Result<()> {
    gpui_kit::init(cx);
    fonts::register(cx)?;
    theme::install(cx);
    let (core_events, rx) = events::channel();
    cx.set_global(Services::open(dirs, core_events, rt)?);
    Models::load(cx);
    events::pump(rx, cx);
    Ok(())
}

pub fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions { title: Some("Duragon".into()), ..Default::default() }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1000.), px(720.)), cx))),
        // gpui has no window background colour: the root view paints `paper` on its first frame.
        window_background: WindowBackgroundAppearance::Opaque,
        ..Default::default()
    }
}

pub fn open_main_window(cx: &mut App) -> anyhow::Result<(AnyWindowHandle, Entity<Home>)> {
    let options = window_options(cx);
    gpui_kit::open_window(options, cx, |window, cx| {
        window
            .observe_window_appearance(|window, cx| {
                let dark = matches!(
                    window.appearance(),
                    gpui_kit::WindowAppearance::Dark | gpui_kit::WindowAppearance::VibrantDark
                );
                theme::update_inputs(cx, |i| i.system_dark = dark);
            })
            .detach();
        cx.new(Home::new)
    })
}
