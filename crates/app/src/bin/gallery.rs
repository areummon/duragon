//! The kit gallery window: every component of `duragon_app::ui`, in the system theme.
//!
//!   gallery            follows the system appearance
//!   gallery --dark     starts on the dark theme
//!   gallery --light    starts on the light theme
use duragon_app::dirs::DataDirs;
use duragon_app::ui::gallery::Gallery;
use duragon_core::model::Appearance;

fn main() {
    let appearance = match std::env::args().nth(1).as_deref() {
        Some("--dark") => Appearance::Dark,
        Some("--light") => Appearance::Light,
        _ => Appearance::System,
    };
    let tmp = std::env::temp_dir().join(format!("duragon-gallery-{}", std::process::id()));
    let dirs = DataDirs::resolve(Some(tmp.clone())).unwrap_or_else(|e| fatal(&e));
    let db = duragon_core::db::Db::open(&dirs.db()).unwrap_or_else(|e| fatal(&e));
    let mut settings = db.get_settings().unwrap_or_else(|e| fatal(&e));
    settings.appearance = appearance;
    db.save_settings(&settings).unwrap_or_else(|e| fatal(&e));
    drop(db);
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap_or_else(|e| fatal(&e.into()));
    let handle = rt.handle().clone();
    gpui_kit::application().with_assets(duragon_app::assets::Assets).run(move |cx| {
        if let Err(e) = duragon_app::boot::start(cx, &dirs, handle) {
            fatal(&e);
        }
        if let Err(e) = duragon_app::boot::open_view(cx, gpui_kit::size(gpui_kit::px(1180.), gpui_kit::px(1080.)), Gallery::new) {
            fatal(&e);
        }
    });
    drop(rt);
    let _ = std::fs::remove_dir_all(tmp);
}

fn fatal(e: &anyhow::Error) -> ! {
    eprintln!("gallery: {e:#}");
    std::process::exit(1);
}
