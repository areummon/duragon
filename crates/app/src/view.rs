//! The placeholder window: the notebook's notes and a type specimen. The shell replaces it (P4).
use gpui_kit::*;

use crate::state::Models;
use crate::theme::theme;
use crate::verify::test_id::{TestId, TestIdExt};

pub struct Home;

impl Home {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        cx.observe(&models.library, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<crate::theme::ThemeState>(|_, cx| cx.notify()).detach();
        Self
    }
}

impl Render for Home {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let models = Models::get(cx);
        let session = models.session.read(cx);
        let library = models.library.read(cx);
        let status = match (session.failure(), session.ready()) {
            (Some(e), _) => format!("Could not read the notebook: {e}"),
            (None, false) => "Reading notes...".to_string(),
            (None, true) => match library.notes.len() { 1 => "1 note".to_string(), n => format!("{n} notes") },
        };
        let rows = library.notes.iter().take(12).map(|n| {
            div().test_id(TestId::NoteRow(n.id.clone())).child(if n.title.is_empty() { "Untitled".to_string() } else { n.title.clone() })
        });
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
        div()
            .size_full()
            .bg(t.c.paper)
            .text_color(t.c.ink)
            .font_family(t.font.sans)
            .text_size(t.size.note)
            .p_8()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().font_family(t.font.serif).text_size(px(39.)).font_weight(FontWeight(500.)).child("Duragon"))
            .child(div().text_color(t.c.graphite).child(status))
            .child(div().test_id(TestId::NoteList).flex().flex_col().text_color(t.c.faint).children(rows))
            .child(specimen)
    }
}
