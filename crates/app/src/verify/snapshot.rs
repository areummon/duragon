//! What the app looks like to a test or to `duragon-drive`, derived in one place.
use gpui_kit::App;
use serde::{Deserialize, Serialize};

use crate::state::Models;
use crate::theme::theme;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AppSnapshot {
    pub ready: bool,
    /// Why the notebook could not be read.
    pub failure: Option<String>,
    pub notes: Vec<NoteRow>,
    pub folders: Vec<String>,
    pub minds: Vec<String>,
    pub theme: ThemeSnap,
    pub voice: VoiceSnap,
    /// The open note, once it has drawn a frame.
    pub editor: Option<EditorSnap>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct EditorSnap {
    pub note_id: String,
    pub blocks: usize,
    /// The blocks the last frame rendered: the first, and one past the last.
    pub rendered: (usize, usize),
    pub leaves_with_geometry: usize,
    pub scroll_y: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct NoteRow {
    pub id: String,
    pub title: String,
    pub folder_id: Option<String>,
    pub has_open_question: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ThemeSnap {
    pub dark: bool,
    pub switching: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct VoiceSnap {
    pub listening: bool,
}

pub fn snapshot(cx: &App) -> AppSnapshot {
    let models = Models::get(cx);
    let session = models.session.read(cx);
    let library = models.library.read(cx);
    let t = theme(cx);
    AppSnapshot {
        ready: session.ready(),
        failure: session.failure().map(String::from),
        notes: library
            .notes
            .iter()
            .map(|n| NoteRow {
                id: n.id.clone(),
                title: n.title.clone(),
                folder_id: n.folder_id.clone(),
                has_open_question: n.has_open_question,
            })
            .collect(),
        folders: library.folders.iter().map(|f| f.name.clone()).collect(),
        minds: library.minds.iter().map(|m| m.name.clone()).collect(),
        theme: ThemeSnap { dark: t.dark, switching: t.switching },
        voice: VoiceSnap { listening: models.voice.read(cx).status.as_ref().is_some_and(|s| s.listening) },
        editor: editor_snapshot(cx),
    }
}

fn editor_snapshot(cx: &App) -> Option<EditorSnap> {
    let (id, view) = cx.try_global::<crate::editor::open::ActiveNote>()?.0.clone()?;
    let view = view.read(cx);
    let stats = view.stats.borrow();
    Some(EditorSnap {
        note_id: id,
        blocks: stats.blocks,
        rendered: (stats.rendered.first, stats.rendered.end),
        leaves_with_geometry: view.geometry().borrow().leaves.len(),
        scroll_y: view.scroll_y(),
    })
}
