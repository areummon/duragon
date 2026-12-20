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
    pub open_note_id: Option<String>,
    pub open_note_title: Option<String>,
    pub notes: Vec<NoteRow>,
    pub folders: Vec<FolderRow>,
    pub minds: Vec<String>,
    pub layers: Vec<String>,
    pub sidebar: Option<String>,
    pub toast: Option<String>,
    pub toast_action: Option<String>,
    pub scrolled: bool,
    pub page_width: f32,
    pub just_my_words: bool,
    pub last_action: Option<String>,
    pub theme: ThemeSnap,
    pub voice_mode: String,
    pub voice: VoiceSnap,
    /// The open note's threads summary.
    pub threads: ThreadsSnap,
    /// The open note, once it has drawn a frame.
    pub editor: Option<EditorSnap>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ThreadsSnap {
    pub count: usize,
    pub open_count: usize,
    pub open_id: Option<String>,
    pub thinking: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct EditorSnap {
    pub note_id: String,
    pub blocks: usize,
    /// The blocks the last frame rendered: the first, and one past the last.
    pub rendered: (usize, usize),
    pub leaves_with_geometry: usize,
    pub scroll_y: f32,
    pub widgets: Vec<String>,
    /// Every image block of the note, in reading order.
    #[serde(default)]
    pub images: Vec<ImageSnap>,
}

/// One image block: what the note stores, whether its pixels are cached (`loading`, `ready`, `missing` or `unseen`
/// when no frame asked for them yet), and whether it is the selected node.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ImageSnap {
    pub id: String,
    pub alt: String,
    pub width: u32,
    pub height: u32,
    pub pixels: String,
    pub selected: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct NoteRow {
    pub id: String,
    pub title: String,
    pub folder_id: Option<String>,
    pub has_open_question: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FolderRow {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ThemeSnap {
    pub dark: bool,
    pub switching: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct VoiceSnap {
    pub listening: bool,
    pub playing: bool,
    pub speaking_message_id: Option<String>,
}

pub fn snapshot(cx: &App) -> AppSnapshot {
    let models = Models::get(cx);
    let session = models.session.read(cx);
    let library = models.library.read(cx);
    let settings = models.settings.read(cx).value();
    let layers = models.layers.read(cx);
    let toasts = models.toasts.read(cx);
    let layout = models.layout.read(cx);
    let keymap = models.keymap.read(cx);
    let t = theme(cx);
    let (open_note_id, open_note_title) = match session.scope() {
        Some(scope) => {
            let n = &scope.note.read(cx).note;
            (Some(scope.id.clone()), Some(n.meta.title.clone()))
        }
        None => (None, None),
    };
    AppSnapshot {
        ready: session.ready(),
        failure: session.failure().map(String::from),
        open_note_id,
        open_note_title,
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
        folders: library
            .folders
            .iter()
            .map(|f| FolderRow { id: f.id.clone(), name: f.name.clone(), parent_id: f.parent_id.clone() })
            .collect(),
        minds: library.minds.iter().map(|m| m.name.clone()).collect(),
        layers: layers.stack().map(|l| l.snap_name()).collect(),
        sidebar: layers.sidebar().map(|m| m.as_str().to_string()),
        toast: toasts.text().map(String::from),
        toast_action: toasts.action_label().map(String::from),
        scrolled: layout.scrolled,
        page_width: layout.page_width(settings),
        just_my_words: settings.just_my_words,
        last_action: keymap.last_dispatched().map(|a| a.id().to_string()),
        theme: ThemeSnap { dark: t.dark, switching: t.switching },
        voice_mode: models.voice.read(cx).mode.as_str().to_string(),
        voice: {
            let v = models.voice.read(cx);
            VoiceSnap {
                listening: v.status.as_ref().is_some_and(|s| s.listening),
                playing: v.playing,
                speaking_message_id: v.speaking_message_id.clone(),
            }
        },
        threads: match session.scope() {
            Some(scope) => {
                let th = scope.threads.read(cx);
                ThreadsSnap {
                    count: th.list.len(),
                    open_count: th.open_count(),
                    open_id: th.open.clone(),
                    thinking: th.thinking.len(),
                }
            }
            None => ThreadsSnap::default(),
        },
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
        widgets: view.active_widgets().to_vec(),
        images: image_snaps(view),
    })
}

fn image_snaps(view: &crate::editor::view::NoteEditor) -> Vec<ImageSnap> {
    use crate::editor::images::{lookup, Pic};
    use duragon_editor::{NodeType, Selection};
    let state = view.state();
    let selected_at = match state.selection {
        Selection::Node { pos } => Some(pos.get()),
        _ => None,
    };
    let mut out = Vec::new();
    state.doc.content().nodes_between(0, state.doc.content_size(), &mut |n, pos, _, _| {
        if let NodeType::Image { id, alt, w, h, .. } = n.ty() {
            let pixels = match lookup(id) {
                None => "unseen",
                Some(Pic::Loading) => "loading",
                Some(Pic::Ready(_)) => "ready",
                Some(Pic::Missing) => "missing",
            };
            out.push(ImageSnap {
                id: id.to_string(),
                alt: alt.to_string(),
                width: *w,
                height: *h,
                pixels: pixels.into(),
                selected: selected_at == Some(pos),
            });
        }
        true
    }, 0, Some(&state.doc));
    out
}
