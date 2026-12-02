//! The named states `bin/parity` renders. A state is a window size, a stored appearance, a fixture,
//! and the steps that put the app in it. Every entry in [`ALL`] maps 1:1 to `<name>.png` in `baseline/`.
use std::time::Duration;

use duragon_core::model::{Appearance, DeleteMode};
use gpui_kit::{px, size};
use serde_json::json;

use super::harness::{launch_with, Fixture, Harness, Root};
use super::parity::Rect;
use crate::state::{DragSide, Models};
use crate::views::sidebar::NoteMenuView;

pub struct State {
    pub name: &'static str,
    pub root: Root,
    pub size: (f32, f32),
    pub appearance: Appearance,
    /// Per-state masks skipped during parity comparison (e.g. surfaces owned by a later unit).
    pub masks: &'static [Rect],
    pub fixture: fn(Appearance) -> Fixture,
    /// Runs after boot, before the screenshot.
    pub prepare: fn(&mut Harness),
}

const QUOTE: &str = "Photosynthesis happens in the mitochondria.";

/// Baseline mock fixture matching `src/lib/api/mock/fixtures.ts` (`Welcome to Duragon` + `Scratch`).
fn mock_fixture(appearance: Appearance) -> Fixture {
    let scratch_doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Scratch" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "A second note, to fill the list." }] }
        ]
    });
    let welcome_doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Welcome to Duragon" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Duragon is a quiet notebook. You write, and Claude reads along. When something is worth a second look, it asks a question in the margin instead of interrupting." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Address it by name and it answers right under your line. When a picture would help, it sketches one. You can also open the chat to talk about the whole note." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": format!("Your notes live on this machine. Try writing something wrong on purpose. {QUOTE} Then see what comes back.") }] }
        ]
    });
    Fixture {
        appearance: Some(appearance),
        notes: vec![("Scratch".into(), scratch_doc), ("Welcome to Duragon".into(), welcome_doc)],
        folders: Vec::new(),
        open_threads: vec![("Welcome to Duragon".into(), QUOTE.into())],
        replace_default_note: true,
    }
}

fn mock_fixture_with_biology(appearance: Appearance) -> Fixture {
    let mut f = mock_fixture(appearance);
    f.folders.push("Biology".into());
    f
}

fn default_fixture(appearance: Appearance) -> Fixture {
    Fixture { appearance: Some(appearance), ..Fixture::default() }
}

fn settle_shell(h: &mut Harness) {
    h.draw().advance(Duration::from_millis(600));
}

fn prep_scrolled(h: &mut Harness) {
    h.draw();
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let page = ws.read(cx).page.clone();
        page.update(cx, |p, cx| p.set_scroll_y(260.0, cx));
    })
    .expect("scroll");
    h.draw().advance(Duration::from_millis(400));
}

fn prep_page_width_drag(h: &mut Harness) {
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let page = ws.read(cx).page.clone();
        page.update(cx, |p, cx| {
            p.start_width_drag(DragSide::Right, 985.0, 690.0, cx);
            p.update_width_drag(1060.0, cx);
        });
    })
    .expect("drag");
    h.draw().advance(Duration::from_millis(300));
}

fn open_sidebar_and_settle(h: &mut Harness) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    h.draw().advance(Duration::from_millis(700));
}

fn prep_sidebar_note_menu(h: &mut Harness) {
    open_sidebar_and_settle(h);
    let ws = h.workspace.clone().expect("workspace");
    let first_id = h.snapshot().notes[0].id.clone();
    h.cx.update_window(h.window, |_, window, cx| {
        let sb = ws.read(cx).sidebar.clone();
        sb.update(cx, |sb, cx| sb.open_note_menu_for(&first_id, window, cx));
    })
    .expect("note menu");
    h.draw().advance(Duration::from_millis(350));
}

fn prep_sidebar_note_menu_move(h: &mut Harness) {
    prep_sidebar_note_menu(h);
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let sb = ws.read(cx).sidebar.clone();
        sb.update(cx, |sb, cx| sb.set_note_menu_view(NoteMenuView::Move, cx));
    })
    .expect("move view");
    h.draw().advance(Duration::from_millis(350));
}

fn prep_sidebar_settings_menu(h: &mut Harness) {
    open_sidebar_and_settle(h);
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, window, cx| {
        let sb = ws.read(cx).sidebar.clone();
        sb.update(cx, |sb, cx| sb.open_settings_menu(true, window, cx));
    })
    .expect("settings menu");
    h.draw().advance(Duration::from_millis(350));
}

