//! Single-line text fields on the Customize pages (`Field.svelte`, `ApiKeyField.svelte`).
//!
//! Each field's state is one small [`FieldState`]. The dialog routes key presses to the one active field.
use duragon_core::model::SearchEngine;
use gpui_kit::*;

use crate::theme::{with_alpha, TextColor, Theme};
use crate::ui::r;

use super::CustomizeDialog;

/// Whose API key a key field edits.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum KeyTarget {
    Provider(String),
    Search(SearchEngine),
}

/// A field of the New provider form.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum NewField {
    Name,
    Address,
    Command,
    Options,
    Models,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum FieldId {
    New(NewField),
    Key(KeyTarget),
    Address(String),
    Command(String),
    Options(String),
}

impl FieldId {
    pub fn key(&self) -> Option<&KeyTarget> {
        match self {
            Self::Key(t) => Some(t),
            _ => None,
        }
    }

    fn element_id(&self) -> SharedString {
        format!("field-{self:?}").into()
    }
}

#[derive(Default, Debug)]
pub struct FieldState {
    /// The text being edited; `None` while the field shows what is stored.
    pub draft: Option<String>,
    pub busy: bool,
    pub error: Option<String>,
}

impl FieldState {
    pub fn text(&self) -> &str {
        self.draft.as_deref().unwrap_or("")
    }
}

pub struct FieldView<'a> {
    pub id: FieldId,
    pub label: &'a str,
    pub placeholder: &'a str,
    pub shown: String,
    pub masked: bool,
    pub focused: bool,
    pub error: Option<&'a str>,
}

/// The labelled input line, with `after` (a button) beside it and the error line below.
pub fn field_input(f: FieldView, after: Option<AnyElement>, t: &Theme, cx: &mut Context<CustomizeDialog>) -> Div {
    let text: Div = if f.shown.is_empty() {
        div().text_color(with_alpha(t.c.faint, 0.8)).child(f.placeholder.to_string())
    } else if f.masked {
        div().text_color(t.c.ink).child("•".repeat(f.shown.chars().count()))
    } else {
        div().text_color(t.c.ink).child(f.shown.clone())
    };
    let id = f.id.clone();
    let border = if f.error.is_some() {
        t.c.text(TextColor::Red)
    } else if f.focused {
        t.c.faint
    } else {
        t.c.rule
    };
    let mut line = div().flex().items_center().gap(r(8.)).child(
        div()
            .id(f.id.element_id())
            .flex_1()
            .min_w_0()
            .h(r(34.))
            .px(r(11.))
            .border_1()
            .border_color(border)
            .rounded(r(9.))
            .flex()
            .items_center()
            .overflow_hidden()
            .text_size(r(13.))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.focus_field(id.clone(), window, cx);
                }),
            )
            .child(text),
    );
    if let Some(after) = after {
        line = line.child(after);
    }
    let mut out = div().flex().flex_col().child(
        div()
            .mb(r(6.))
            .text_size(r(13.))
            .line_height(relative(1.3))
            .text_color(t.c.graphite)
            .child(f.label.to_string()),
    );
    out = out.child(line);
    if let Some(err) = f.error {
        out = out.child(
            div()
                .mt(r(7.))
                .text_size(r(13.))
                .line_height(relative(1.4))
                .text_color(t.c.text(TextColor::Red))
                .child(err.to_string()),
        );
    }
    out
}
