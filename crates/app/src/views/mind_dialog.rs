//! Mind editor dialog (`src/lib/components/customize/MindDialog.svelte`, spec 4.22).
//!
//! Creates and edits custom Minds (name, description, how it thinks, voice tone, frequency),
//! offers the 5 starter presets + Blank for new Minds, deletes custom Minds, and saves on `Mod+Enter`.
use duragon_core::model::{Frequency, Riddler, Tone};
use gpui_kit::*;

use crate::effects::blot::blot;
use crate::motion::{presence, tokens, Enter, VisualExt};
use crate::state::{Layer, LayersEvent, MindTarget, Modal, Models};
use crate::theme::{theme, with_alpha, TextColor, ThemeState};
use crate::ui::{self, r};
use crate::verify::test_id::{TestId, TestIdExt};

#[derive(Clone, Copy)]
pub struct MindPreset {
    pub name: &'static str,
    pub description: &'static str,
    pub how_it_thinks: &'static str,
    pub tone: Tone,
    pub frequency: Frequency,
}

/// Starter presets matching `src/lib/api/presets.ts`.
pub const MIND_PRESETS: &[MindPreset] = &[
    MindPreset {
        name: "Staff engineer",
        description: "Reviews designs like it's going to be paged at 3am.",
        how_it_thinks: "Read like a senior engineer reviewing a design doc. Ask about scale, failure modes, data consistency, operational cost, and what happens at the edges. Push on hand-waving like \"just cache it\" or \"it should be fast\". Ignore style and naming.",
        tone: Tone::Blunt,
        frequency: Frequency::Matters,
    },
    MindPreset {
        name: "Editor",
        description: "Wants every sentence to earn its place.",
        how_it_thinks: "Read like a sharp editor. Ask who the piece is for and what it's trying to say. Point at vague claims, buried points, and sentences that say nothing. Never rewrite the writer's words; ask the question that makes them rewrite it.",
        tone: Tone::Plain,
        frequency: Frequency::Matters,
    },
    MindPreset {
        name: "Skeptic",
        description: "Asks for the evidence.",
        how_it_thinks: "Question claims that aren't supported. Ask what the evidence is, what would prove it wrong, and what else could explain it. Notice confident words (always, never, obviously) and test them.",
        tone: Tone::Plain,
        frequency: Frequency::Often,
    },
    MindPreset {
        name: "Socratic tutor",
        description: "Never gives the answer; asks the question that leads to it.",
        how_it_thinks: "The writer is learning. Find the misunderstanding underneath what they wrote and ask the smallest question that would let them discover it. Never state the answer. Encourage when they get it right.",
        tone: Tone::Warm,
        frequency: Frequency::Matters,
    },
    MindPreset {
        name: "Investor",
        description: "Thinks about the market, the money, and the moat.",
        how_it_thinks: "Read like a skeptical early-stage investor. Ask who the customer is, why now, how it makes money, what the competition does, and what would have to be true for this to work. Ignore implementation details.",
        tone: Tone::Blunt,
        frequency: Frequency::Matters,
    },
];

const TONES: &[(Tone, &str)] = &[
    (Tone::Plain, "Plain"),
    (Tone::Warm, "Warm"),
    (Tone::Blunt, "Blunt"),
    (Tone::Riddle, "Riddle"),
];

