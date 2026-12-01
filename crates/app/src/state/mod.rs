//! App-wide state: a few `Entity` models reached through one `Models` global. Each has one owner and one job.
//! P2 has the four the boot needs. Layers, Toasts, Keymap and Saves arrive with the shell (P4, P6, E3).
mod library;
mod session;
mod settings;
mod voice;

use duragon_core::model::{Folder, NoteMeta, Riddler, Settings};
use gpui_kit::{App, AppContext, Entity, Global};

pub use library::Library;
pub use session::Session;
pub use settings::SettingsStore;
pub use voice::Voice;

use crate::services::Services;

#[derive(Clone)]
pub struct Models {
    pub session: Entity<Session>,
    pub library: Entity<Library>,
    pub settings: Entity<SettingsStore>,
    pub voice: Entity<Voice>,
}

impl Global for Models {}

/// What boot reads from the notebook, in one blocking query.
struct Loaded {
    notes: Vec<NoteMeta>,
    folders: Vec<Folder>,
    minds: Vec<Riddler>,
    settings: Settings,
}

impl Models {
    /// Creates the models and starts loading them from the notebook. `Session::ready` turns true when they are in.
    pub fn load(cx: &mut App) -> Self {
        let models = Self {
            session: cx.new(|_| Session::default()),
            library: cx.new(|_| Library::default()),
            settings: cx.new(|_| SettingsStore::default()),
            voice: cx.new(|_| Voice::default()),
        };
        cx.set_global(models.clone());

        let loading = Services::query(cx, |s| {
            Ok(Loaded {
                notes: s.db.list_notes()?,
                folders: s.db.list_folders()?,
                minds: s.db.list_riddlers()?,
                settings: s.db.get_settings()?,
            })
        });
        let m = models.clone();
        cx.spawn(async move |cx| {
            let loaded = loading.await;
            cx.update(|cx| match loaded {
                Ok(l) => {
                    m.library.update(cx, |lib, cx| lib.load(l.notes, l.folders, l.minds, cx));
                    m.settings.update(cx, |s, cx| s.load(l.settings, cx));
                    m.session.update(cx, |s, cx| s.loaded(Ok(()), cx));
                }
                Err(e) => m.session.update(cx, |s, cx| s.loaded(Err(e.to_string()), cx)),
            });
        })
        .detach();
        models
    }

    pub fn get(cx: &App) -> &Self {
        cx.global::<Models>()
    }
}