fn prep_toast_undo(h: &mut Harness) {
    open_sidebar_and_settle(h);
    let first_id = h.snapshot().notes[0].id.clone();
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.delete_note(first_id, DeleteMode::Duragon, cx));
    })
    .expect("delete");
    h.settle();
    h.draw().advance(Duration::from_millis(400));
}

/// Lets the gallery's entrances finish, so the screenshot shows each surface open.
fn let_motion_finish(h: &mut Harness) {
    h.draw().advance(Duration::from_millis(800));
}

/// Every named parity state. Every entry here must map to an existing `<name>.png` in the baseline directory.
pub const ALL: &[State] = &[
    State { name: "app-default-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: settle_shell },
    State { name: "app-default-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: settle_shell },
    State { name: "app-scrolled-light", root: Root::App, size: (1280., 520.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_scrolled },
    State { name: "app-scrolled-dark", root: Root::App, size: (1280., 520.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_scrolled },
    State { name: "page-width-drag-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_page_width_drag },
    State { name: "page-width-drag-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_page_width_drag },
    State { name: "sidebar-open-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: open_sidebar_and_settle },
    State { name: "sidebar-open-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: open_sidebar_and_settle },
    State { name: "sidebar-folder-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture_with_biology, prepare: open_sidebar_and_settle },
    State { name: "sidebar-folder-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture_with_biology, prepare: open_sidebar_and_settle },
    State { name: "sidebar-note-menu-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_sidebar_note_menu },
    State { name: "sidebar-note-menu-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_sidebar_note_menu },
    State { name: "sidebar-note-menu-move-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_sidebar_note_menu_move },
    State { name: "sidebar-note-menu-move-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_sidebar_note_menu_move },
    State { name: "sidebar-settings-menu-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture, prepare: prep_sidebar_settings_menu },
    State { name: "sidebar-settings-menu-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture, prepare: prep_sidebar_settings_menu },
    State { name: "toast-undo-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], fixture: mock_fixture_with_biology, prepare: prep_toast_undo },
    State { name: "toast-undo-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], fixture: mock_fixture_with_biology, prepare: prep_toast_undo },
];

/// Kit gallery render states (not baseline-backed screens; rendered via `parity --gallery`).
pub const GALLERY: &[State] = &[
    State { name: "gallery-light", root: Root::Gallery, size: (1180., 1080.), appearance: Appearance::Light, masks: &[], fixture: default_fixture, prepare: let_motion_finish },
    State { name: "gallery-dark", root: Root::Gallery, size: (1180., 1080.), appearance: Appearance::Dark, masks: &[], fixture: default_fixture, prepare: let_motion_finish },
];

pub fn find(name: &str) -> Option<&'static State> {
    ALL.iter().find(|s| s.name == name)
}

impl State {
    pub fn launch(&self) -> Harness {
        let fixture = (self.fixture)(self.appearance);
        let mut h = launch_with(fixture, self.root, size(px(self.size.0), px(self.size.1)));
        (self.prepare)(&mut h);
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify::parity::{baseline_dir, compare, shift, DEFAULT_ALLOW};

    #[test]
    fn the_gallery_settles_without_redrawing_forever() {
        // A refresh that notifies global observers every frame keeps the headless clock from ever parking.
        for state in GALLERY {
            state.launch();
        }
    }

    #[test]
    fn every_named_state_maps_to_an_existing_baseline_file() {
        let dir = baseline_dir();
        assert!(dir.is_dir(), "baseline directory missing: {}", dir.display());
        assert!(!ALL.is_empty(), "states::ALL must not be empty");
        for state in ALL {
            let path = dir.join(format!("{}.png", state.name));
            assert!(path.is_file(), "state {:?} has no baseline file at {}", state.name, path.display());
        }
    }

    #[test]
    fn one_pixel_shifted_baselines_pass_default_threshold() {
        let dir = baseline_dir();
        for name in ["app-default-light", "app-default-dark", "header-mind-menu-light", "customize-general-dark"] {
            let path = dir.join(format!("{name}.png"));
            let base = image::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).to_rgba8();
            for (dx, dy) in [(1, 0), (0, 1)] {
                let (report, _) = compare(&shift(&base, dx, dy), &base);
                assert!(
                    report.matches(DEFAULT_ALLOW),
                    "{name} shifted ({dx},{dy}) should pass DEFAULT_ALLOW ({DEFAULT_ALLOW}): {:.4}% ({} regions)",
                    report.fraction() * 100.0,
                    report.regions.len(),
                );
            }
        }
    }
}