const FREQS: &[(Frequency, &str)] = &[
    (Frequency::Rarely, "Rarely"),
    (Frequency::Matters, "When it matters"),
    (Frequency::Often, "Often"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ActiveField {
    Name,
    Description,
    HowItThinks,
}

pub struct MindDialog {
    focus: FocusHandle,
    target: Option<MindTarget>,
    active_field: ActiveField,
    name: String,
    description: String,
    how_it_thinks: String,
    tone: Tone,
    frequency: Frequency,
    preset: Option<String>,
    scroll: ScrollHandle,
    /// A save is on its way; the dialog closes when it lands and stays open if it fails.
    saving: bool,
}

impl MindDialog {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        let focus = cx.focus_handle();

        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.library, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();

        cx.subscribe_in(&models.layers, window, |this, _, event, window, cx| match event {
            LayersEvent::Opened(Layer::Modal(Modal::Mind(target))) => {
                this.on_open(target.clone(), window, cx);
            }
            LayersEvent::Closed(Layer::Modal(Modal::Mind(_))) => {
                this.target = None;
            }
            _ => {}
        })
        .detach();

        Self {
            focus,
            target: None,
            active_field: ActiveField::Name,
            name: String::new(),
            description: String::new(),
            how_it_thinks: String::new(),
            tone: Tone::Plain,
            frequency: Frequency::Matters,
            preset: None,
            scroll: ScrollHandle::new(),
            saving: false,
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn on_open(&mut self, target: MindTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.target = Some(target.clone());
        self.active_field = ActiveField::Name;
        self.preset = None;
        match &target {
            MindTarget::Edit(id) => {
                if let Some(r) = Models::get(cx).library.read(cx).minds.iter().find(|m| m.id == *id) {
                    self.name = r.name.clone();
                    self.description = r.description.clone();
                    self.how_it_thinks = r.how_it_thinks.clone();
                    self.tone = r.tone;
                    self.frequency = r.frequency;
                }
            }
            MindTarget::New { .. } => {
                self.name.clear();
                self.description.clear();
                self.how_it_thinks.clear();
                self.tone = Tone::Plain;
                self.frequency = Frequency::Matters;
            }
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Selects a starter preset by name (or `None` for Blank). Used by chips, parity states, and tests.
    pub fn select_preset(&mut self, name: Option<&str>, cx: &mut Context<Self>) {
        match name.and_then(|n| MIND_PRESETS.iter().find(|p| p.name == n)) {
            Some(p) => {
                self.preset = Some(p.name.to_string());
                self.name = p.name.to_string();
                self.description = p.description.to_string();
                self.how_it_thinks = p.how_it_thinks.to_string();
                self.tone = p.tone;
                self.frequency = p.frequency;
            }
            None => {
                self.preset = Some("Blank".to_string());
                self.name.clear();
                self.description.clear();
                self.how_it_thinks.clear();
                self.tone = Tone::Plain;
                self.frequency = Frequency::Matters;
            }
        }
        cx.notify();
    }

    pub fn set_fields(
        &mut self,
        name: impl Into<String>,
        description: impl Into<String>,
        how_it_thinks: impl Into<String>,
        tone: Tone,
        frequency: Frequency,
        cx: &mut Context<Self>,
    ) {
        self.name = name.into();
        self.description = description.into();
        self.how_it_thinks = how_it_thinks.into();
        self.tone = tone;
        self.frequency = frequency;
        cx.notify();
    }

    pub fn is_valid(&self) -> bool {
        !self.name.trim().is_empty() && !self.how_it_thinks.trim().is_empty()
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.close(|layer| matches!(layer, Layer::Modal(Modal::Mind(_))), window, cx);
        });
    }

    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_valid() || self.saving {
            return;
        }
        let (id, assign) = match &self.target {
            Some(MindTarget::Edit(id)) => (id.clone(), false),
            Some(MindTarget::New { assign }) => (String::new(), *assign),
            None => return,
        };
        let riddler = Riddler {
            id,
            name: self.name.trim().to_string(),
            description: self.description.trim().to_string(),
            how_it_thinks: self.how_it_thinks.trim().to_string(),
            tone: self.tone,
            frequency: self.frequency,
            builtin: false,
        };
        self.saving = true;
        let weak = cx.weak_entity();
        let handle = window.window_handle();
        Models::cloned(cx).library.update(cx, |lib, cx| {
            lib.save_mind(
                riddler,
                assign,
                move |saved, cx| {
                    let _ = weak.update(cx, |d, cx| {
                        d.saving = false;
                        cx.notify();
                    });
                    if saved {
                        let _ = cx.update_window(handle, |_, window, cx| {
                            Models::cloned(cx).layers.update(cx, |l, cx| {
                                l.close(|layer| matches!(layer, Layer::Modal(Modal::Mind(_))), window, cx);
                            });
                        });
                    }
                },
                cx,
            )
        });
    }

    pub fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(MindTarget::Edit(id)) = self.target.clone() else {
            return;
        };
        self.close(window, cx);
        Models::cloned(cx).library.update(cx, |lib, cx| lib.delete_mind(id, cx));
    }

    fn on_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let mod_key = k.modifiers.control || k.modifiers.platform;
        if mod_key && matches!(k.key.as_str(), "enter" | "return") {
            cx.stop_propagation();
            self.save(window, cx);
            return;
        }
        if mod_key || k.modifiers.alt {
            return;
        }
        match k.key.as_str() {
            "tab" => {
                self.active_field = match (self.active_field, k.modifiers.shift) {
                    (ActiveField::Name, false) => ActiveField::Description,
                    (ActiveField::Description, false) => ActiveField::HowItThinks,
                    (ActiveField::HowItThinks, false) => ActiveField::Name,
                    (ActiveField::Name, true) => ActiveField::HowItThinks,
                    (ActiveField::Description, true) => ActiveField::Name,
                    (ActiveField::HowItThinks, true) => ActiveField::Description,
                };
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                let buf = self.active_buf_mut();
                if buf.pop().is_some() {
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "enter" | "return" if self.active_field == ActiveField::HowItThinks => {
                self.how_it_thinks.push('\n');
                cx.stop_propagation();
                cx.notify();
            }
            "space" => {
                self.push_text(" ");
                cx.stop_propagation();
                cx.notify();
            }
            _ => {
                if let Some(ch) = &k.key_char {
                    if !ch.is_empty() && !ch.chars().all(|c| c.is_control()) {
                        self.push_text(ch);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }
        }
    }

    fn active_buf_mut(&mut self) -> &mut String {
        match self.active_field {
            ActiveField::Name => &mut self.name,
            ActiveField::Description => &mut self.description,
            ActiveField::HowItThinks => &mut self.how_it_thinks,
        }
    }

    fn push_text(&mut self, text: &str) {
        let limit = match self.active_field {
            ActiveField::Name => Some(40),
            ActiveField::Description => Some(120),
            ActiveField::HowItThinks => None,
        };
        let buf = self.active_buf_mut();
        for c in text.chars() {
            if let Some(max) = limit {
                if buf.chars().count() >= max {
                    break;
                }
            }
            buf.push(c);
        }
    }
}

impl Render for MindDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let models = Models::get(cx).clone();
        let active_target = models
            .layers
            .read(cx)
            .stack()
            .filter_map(|l| match l {
                Layer::Modal(Modal::Mind(t)) => Some(t.clone()),
                _ => None,
            })
            .last();
        let open = active_target.is_some();
        let Some(scrim_v) = presence("mind-dialog-scrim", open, Enter::Veil { ms: 200 }, window, cx) else {
            return div().into_any_element();
        };
        let card_v = presence("mind-dialog-card", open, Enter::Pop { from: 0.98, ms: 200 }, window, cx);
        let t = theme(cx);

        let editing = match active_target.as_ref().or(self.target.as_ref()) {
            Some(MindTarget::Edit(id)) => models.library.read(cx).minds.iter().find(|m| m.id == *id).cloned(),
            _ => None,
        };
        let title = match &editing {
            Some(r) => format!("Edit {}", r.name),
            None => "New Mind".to_string(),
        };
        let ph = &MIND_PRESETS[0];
        let valid = self.is_valid();

        let mut layer = div()
            .id("mind-dialog-layer")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(r(24.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .id("mind-dialog-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(t.c.veil_soft)
                    .opacity(scrim_v.opacity)
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.close(window, cx);
                        }),
                    ),
            );

        if let Some(v) = card_v {
            let close_btn = ui::close_button(
                "mind-dialog-close",
                Some(Box::new(|_, window, cx| {
                    Models::cloned(cx).layers.update(cx, |l, cx| {
                        l.close(|layer| matches!(layer, Layer::Modal(Modal::Mind(_))), window, cx);
                    });
                })),
                window,
                cx,
            );

            let mut card = div()
                .test_id(TestId::MindDialog)
                .relative()
                .w(r(622.))
                .max_w_full()
                .max_h_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .px(r(32.))
                .py(r(24.))
                .rounded(r(14.))
                .bg(t.c.paper)
                .shadow(ui::shadows(&t.shadow.lift))
                .text_size(r(14.))
                .line_height(relative(1.4))
                .text_color(t.c.ink)
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().absolute().top(r(18.)).right(r(18.)).child(close_btn))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(r(8.))
                        .text_size(r(19.))
                        .line_height(relative(1.3))
                        .font_weight(FontWeight::MEDIUM)
                        .child(blot("duragon", r(14.), t.c.riddle))
                        .child(title),
                )
                .child(
                    div()
                        .mt(r(6.))
                        .max_w(r(500.))
                        .text_size(r(13.5))
                        .text_color(t.c.graphite)
                        .child("A Mind reads your notes: what it looks for, and how it asks. Give any note the one it needs."),
                );

            // Starter presets (new only)
            if editing.is_none() {
                let mut chips = div().flex().flex_wrap().gap(r(6.));
                for p in MIND_PRESETS {
                    let selected = self.preset.as_deref() == Some(p.name);
                    let pname = p.name;
                    let on_click = cx.listener(move |this, _, _, cx| this.select_preset(Some(pname), cx));
                    chips = chips.child(render_chip(
                        TestId::MindPreset(pname.into()).element_id(),
                        pname,
                        selected,
                        &t,
                        window,
                        cx,
                        on_click,
                    ));
                }
                let blank_selected = self.preset.as_deref() == Some("Blank");
                let on_blank = cx.listener(|this, _, _, cx| this.select_preset(None, cx));
                chips = chips.child(render_chip(
                    TestId::MindPreset("Blank".into()).element_id(),
                    "Blank",
                    blank_selected,
                    &t,
                    window,
                    cx,
                    on_blank,
                ));

                card = card.child(
                    div()
                        .mt(r(20.))
                        .flex()
                        .flex_col()
                        .child(div().mb(r(10.)).text_size(r(13.)).text_color(t.c.faint).child("Start from"))
                        .child(chips),
                );
            }

            // Name field
            card = card.child(self.render_input_field(
                "mind-field-name",
                "Name",
                None,
                &self.name,
                ph.name,
                ActiveField::Name,
                false,
                &t,
                cx,
            ));

            // Description field
            card = card.child(self.render_input_field(
                "mind-field-desc",
                "Description",
                Some("Shown when you pick it"),
                &self.description,
                ph.description,
                ActiveField::Description,
                false,
                &t,
                cx,
            ));

            // How it thinks textarea
            card = card.child(self.render_input_field(
                "mind-field-how",
                "How it thinks",
                Some("What it looks for, pushes on, and leaves alone"),
                &self.how_it_thinks,
                "Read like a senior engineer reviewing a design doc. Ask about scale and failure. Ignore style.",
                ActiveField::HowItThinks,
                true,
                &t,
                cx,
            ));

            // Voice chips
            let mut tone_chips = div().flex().flex_wrap().gap(r(6.));
            for &(tone_val, label) in TONES {
                let selected = self.tone == tone_val;
                let on_click = cx.listener(move |this, _, _, cx| {
                    this.tone = tone_val;
                    cx.notify();
                });
                tone_chips = tone_chips.child(render_chip(
                    ElementId::Name(format!("mind-tone-{}", tone_val.as_str()).into()),
                    label,
                    selected,
                    &t,
                    window,
                    cx,
                    on_click,
                ));
            }
            card = card.child(
                div()
                    .mt(r(20.))
                    .flex()
                    .flex_col()
                    .child(div().mb(r(8.)).text_size(r(13.5)).font_weight(FontWeight::MEDIUM).child("Voice"))
                    .child(tone_chips),
            );

            // Frequency chips
            let mut freq_chips = div().flex().flex_wrap().gap(r(6.));
            for &(freq_val, label) in FREQS {
                let selected = self.frequency == freq_val;
                let on_click = cx.listener(move |this, _, _, cx| {
                    this.frequency = freq_val;
                    cx.notify();
                });
                freq_chips = freq_chips.child(render_chip(
                    ElementId::Name(format!("mind-freq-{}", freq_val.as_str()).into()),
                    label,
                    selected,
                    &t,
                    window,
                    cx,
                    on_click,
                ));
            }
            card = card.child(
                div()
                    .mt(r(20.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .mb(r(8.))
                            .text_size(r(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child("How often it speaks up"),
                    )
                    .child(freq_chips),
            );

            // Actions row
            let mut actions = div().mt(r(26.)).flex().items_center().gap(r(6.));
            if editing.is_some() {
                let del_id = TestId::MindDelete.element_id();
                let (del_hov, on_del_hov) = ui::hover(&del_id, window, cx);
                let del_fg = ui::color(
                    "mind-del-fg",
                    if del_hov { t.c.text(TextColor::Red) } else { t.c.faint },
                    tokens::UI,
                    window,
                    cx,
                );
                actions = actions.child(
                    div()
                        .test_id(TestId::MindDelete)
                        .flex()
                        .items_center()
                        .h(r(36.))
                        .px(r(14.))
                        .text_size(r(14.))
                        .text_color(del_fg)
                        .cursor(crate::cursors::hand())
                        .on_hover(on_del_hov)
                        .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx)))
                        .child("Delete"),
                );
            }
            actions = actions.child(div().flex_1());

            let cancel_id = TestId::MindCancel.element_id();
            let (cancel_hov, on_cancel_hov) = ui::hover(&cancel_id, window, cx);
            let cancel_fg = ui::color(
                "mind-cancel-fg",
                if cancel_hov { t.c.ink } else { t.c.graphite },
                tokens::UI,
                window,
                cx,
            );
            actions = actions.child(
                div()
                    .test_id(TestId::MindCancel)
                    .flex()
                    .items_center()
                    .h(r(36.))
                    .px(r(14.))
                    .text_size(r(14.))
                    .text_color(cancel_fg)
                    .cursor(crate::cursors::hand())
                    .on_hover(on_cancel_hov)
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
                    .child("Cancel"),
            );

            let save_label = if editing.is_some() { "Save" } else { "Create Mind" };
            let mut save_btn = div()
                .test_id(TestId::MindSave)
                .flex()
                .items_center()
                .justify_center()
                .h(r(36.))
                .px(r(18.))
                .rounded_full()
                .bg(t.c.ink)
                .text_color(t.c.paper)
                .text_size(r(14.))
                .child(save_label);
            if valid {
                save_btn = save_btn
                    .cursor(crate::cursors::hand())
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
            } else {
                save_btn = save_btn.opacity(0.35);
            }
            actions = actions.child(save_btn);
            card = card.child(actions);

            layer = layer.child(card.visual("mind-dialog-visual", v));
        }

        layer.into_any_element()
    }
}

