//! The headless harness: the real app on a temp data dir, with the real fonts, the wgpu headless renderer and a test
//! clock. The same `DriveCommand`s the live socket speaks run here.
use std::sync::Arc;
use std::time::Duration;

use duragon_core::db::Db;
use duragon_core::model::{Appearance, ThreadKind};
use gpui_kit::{px, size, AnyWindowHandle, Entity, HeadlessAppContext, Pixels, Size};
use gpui_wgpu::CosmicTextSystem;
use serde_json::Value;

use super::drive::{execute, holds, DriveCommand};
use super::snapshot::{snapshot, AppSnapshot};
use crate::dirs::DataDirs;
use crate::ui::gallery::Gallery;
use crate::views::Workspace;
use crate::{boot, fonts};

/// What the notebook holds before the app starts.
#[derive(Default)]
pub struct Fixture {
    /// The stored appearance setting. `None` keeps the default (follow the system, which is light here).
    pub appearance: Option<Appearance>,
    /// Title and document of each note, oldest first.
    pub notes: Vec<(String, Value)>,
    /// Optional folders to create before boot.
    pub folders: Vec<String>,
    /// Optional `(note_title, quote)` open threads to seed before boot (marks `has_open_question`).
    pub open_threads: Vec<(String, String)>,
    /// When true, removes the DB's auto-seeded default note before inserting `notes` so parity
    /// fixtures match `src/lib/api/mock/fixtures.ts` exactly.
    pub replace_default_note: bool,
}

/// One display frame at 60Hz, the step [`Harness::advance`] moves the clock by.
pub const FRAME: Duration = Duration::from_millis(16);

pub struct Harness {
    pub cx: HeadlessAppContext,
    pub dirs: DataDirs,
    /// The theme in force when the window opened, before anything ran: the first frame's theme.
    pub first_theme: Arc<crate::theme::Theme>,
    pub window: AnyWindowHandle,
    pub workspace: Option<Entity<Workspace>>,
    // Dropped last: the app writes into the directory until it closes.
    _rt: Option<tokio::runtime::Runtime>,
    _tmp: tempfile::TempDir,
}

impl Drop for Harness {
    fn drop(&mut self) {
        if let Some(rt) = self._rt.take() {
            rt.shutdown_background();
        }
    }
}

/// What the window shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Root {
    App,
    Gallery,
}

pub fn launch(fixture: Fixture) -> Harness {
    launch_with(fixture, Root::App, size(px(boot::MAIN_SIZE.0), px(boot::MAIN_SIZE.1)))
}

