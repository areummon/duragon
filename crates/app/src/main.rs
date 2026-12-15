use duragon_app::args::Args;
use duragon_app::dirs::DataDirs;
use duragon_core::ai::notes_mcp;

fn main() {
    let args = Args::parse_env();
    // The AI helpers launch this binary as their notes server.
    if let Some(mcp) = &args.notes_mcp {
        if let Err(e) = notes_mcp::serve_cli(mcp) {
            eprintln!("duragon: notes search failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    let dirs = DataDirs::resolve(args.data_dir).unwrap_or_else(|e| fatal(&e));
    // The core's AI tasks are tokio futures. gpui has its own executors, so they get a runtime of their own.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap_or_else(|e| fatal(&e.into()));
    let handle = rt.handle().clone();

    gpui_kit::application().with_assets(duragon_app::assets::Assets).run(move |cx| {
        if let Err(e) = duragon_app::boot::start(cx, &dirs, handle) {
            fatal(&e);
        }
        let (window, _) = match duragon_app::boot::open_main_window(cx) {
            Ok(opened) => opened,
            Err(e) => fatal(&e),
        };
        #[cfg(all(feature = "driver", unix, debug_assertions))]
        if let Some(socket) = std::env::var_os("DURAGON_DRIVER") {
            if let Err(e) = duragon_app::verify::driver::start(window, std::path::Path::new(&socket), cx) {
                eprintln!("duragon: the driver could not listen: {e}");
            }
        }
        #[cfg(not(all(feature = "driver", unix, debug_assertions)))]
        let _ = window;
    });
    drop(rt);
}

fn fatal(e: &anyhow::Error) -> ! {
    eprintln!("duragon: {e:#}");
    std::process::exit(1);
}