impl MindDialog {
    #[allow(clippy::too_many_arguments)]
    fn render_input_field(
        &self,
        id: &'static str,
        label: &'static str,
        hint: Option<&'static str>,
        value: &str,
        placeholder: &'static str,
        field: ActiveField,
        multiline: bool,
        t: &crate::theme::Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let focused = self.active_field == field;
        let border = if focused { t.c.faint } else { t.c.rule };

        let mut lab_row = div()
            .mb(r(8.))
            .flex()
            .items_baseline()
            .gap(r(6.))
            .child(div().text_size(r(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.c.ink).child(label));
        if let Some(h) = hint {
            lab_row = lab_row.child(div().text_size(r(12.5)).text_color(t.c.faint).child(h));
        }

        let content = if value.is_empty() {
            div().text_color(with_alpha(t.c.faint, 0.8)).child(placeholder)
        } else {
            div().text_color(t.c.ink).child(value.to_string())
        };

        let mut box_el = div()
            .id(id)
            .w_full()
            .border_1()
            .border_color(border)
            .rounded(r(10.))
            .text_size(r(14.5))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.active_field = field;
                    window.focus(&this.focus, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(content);

        box_el = if multiline {
            box_el.min_h(r(120.)).px(r(14.)).py(r(10.)).line_height(relative(1.5))
        } else {
            box_el.h(r(42.)).px(r(14.)).flex().items_center()
        };

        div().mt(r(20.)).flex().flex_col().child(lab_row).child(box_el)
    }
}

fn render_chip(
    id: ElementId,
    label: &'static str,
    selected: bool,
    t: &crate::theme::Theme,
    window: &mut Window,
    cx: &mut App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (hovered, on_hover) = ui::hover(&id, window, cx);
    let border = if selected {
        t.c.ink
    } else if hovered {
        t.c.faint
    } else {
        t.c.rule
    };
    let bg = if selected { t.c.ink } else { with_alpha(t.c.paper, 0.0) };
    let fg = if selected { t.c.paper } else { t.c.ink };

    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(r(32.))
        .px(r(12.))
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_size(r(13.5))
        .line_height(relative(1.0))
        .text_color(fg)
        .cursor(crate::cursors::hand())
        .on_hover(on_hover)
        .on_click(on_click)
        .child(label)
}