pub fn launch_with(fixture: Fixture, root: Root, window_size: Size<Pixels>) -> Harness {
    let tmp = tempfile::tempdir().expect("temp dir");
    let dirs = DataDirs::resolve(Some(tmp.path().to_path_buf())).expect("data dirs");
    let db = Db::open(&dirs.db()).expect("seed db");
    if fixture.replace_default_note {
        let existing = db.list_notes().expect("list default");
        let trash = duragon_core::trash::Trash::new(
            db.clone(),
            dirs.trash(),
            Arc::new(duragon_core::trash::OsTrash),
        );
        for n in existing {
            if let Ok(id) = n.id.parse() {
                let _ = trash.delete(&id, duragon_core::model::DeleteMode::Permanent);
            }
        }
    }
    let mut created_ids = Vec::new();
    for (i, (title, doc)) in fixture.notes.iter().enumerate() {
        let note = db.create_note_with_doc(title, doc.clone()).expect("seed note");
        created_ids.push((title.clone(), note.meta.id.clone()));
        // Give each seeded note a strictly newer timestamp in order so newest-first sorting is deterministic.
        if i + 1 < fixture.notes.len() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    for name in &fixture.folders {
        db.create_folder(name).expect("seed folder");
    }
    for (note_title, quote) in &fixture.open_threads {
        if let Some((_, id)) = created_ids.iter().rev().find(|(t, _)| t == note_title) {
            let thread = db.create_thread(id, ThreadKind::Question, quote).expect("seed thread");
            if quote == "Photosynthesis happens in the mitochondria." {
                db.add_message(
                    id,
                    Some(&thread.id),
                    duragon_core::model::Author::Riddled,
                    "Is that where it happens? What does the mitochondria do, and which part of the cell handles light?",
                    duragon_core::model::DrawingState::None,
                )
                .expect("seed thread message");
            }
        }
    }
    if let Some(appearance) = fixture.appearance {
        let mut settings = db.get_settings().expect("settings");
        settings.appearance = appearance;
        db.save_settings(&settings).expect("save settings");
    }
    drop(db);

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("runtime");
    let text = Arc::new(CosmicTextSystem::new(fonts::SANS));
    let mut cx = HeadlessAppContext::with_platform(text, Arc::new(crate::assets::Assets), gpui_platform::current_headless_renderer);
    let handle = rt.handle().clone();
    let boot_dirs = dirs.clone();
    let (window, workspace, first_theme) = cx.update(|cx| {
        crate::boot::start(cx, &boot_dirs, handle).expect("boot");
        // Never invoke the real `claude` CLI from headless tests unless a test explicitly installs a fake binary.
        cx.global_mut::<crate::services::Services>().ai.bin = Some(std::path::PathBuf::from(crate::services::DISABLED_AI_BIN));
        let (window, workspace) = match root {
            Root::App => {
                let (w, ws) = crate::boot::open_view_with_window(cx, window_size, Workspace::new).expect("window");
                (w, Some(ws))
            }
            Root::Gallery => (crate::boot::open_view(cx, window_size, Gallery::new).expect("window").0, None),
        };
        (window, workspace, crate::theme::theme(cx))
    });
    // The baselines are 1x screenshots; the headless window defaults to 2x.
    cx.simulate_window_scale_factor_change(window, 1.0);
    // A launched app window is the active one; carets blink only in an active window.
    cx.update_window(window, |_, window, _| window.activate_window()).expect("activate window");
    let mut harness = Harness { cx, dirs, first_theme, window, workspace, _rt: Some(rt), _tmp: tmp };
    harness.settle();
    harness
}

impl Harness {
    pub fn settle(&mut self) -> &mut Self {
        self.cx.run_until_parked();
        self
    }

    /// Moves the test clock in [`FRAME`] steps, as the real platform would: each step runs the timers that came due,
    /// then delivers the next-frame callbacks and draws, so motion that asks for frames keeps moving.
    pub fn advance(&mut self, d: Duration) -> &mut Self {
        let mut left = d;
        loop {
            let step = left.min(FRAME);
            self.cx.advance_clock(step);
            self.settle();
            self.frame();
            left -= step;
            if left.is_zero() {
                return self;
            }
        }
    }

    /// Delivers one frame: runs the callbacks motion queued with `on_next_frame`, then draws what they invalidated.
    pub fn frame(&mut self) -> &mut Self {
        self.cx.update_window(self.window, |_, window, cx| window.simulate_next_frame(cx)).expect("window");
        self.settle()
    }

    /// What the motion keyed `id` drew in the last frame (see [`crate::motion::probe`]).
    pub fn motion<T: Clone + 'static>(&self, id: &str) -> Option<T> {
        crate::motion::probe::get(id)
    }

    /// Reads `read` at each time in `at_ms` (milliseconds from now, ascending), advancing frame by frame between them.
    pub fn sample<T>(&mut self, at_ms: &[u64], mut read: impl FnMut(&mut Harness) -> T) -> Vec<T> {
        let mut now = 0;
        at_ms
            .iter()
            .map(|&ms| {
                assert!(ms >= now, "sample times must ascend");
                if ms > now {
                    self.advance(Duration::from_millis(ms - now));
                }
                now = ms;
                read(self)
            })
            .collect()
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

    /// Draws one frame, so time-keyed motion starts its clock now.
    pub fn draw(&mut self) -> &mut Self {
        self.cx.update_window(self.window, |_, window, _| window.refresh()).expect("window");
        self.cx.capture_screenshot(self.window).expect("frame");
        self
    }

    /// The window as pixels, for the parity tool and for reading by eye.
    pub fn screenshot(&mut self, path: &std::path::Path) -> anyhow::Result<()> {
        self.settle();
        self.cx.update_window(self.window, |_, window, _| window.refresh())?;
        self.cx.capture_screenshot(self.window)?.save(path)?;
        Ok(())
    }
}

/// An app with the kit, fonts and theme but no notebook, for tests of one component or one motion.
pub fn bare() -> HeadlessAppContext {
    let text = Arc::new(CosmicTextSystem::new(fonts::SANS));
    let mut cx = HeadlessAppContext::with_platform(text, Arc::new(crate::assets::Assets), gpui_platform::current_headless_renderer);
    cx.update(|cx| {
        gpui_kit::init(cx);
        fonts::register(cx).expect("fonts");
        crate::theme::install(cx, crate::theme::ThemeInputs::default());
    });
    cx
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
        let mut h = launch(Fixture { notes: vec![("First".into(), doc("a")), ("Second".into(), doc("b"))], ..Fixture::default() });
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
            (m.settings.read(cx).value().about_you.clone(), m.mic.read(cx).level)
        });
        assert_eq!((about.as_str(), level), ("I like boats", 0.5));
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;
    use crate::theme::{self, ThemeState};

    fn state(h: &mut Harness) -> (bool, bool) {
        h.cx.update(|cx| {
            let s = cx.global::<ThemeState>();
            (s.current().dark, s.current().switching)
        })
    }

    #[test]
    fn stored_dark_settings_show_dark_on_frame_one_without_a_fade() {
        let mut h = launch(Fixture { appearance: Some(Appearance::Dark), ..Fixture::default() });
        assert!(h.first_theme.dark, "the theme when the window opened is the stored one");
        assert!(!h.first_theme.switching);
        assert_eq!(state(&mut h), (true, false), "loading the settings is not a switch");
        h.advance(Duration::from_millis(500));
        assert_eq!(state(&mut h), (true, false));
    }

    #[test]
    fn a_switch_snaps_transitions_for_the_one_frame_that_paints_it() {
        let mut h = launch(Fixture::default());
        assert_eq!(state(&mut h), (false, false));
        h.cx.update_window(h.window, |_, _, cx| theme::update_inputs(cx, |i| i.appearance = Appearance::Dark)).expect("window");
        assert_eq!(state(&mut h), (true, true), "the frame that paints the switch has transitions off");
        h.frame();
        assert_eq!(state(&mut h), (true, false), "the next frame has them back");
    }

    #[test]
    fn a_second_switch_is_not_ended_by_the_first_ones_frame() {
        let mut h = launch(Fixture::default());
        for appearance in [Appearance::Dark, Appearance::Light, Appearance::Dark] {
            h.cx.update_window(h.window, |_, _, cx| theme::update_inputs(cx, |i| i.appearance = appearance)).expect("window");
        }
        assert_eq!(state(&mut h), (true, true));
        h.frame();
        assert_eq!(state(&mut h), (true, false));
    }

    #[test]
    fn ink_lettering_and_text_size_restyle_without_a_switch() {
        let mut h = launch(Fixture::default());
        h.cx.update(|cx| {
            theme::update_inputs(cx, |i| {
                i.ink = duragon_core::model::InkColour::Blue;
                i.text_size = duragon_core::model::TextSize::Large;
            })
        });
        assert_eq!(state(&mut h), (false, false));
    }

    #[test]
    fn run_async_awaits_a_tokio_only_future() {
        let mut h = launch(Fixture::default());
        let got = std::rc::Rc::new(std::cell::Cell::new(None));
        h.cx.allow_parking();
        h.cx.update(|cx| {
            let task = crate::services::Services::run_async(cx, |_| {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    Ok(7)
                })
            });
            let got = got.clone();
            cx.spawn(async move |_| got.set(task.await.ok())).detach();
        });
        for _ in 0..200 {
            h.cx.run_until_parked();
            if got.get().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(got.get(), Some(7));
    }

    #[test]
    fn a_settings_read_error_at_boot_shows_as_a_session_failure_without_aborting() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let dirs = DataDirs::resolve(Some(tmp.path().to_path_buf())).expect("data dirs");
        // Seed a valid DB first, then corrupt the settings row type so Db::get_settings() fails.
        let db = Db::open(&dirs.db()).expect("seed db");
        drop(db);
        let conn = rusqlite::Connection::open(dirs.db()).expect("sqlite");
        conn.execute(
            "INSERT INTO kv(key, value) VALUES('settings', X'DEADBEEF') ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [],
        )
        .expect("corrupt settings row");
        drop(conn);

        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("runtime");
        let text = Arc::new(CosmicTextSystem::new(fonts::SANS));
        let mut cx = HeadlessAppContext::with_platform(text, Arc::new(crate::assets::Assets), gpui_platform::current_headless_renderer);
        let handle = rt.handle().clone();
        let boot_result = cx.update(|cx| crate::boot::start(cx, &dirs, handle));
        assert!(boot_result.is_ok(), "boot::start must not abort on settings read error: {boot_result:?}");
        cx.run_until_parked();
        let snap = cx.update(|cx| snapshot(cx));
        assert!(!snap.ready, "session should not be ready when settings read fails: {snap:?}");
        assert!(snap.failure.is_some(), "settings read error must surface as session failure: {snap:?}");
    }
}
