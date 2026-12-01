//! The headless harness: the real app on a temp data dir, with the real fonts, the wgpu headless renderer and a test
//! clock. The same `DriveCommand`s the live socket speaks run here.
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, HeadlessAppContext};
use gpui_wgpu::CosmicTextSystem;
use serde_json::Value;

use super::drive::{execute, holds, DriveCommand};
use super::snapshot::{snapshot, AppSnapshot};
use crate::dirs::DataDirs;
use crate::fonts;
use duragon_core::db::Db;

/// What the notebook holds before the app starts.
#[derive(Default)]
pub struct Fixture {
    /// Title and document of each note, oldest first.
    pub notes: Vec<(String, Value)>,
}

pub struct Harness {
    pub cx: HeadlessAppContext,
    pub dirs: DataDirs,
    window: AnyWindowHandle,
    // Dropped last: the app writes into the directory until it closes.
    _rt: tokio::runtime::Runtime,
    _tmp: tempfile::TempDir,
}

pub fn launch(fixture: Fixture) -> Harness {
    let tmp = tempfile::tempdir().expect("temp dir");
    let dirs = DataDirs::resolve(Some(tmp.path().to_path_buf())).expect("data dirs");
    let db = Db::open(&dirs.db()).expect("seed db");
    for (title, doc) in &fixture.notes {
        db.create_note_with_doc(title, doc.clone()).expect("seed note");
    }
    drop(db);

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("runtime");
    let text = Arc::new(CosmicTextSystem::new(fonts::SANS));
    let mut cx = HeadlessAppContext::with_platform(text, Arc::new(()), || gpui_platform::current_headless_renderer());
    let handle = rt.handle().clone();
    let boot_dirs = dirs.clone();
    let window = cx.update(|cx| {
        crate::boot::start(cx, &boot_dirs, handle).expect("boot");
        let (window, _) = crate::boot::open_main_window(cx).expect("window");
        window
    });
    let mut harness = Harness { cx, dirs, window, _rt: rt, _tmp: tmp };
    harness.settle();
    harness
}

impl Harness {
    pub fn settle(&mut self) -> &mut Self {
        self.cx.run_until_parked();
        self
    }

    /// Moves the test clock, then lets what was waiting on it run.
    pub fn advance(&mut self, d: Duration) -> &mut Self {
        self.cx.advance_clock(d);
        self.settle()
    }

    pub fn snapshot(&mut self) -> AppSnapshot {
        self.cx.update(|cx| snapshot(cx))
    }

    pub fn drive(&mut self, cmd: &DriveCommand) -> Value {
        match cmd {
            DriveCommand::Advance { ms } => {
                self.advance(Duration::from_millis(*ms));
                Value::Null
            }
            DriveCommand::Wait { predicate, .. } => {
                self.settle();
                let held = self.cx.update(|cx| holds(predicate, cx));
                serde_json::json!({ "held": held.clone().unwrap_or(false), "error": held.err() })
            }
            other => {
                let window = self.window;
                let out = self.cx.update_window(window, |_, window, cx| execute(other, window, cx)).expect("window");
                self.settle();
                out
            }
        }
    }

    pub fn keys(&mut self, keys: &str) -> &mut Self {
        self.drive(&DriveCommand::Keys(keys.into()));
        self
    }

    pub fn type_text(&mut self, text: &str) -> &mut Self {
        self.drive(&DriveCommand::Type(text.into()));
        self
    }

    pub fn db(&self) -> Db {
        Db::open(&self.dirs.db()).expect("db")
    }

    /// The window as pixels, for the parity tool and for reading by eye.
    pub fn screenshot(&mut self, path: &std::path::Path) -> anyhow::Result<()> {
        self.settle();
        self.cx.capture_screenshot(self.window)?.save(path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(text: &str) -> Value {
        json!({ "type": "doc", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": text }] }] })
    }

    #[test]
    fn boots_on_a_temp_dir_and_lists_the_notes() {
        let mut h = launch(Fixture { notes: vec![("First".into(), doc("a")), ("Second".into(), doc("b"))] });
        let snap = h.snapshot();
        assert!(snap.ready, "{snap:?}");
        let mut titles: Vec<_> = snap.notes.iter().map(|n| n.title.as_str()).collect();
        titles.sort();
        // The core adds its welcome note to a notebook that has none.
        assert_eq!(titles, ["First", "Second", "Welcome to Duragon"]);
        assert!(!snap.minds.is_empty(), "the built-in mind is listed");
        assert!(!snap.theme.switching);
    }

    #[test]
    fn a_new_notebook_is_ready_with_the_welcome_note() {
        let mut h = launch(Fixture::default());
        let snap = h.snapshot();
        assert!(snap.ready && snap.notes.len() == 1 && snap.notes[0].title == "Welcome to Duragon", "{snap:?}");
    }

    #[test]
    fn the_same_command_set_drives_the_harness() {
        let mut h = launch(Fixture::default());
        assert_eq!(h.drive(&DriveCommand::Wait { predicate: "ready".into(), timeout_ms: 0 })["held"], true);
        assert_eq!(h.drive(&DriveCommand::Snapshot)["ready"], true);
        assert!(h.drive(&DriveCommand::Wait { predicate: "nope".into(), timeout_ms: 0 })["error"].is_string());
    }

    #[test]
    fn core_events_reach_their_owners() {
        use duragon_core::events::{CoreEvent, VoiceEvent};
        let mut h = launch(Fixture::default());
        h.cx.update(|cx| {
            crate::events::route(CoreEvent::AboutUpdated("I like boats".into()), cx);
            crate::events::route(CoreEvent::Voice(VoiceEvent::Level(0.5)), cx);
        });
        let (about, level) = h.cx.update(|cx| {
            let m = crate::state::Models::get(cx);
            (m.settings.read(cx).value().about_you.clone(), m.voice.read(cx).level)
        });
        assert_eq!((about.as_str(), level), ("I like boats", 0.5));
    }
}
