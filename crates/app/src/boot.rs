//! Wires the app together: the kit, fonts, theme, the core's services, the event pump, the models,
//! and the app keymap interceptor.
use std::time::Duration;

use gpui_kit::{
    px, size, AnyWindowHandle, App, AppContext, Bounds, Context, Entity, Pixels, Render, Size, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions,
};

use duragon_core::host::DEFAULT_APP_ID;

use crate::cursors;
use crate::dirs::DataDirs;
use crate::events;
use crate::fonts;
use crate::services::Services;
use crate::state::{keymap, Models};
use crate::theme;
use crate::views::Workspace;

/// Everything but the window. Call once, inside the application's run closure.
pub fn start(cx: &mut App, dirs: &DataDirs, rt: tokio::runtime::Handle) -> anyhow::Result<()> {
    gpui_kit::init(cx);
    cursors::register(cx);
    fonts::register(cx)?;
    let (core_events, rx) = events::channel();
    let services = Services::open(dirs, core_events, rt)?;
    // The stored settings are read here, before the first frame, so the theme on frame one is the saved one.
    // A read error falls back to defaults here so `Models::load` surfaces it as `Session::failure` instead of aborting.
    let preloaded = match services.db.get_settings() {
        Ok(s) => Some(s),
        Err(e) => {
            eprintln!("duragon: failed to read saved settings for initial theme, using defaults: {e:#}");
            None
        }
    };
    let initial_theme_settings = preloaded.as_ref().cloned().unwrap_or_default();
    theme::install(cx, theme::ThemeInputs::from_settings(&initial_theme_settings, theme::system_dark(cx)));
    cx.set_global(services);
    Models::load_with_settings(cx, preloaded);
    events::pump(rx, cx);
    keymap::install(cx);
    crate::editor::bindings::bind(cx);
    crate::ui::text_field::bind(cx);
    crate::ui::bind_focus_keys(cx);
    Ok(())
}

pub fn window_options(cx: &App, window_size: Size<Pixels>) -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions { title: Some("Duragon".into()), ..Default::default() }),
        app_id: Some(DEFAULT_APP_ID.into()),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, window_size, cx))),
        // gpui has no window background colour: the root view paints `paper` on its first frame.
        window_background: WindowBackgroundAppearance::Opaque,
        // Keep 60 FPS under low-power mode or transient inactivity; Duragon idles at ~0 ticks when no animations run.
        inactive_frame_interval: Some(Duration::from_micros(16_667)),
        low_power_frame_interval: Some(Duration::from_micros(16_667)),
        ..Default::default()
    }
}

pub const MAIN_SIZE: (f32, f32) = (1000., 720.);

pub fn open_main_window(cx: &mut App) -> anyhow::Result<(AnyWindowHandle, Entity<Workspace>)> {
    open_view_with_window(cx, size(px(MAIN_SIZE.0), px(MAIN_SIZE.1)), Workspace::new)
}

/// Opens a window on `build`'s view, with the appearance observer every window needs.
pub fn open_view<V: Render>(
    cx: &mut App,
    window_size: Size<Pixels>,
    build: impl FnOnce(&mut Context<V>) -> V,
) -> anyhow::Result<(AnyWindowHandle, Entity<V>)> {
    open_view_with_window(cx, window_size, |_, cx| build(cx))
}

/// Like [`open_view`], passing `&mut Window` to the view constructor (used by `Workspace` to focus itself).
pub fn open_view_with_window<V: Render>(
    cx: &mut App,
    window_size: Size<Pixels>,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
) -> anyhow::Result<(AnyWindowHandle, Entity<V>)> {
    let options = window_options(cx, window_size);
    gpui_kit::open_window(options, cx, |window, cx| {
        window.on_window_should_close(cx, |_window, cx| {
            if let Some(models) = cx.try_global::<Models>().cloned() {
                match models.session.read(cx).scope().and_then(|s| s.editor.clone()) {
                    Some(editor) => editor.update(cx, |e, cx| e.flush_sync(cx)),
                    None => models.saves.update(cx, |saves, cx| saves.store_all_now(None, cx)),
                }
            }
            true
        });
        window
            .observe_window_appearance(|window, cx| {
                let dark = matches!(
                    window.appearance(),
                    gpui_kit::WindowAppearance::Dark | gpui_kit::WindowAppearance::VibrantDark
                );
                theme::update_inputs(cx, |i| i.system_dark = dark);
            })
            .detach();
        cx.new(|cx| build(window, cx))
    })
}
