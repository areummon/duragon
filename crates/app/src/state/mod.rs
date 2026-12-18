//! App-wide state: a few `Entity` models reached through one `Models` global. Each has one owner and one job.
pub mod chat;
pub mod export;
pub mod keymap;
pub mod layers;
pub mod layout;
mod library;
pub mod saves;
pub mod session;
pub mod settings;
pub mod threads;
pub mod toasts;
mod voice;
mod voice_models;

use duragon_core::model::{Folder, Note, NoteMeta, Riddler, Settings};
use gpui_kit::{App, AppContext, Entity, Global};

pub use chat::{Chat, ChatEvent};
pub use export::ExportFormat;
pub use keymap::{AppAction, Chord, Keymap, APP_ACTIONS, KEYMAP};
pub use layers::{CustomizePage, Layer, Layers, LayersEvent, MindTarget, Modal, SidebarMode};
pub use layout::{DragSide, Layout};
pub use library::{Cycle, Library};
pub use saves::{SaveDoc, Saves};
pub use session::{NoteScope, OpenNote, Session, SessionEvent};
pub use settings::{ConsentPrompt, KeyDone, KeyOp, SaveDone, ServerState, SettingsStore};
pub use threads::{QuietEntry, ThinkingEntry, Threads, ThreadsEvent};
pub use toasts::{ToastAction, Toasts};
pub use voice::{MicLevels, Ptt, PttEffect, PttInput, Voice, VoiceMode, DOUBLE_TAP_MS, LEVEL_BARS, MIN_HOLD_MS};

use crate::services::Services;

#[derive(Clone)]
pub struct Models {
    pub session: Entity<Session>,
    pub library: Entity<Library>,
    pub settings: Entity<SettingsStore>,
    pub layers: Entity<Layers>,
    pub toasts: Entity<Toasts>,
    pub keymap: Entity<Keymap>,
    pub layout: Entity<Layout>,
    pub voice: Entity<Voice>,
    pub mic: Entity<MicLevels>,
    pub saves: Entity<Saves>,
}

impl Global for Models {}

/// What boot reads from the notebook, in one blocking query.
struct Loaded {
    notes: Vec<NoteMeta>,
    folders: Vec<Folder>,
    minds: Vec<Riddler>,
    settings: Settings,
    initial_note: Option<Note>,
}

impl Models {
    /// Creates the models and starts loading them from the notebook. `Session::ready` turns true when they are in.
    pub fn load(cx: &mut App) -> Self {
        Self::load_with_settings(cx, None)
    }

    /// Like [`Self::load`], reusing `preloaded_settings` already read during boot to avoid a duplicate SQLite read.
    pub fn load_with_settings(cx: &mut App, preloaded_settings: Option<Settings>) -> Self {
        let models = Self {
            session: cx.new(|_| Session::default()),
            library: cx.new(|_| Library::default()),
            settings: cx.new(|_| SettingsStore::default()),
            layers: cx.new(|_| Layers::default()),
            toasts: cx.new(|_| Toasts::default()),
            keymap: cx.new(|_| Keymap::default()),
            layout: cx.new(|_| Layout::default()),
            voice: cx.new(|_| Voice::default()),
            mic: cx.new(|_| MicLevels::default()),
            saves: cx.new(|_| Saves::default()),
        };
        cx.set_global(models.clone());

        let keymap_path = cx.global::<Services>().dirs.keymap();
        models.keymap.update(cx, |k, cx| k.load_from_path(&keymap_path, cx));
        models.voice.update(cx, |v, cx| v.init(cx));

        // When Escape closes a pinned sidebar, persist `sidebar_open = false`.
        let settings_for_layers = models.settings.clone();
        cx.subscribe(&models.layers, move |_, event, cx| {
            if let LayersEvent::Closed(Layer::Sidebar(SidebarMode::Pinned)) = event {
                settings_for_layers.update(cx, |s, cx| {
                    if s.value().sidebar_open {
                        s.update(|v| v.sidebar_open = false, cx);
                    }
                });
            }
        })
        .detach();

        let loading = Services::query(cx, move |s| {
            let mut notes = s.db.list_notes()?;
            let folders = s.db.list_folders()?;
            let minds = s.db.list_riddlers()?;
            let settings = match preloaded_settings {
                Some(settings) => settings,
                None => s.db.get_settings()?,
            };
            let initial_note = if let Some(first) = notes.first() {
                Some(s.db.get_note(&first.id)?)
            } else {
                let created = s.db.create_note(None)?;
                notes.push(created.meta.clone());
                Some(created)
            };
            Ok(Loaded { notes, folders, minds, settings, initial_note })
        });
        let m = models.clone();
        cx.spawn(async move |cx| {
            let loaded = loading.await;
            cx.update(|cx| match loaded {
                Ok(l) => {
                    let sidebar_open = l.settings.sidebar_open;
                    m.library.update(cx, |lib, cx| lib.load(l.notes, l.folders, l.minds, cx));
                    m.settings.update(cx, |s, cx| s.load(l.settings, cx));
                    if sidebar_open {
                        m.layers.update(cx, |layers, cx| layers.seed_sidebar_pinned(cx));
                    }
                    m.session.update(cx, |s, cx| s.loaded(Ok(l.initial_note), cx));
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

    pub fn cloned(cx: &App) -> Self {
        cx.global::<Models>().clone()
    }
}
