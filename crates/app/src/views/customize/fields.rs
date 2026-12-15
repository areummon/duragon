//! Single-line text fields on the Customize pages (`Field.svelte`, `ApiKeyField.svelte`).
//!
//! Each field is a [`TextField`] made the first time its row renders, with the busy flag and error line of the
//! key operations. A field that edits a stored value (Address, Command, Options) shows the stored text while it
//! is not focused and stores the edit on blur or Enter; key and New provider fields hold only what is typed.
use std::cell::RefCell;
use std::collections::HashMap;

use duragon_core::model::SearchEngine;
use gpui_kit::*;

use crate::theme::{with_alpha, TextColor, Theme};
use crate::ui::r;
use crate::ui::text_field::TextField;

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

    /// Whether the field edits a value already in Settings, rather than holding a draft.
    pub fn is_stored(&self) -> bool {
        matches!(self, Self::Address(_) | Self::Command(_) | Self::Options(_))
    }

    fn element_id(&self) -> SharedString {
        format!("field-{self:?}").into()
    }
}

pub struct Field {
    pub input: Entity<TextField>,
    pub busy: bool,
    pub error: Option<String>,
    _events: Subscription,
}

/// The fields made so far, by id. Rendering makes a missing one, so it sits behind a `RefCell`.
#[derive(Default)]
pub struct Fields(RefCell<HashMap<FieldId, Field>>);

impl Fields {
    pub fn get_mut(&mut self) -> &mut HashMap<FieldId, Field> {
        self.0.get_mut()
    }

    pub fn text(&self, id: &FieldId, cx: &App) -> Option<String> {
        self.0.borrow().get(id).map(|f| f.input.read(cx).text().to_string())
    }

    pub fn input(&self, id: &FieldId) -> Option<Entity<TextField>> {
        self.0.borrow().get(id).map(|f| f.input.clone())
    }

    pub fn input_handles(&self, cx: &App) -> Vec<FocusHandle> {
        self.0.borrow().values().map(|f| f.input.read(cx).focus_handle()).collect()
    }

    pub fn error(&self, id: &FieldId) -> Option<String> {
        self.0.borrow().get(id).and_then(|f| f.error.clone())
    }

    pub fn busy(&self, id: &FieldId) -> bool {
        self.0.borrow().get(id).is_some_and(|f| f.busy)
    }

    /// The field for `id`, made with `initial` as its text the first time it is asked for.
    pub fn ensure(
        &self,
        id: &FieldId,
        initial: impl FnOnce() -> String,
        window: &mut Window,
        cx: &mut Context<CustomizeDialog>,
    ) -> Entity<TextField> {
        if let Some(input) = self.input(id) {
            return input;
        }
        let masked = matches!(id, FieldId::Key(_));
        let text = initial();
        let input = cx.new(|cx| {
            let mut f = TextField::new(cx).placeholder_color(faint_placeholder);
            if masked {
                f = f.masked();
            }
            f.set_text(&text, cx);
            f
        });
        let key = id.clone();
        let events = cx.subscribe_in(&input, window, move |this, _, event, window, cx| {
            this.on_field_event(key.clone(), *event, window, cx);
        });
        self.0.borrow_mut().insert(id.clone(), Field { input: input.clone(), busy: false, error: None, _events: events });
        input
    }
}

pub struct FieldView<'a> {
    pub id: FieldId,
    pub label: &'a str,
    pub placeholder: &'a str,
    /// What a field made now starts with: the stored value, or nothing for a draft.
    pub initial: String,
    /// A problem found elsewhere, like a server that is not answering. A key error wins.
    pub error: Option<String>,
}

/// The labelled input line, with `after` (a button) beside it and the error line below.
pub fn field_input(
    f: FieldView,
    fields: &Fields,
    after: Option<AnyElement>,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> Div {
    let input = fields.ensure(&f.id, || f.initial, window, cx);
    input.update(cx, |i, cx| i.set_placeholder(f.placeholder.to_string(), cx));
    let error = fields.error(&f.id).or(f.error);
    let focused = input.read(cx).is_focused(window);
    let border = if error.is_some() {
        t.c.text(TextColor::Red)
    } else if focused {
        t.c.faint
    } else {
        t.c.rule
    };
    let focus_target = input.clone();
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
            .text_color(t.c.ink)
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                TextField::focus(&focus_target, window, cx);
            })
            .child(input),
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
    if let Some(err) = error {
        out = out.child(
            div()
                .mt(r(7.))
                .text_size(r(13.))
                .line_height(relative(1.4))
                .text_color(t.c.text(TextColor::Red))
                .child(err),
        );
    }
    out
}

/// Placeholder color of the Customize inputs (`color: var(--faint)` at the 0.8 alpha the static fields used).
pub fn faint_placeholder(t: &Theme) -> Hsla {
    with_alpha(t.c.faint, 0.8).into()
}
