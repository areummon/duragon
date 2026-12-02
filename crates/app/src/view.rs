//! The placeholder window: the notebook's notes, a type specimen and the open note. The shell replaces it (P4).
use gpui_kit::*;

use crate::editor::open::{view_of, ActiveNote};
use crate::editor::view::NoteEditor;
use crate::services::Services;
use crate::state::Models;
use crate::theme::theme;
use crate::verify::test_id::{TestId, TestIdExt};

/// How the driver reaches the window.
pub struct HomeHandle(pub WeakEntity<Home>);

impl Global for HomeHandle {}

pub struct Home {
    open: Option<(String, Entity<NoteEditor>)>,
    error: Option<String>,
}

impl Home {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        cx.observe(&models.library, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<crate::theme::ThemeState>(|_, cx| cx.notify()).detach();
        cx.set_global(ActiveNote::default());
        cx.set_global(HomeHandle(cx.entity().downgrade()));
        Self { open: None, error: None }
    }

    /// Reads a note and shows it read only.
    pub fn open_note(&mut self, id: String, cx: &mut Context<Self>) {
        let loading = Services::query(cx, {
            let id = id.clone();
            move |s| s.db.get_note(&id)
        });
        cx.spawn(async move |this, cx| {
            let loaded = loading.await;
            this.update(cx, |this, cx| {
                match loaded.map_err(|e| e.to_string()).and_then(|note| view_of(&note, cx)) {
                    Ok(view) => {
                        this.open = Some((id.clone(), view.clone()));
                        this.error = None;
                        cx.set_global(ActiveNote(Some((id, view))));
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn close_note(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        cx.set_global(ActiveNote::default());
        cx.notify();
    }
}

impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let root = div().size_full().bg(t.c.paper).text_color(t.c.ink).font_family(t.font.sans).text_size(t.size.note);
        if let Some((_, view)) = &self.open {
            let width = f32::from(t.size.page_default).min(f32::from(window.viewport_size().width) - 48.);
            return root
                .flex()
                .flex_col()
                .items_center()
                .child(
                    div()
                        .id("back")
                        .self_start()
                        .p_4()
                        .text_color(t.c.faint)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.close_note(cx)))
                        .child("Notes"),
                )
                .child(div().w(px(width)).flex_1().min_h_0().child(view.clone()))
                .into_any_element();
        }
        let models = Models::get(cx);
        let session = models.session.read(cx);
        let library = models.library.read(cx);
        let status = match (&self.error, session.failure(), session.ready()) {
            (Some(e), _, _) => format!("Could not read the notebook: {e}"),
            (None, Some(e), _) => format!("Could not read the notebook: {e}"),
            (None, None, false) => "Reading notes...".to_string(),
            (None, None, true) => match library.notes.len() { 1 => "1 note".to_string(), n => format!("{n} notes") },
        };
        let rows: Vec<_> = library
            .notes
            .iter()
            .take(12)
            .map(|n| {
                let id = n.id.clone();
                div()
                    .test_id(TestId::NoteRow(n.id.clone()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.open_note(id.clone(), cx)))
                    .child(if n.title.is_empty() { "Untitled".to_string() } else { n.title.clone() })
            })
            .collect();
        let sample = |family: &'static str, weight: f32, italic: bool, label: String| {
            let row = div().font_family(family).font_weight(FontWeight(weight)).text_size(px(22.)).child(label);
            if italic { row.italic() } else { row }
        };
        let specimen = div().flex().flex_col().gap_1().children(
            [(t.font.serif, "Newsreader"), (t.font.sans, "Instrument Sans")].into_iter().flat_map(|(family, name)| {
                [
                    sample(family, 400.0, false, format!("{name} 400 Regular")),
                    sample(family, 420.0, false, format!("{name} 420 Between")),
                    sample(family, 500.0, false, format!("{name} 500 Medium")),
                    sample(family, 600.0, false, format!("{name} 600 Semibold")),
                    sample(family, 400.0, true, format!("{name} 400 Italic")),
                    sample(family, 600.0, true, format!("{name} 600 Semibold Italic")),
                ]
            }),
        );
        root.p_8()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().font_family(t.font.serif).text_size(px(39.)).font_weight(FontWeight(500.)).child("Duragon"))
            .child(div().text_color(t.c.graphite).child(status))
            .child(div().test_id(TestId::NoteList).flex().flex_col().text_color(t.c.faint).children(rows))
            .child(specimen)
            .into_any_element()
    }
}
