use std::borrow::Cow;
use std::path::PathBuf;
use std::time::Duration;

use duragon_core::db::Db;
use gpui_kit::component::animation::cubic_bezier;
use gpui_kit::component::button::*;
use gpui_kit::*;

const PAPER: u32 = 0xf8f7f4;
const INK: u32 = 0x1d1c1a;
const GRAPHITE: u32 = 0x5c5953;
const SERIF: &str = "Newsreader";
const SANS: &str = "Instrument Sans";

struct Notes {
    count: usize,
    titles: Vec<String>,
}

fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_default()
        .join("dev.duragon.app")
}

fn load_notes() -> Result<Notes, String> {
    let db = Db::open_read_only(&data_dir().join("duragon.db")).map_err(|e| e.to_string())?;
    let notes = db.list_notes().map_err(|e| e.to_string())?;
    Ok(Notes {
        count: notes.len(),
        titles: notes.into_iter().take(5).map(|n| n.title).collect(),
    })
}

struct Home {
    notes: Option<Result<Notes, String>>,
}

impl Home {
    fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            let loaded = cx.background_spawn(async { load_notes() }).await;
            this.update(cx, |this, cx| {
                this.notes = Some(loaded);
                cx.notify();
            })
            .ok();
        })
        .detach();
        Self { notes: None }
    }
}

impl Render for Home {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let notes = match &self.notes {
            None => div().child("Reading notes...").into_any_element(),
            Some(Err(e)) => div().child(format!("Could not read notes: {e}")).into_any_element(),
            Some(Ok(n)) => div()
                .flex()
                .flex_col()
                .gap_1()
                .child(format!("{} notes", n.count))
                .children(n.titles.iter().map(|t| div().child(format!("- {t}"))))
                .into_any_element(),
        };

        let body = div()
            .flex()
            .flex_col()
            .items_start()
            .gap_4()
            .p_8()
            .child(div().font_family(SERIF).text_size(px(40.)).child("Duragon"))
            .child(
                div()
                    .font_family(SANS)
                    .text_size(px(16.))
                    .text_color(rgb(GRAPHITE))
                    .child("Notes that think alongside you."),
            )
            .child(Button::new("open").primary().label("Open a note").on_click(|_, _, _| {}))
            .child(div().font_family(SANS).text_size(px(15.)).child(notes));

        let rest = 24.0;
        div().size_full().bg(rgb(PAPER)).text_color(rgb(INK)).child(
            body.with_animation(
                "enter",
                Animation::new(Duration::from_millis(380)).with_easing(cubic_bezier(0.16, 1., 0.3, 1.)),
                move |this, t| this.opacity(t).mt(px(rest * (1.0 - t))),
            ),
        )
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            cx.global_mut::<gpui_kit::component::Theme>().font_family = SANS.into();
            cx.text_system()
                .add_fonts(vec![
                    Cow::Borrowed(include_bytes!("../assets/fonts/Newsreader.ttf").as_slice()),
                    Cow::Borrowed(include_bytes!("../assets/fonts/InstrumentSans.ttf").as_slice()),
                ])
                .expect("failed to register fonts");
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Duragon".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(900.), px(600.)), cx))),
                window_background: WindowBackgroundAppearance::Opaque,
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| cx.new(Home::new)).expect("failed to open window");
        });
}
