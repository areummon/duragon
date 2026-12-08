//! Providers page (`ProvidersPage.svelte`, `JobRow.svelte`, `ModelPicker.svelte`,
//! `ProvidersPanel.svelte`, `WebSearchPanel.svelte`, spec 4.21).
use std::collections::{HashMap, HashSet};

use duragon_core::model::{
    ProviderConfig, ProviderKind, ProviderCredentialStatus, SearchEngine, SearchStatus, Settings, ThinkingLevel,
    DEFAULT_PROVIDER_ID,
};
use gpui_kit::*;

use crate::motion::tokens;
use crate::state::{Models, ServerState};
use crate::theme::{with_alpha, TextColor, Theme};
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};

use super::controls::section_head;
use super::fields::{field_input, FieldId, FieldState, FieldView, KeyTarget};
use super::CustomizeDialog;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobKind {
    Read,
    Chat,
    Draw,
}

impl JobKind {
    pub const ALL: [JobKind; 3] = [JobKind::Read, JobKind::Chat, JobKind::Draw];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Read => "Reading",
            Self::Chat => "Chat",
            Self::Draw => "Drawing",
        }
    }

    pub const fn desc(self) -> &'static str {
        match self {
            Self::Read => "Reads along and asks in the margin.",
            Self::Chat => "Answers in the side chat, and when you say its name.",
            Self::Draw => "Sketches beside your notes.",
        }
    }

    pub fn provider_id(self, s: &Settings) -> &str {
        match self {
            Self::Read => &s.read_provider,
            Self::Chat => &s.chat_provider,
            Self::Draw => &s.draw_provider,
        }
    }

    pub fn model(self, s: &Settings) -> &str {
        match self {
            Self::Read => &s.read_model,
            Self::Chat => &s.chat_model,
            Self::Draw => &s.draw_model,
        }
    }

    pub fn thinking(self, s: &Settings) -> ThinkingLevel {
        match self {
            Self::Read => s.read_thinking,
            Self::Chat => s.chat_thinking,
            Self::Draw => s.draw_thinking,
        }
    }
}

pub const THINKING_LEVELS: &[(ThinkingLevel, &str)] = &[
    (ThinkingLevel::Default, "Auto"),
    (ThinkingLevel::Low, "Low"),
    (ThinkingLevel::Medium, "Medium"),
    (ThinkingLevel::High, "High"),
    (ThinkingLevel::XHigh, "Highest"),
];

pub fn thinking_label(level: ThinkingLevel) -> &'static str {
    THINKING_LEVELS
        .iter()
        .find(|(l, _)| *l == level)
        .map(|(_, name)| *name)
        .unwrap_or("Auto")
}

#[derive(Clone, Debug)]
pub enum Access {
    Local,
    Saved(String),
    System(Option<String>),
    Missing,
    Unknown,
    Checking,
    Running(Vec<String>),
    Stopped(String),
}

impl Access {
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Local | Self::Saved(_) | Self::System(_) | Self::Running(_))
    }

    pub fn text(&self) -> String {
        match self {
            Self::Local => "On this computer".into(),
            Self::Saved(masked) => masked.clone(),
            Self::System(_) => "Key from your system".into(),
            Self::Missing => "Needs a key".into(),
            Self::Unknown => "Key can’t be read".into(),
            Self::Checking => "Checking…".into(),
            Self::Stopped(_) => "Can’t be reached".into(),
            Self::Running(models) => match models.len() {
                0 => "No models yet".into(),
                1 => "1 model".into(),
                n => format!("{n} models"),
            },
        }
    }
}

#[derive(Clone)]
pub struct ProviderView {
    pub provider: ProviderConfig,
    pub access: Access,
    pub saved: bool,
    pub jobs: Vec<JobKind>,
    pub listed: bool,
}

impl ProviderView {
    pub fn models(&self) -> Vec<String> {
        if let Access::Running(models) = &self.access {
            return models.clone();
        }
        if !self.provider.models.is_empty()
            || self.provider.kind.needs_key()
            || self.provider.kind.is_local_server()
        {
            self.provider.models.clone()
        } else {
            vec!["default".into()]
        }
    }

    pub fn problem(&self) -> Option<String> {
        match &self.access {
            Access::Missing => Some(format!("{} needs a key", self.provider.name)),
            Access::Stopped(_) => Some(format!("{} can’t be reached", self.provider.name)),
            Access::Unknown => Some(format!("{}’s key can’t be read", self.provider.name)),
            _ => None,
        }
    }
}

pub fn build_provider_views(
    s: &Settings,
    statuses: &[ProviderCredentialStatus],
    lookup_failed: bool,
    servers: &HashMap<String, ServerState>,
) -> Vec<ProviderView> {
    let providers = s.resolved_providers();
    let mut views: Vec<ProviderView> = providers
        .into_iter()
        .map(|provider| {
            let status = statuses.iter().find(|st| st.provider_id == provider.id);
            let access = if provider.kind.is_local_server() {
                match servers.get(&provider.id) {
                    Some(ServerState::Running(m)) => Access::Running(m.clone()),
                    Some(ServerState::Stopped(r)) => Access::Stopped(r.clone()),
                    _ => Access::Checking,
                }
            } else if !provider.kind.needs_key() {
                Access::Local
            } else if status.is_some_and(|st| st.has_stored_key) {
                Access::Saved(
                    status
                        .and_then(|st| st.masked_key.clone())
                        .unwrap_or_else(|| "Key saved".into()),
                )
            } else if status.is_some_and(|st| st.has_env_key) {
                Access::System(status.and_then(|st| st.env_var.clone()))
            } else if status.and_then(|st| st.error.as_ref()).is_some() || lookup_failed {
                Access::Unknown
            } else {
                Access::Missing
            };
            ProviderView {
                saved: status.is_some_and(|st| st.has_stored_key),
                provider,
                access,
                jobs: Vec::new(),
                listed: false,
            }
        })
        .collect();

    for job in JobKind::ALL {
        let pid = job.provider_id(s);
        let idx = views
            .iter()
            .position(|v| v.provider.id == pid)
            .or_else(|| views.iter().position(|v| v.provider.id == DEFAULT_PROVIDER_ID))
            .unwrap_or(0);
        if let Some(v) = views.get_mut(idx) {
            v.jobs.push(job);
        }
    }
    for v in &mut views {
        v.listed = v.access.is_ready() || !v.provider.builtin || !v.jobs.is_empty();
    }
    views
}

pub fn job_provider<'a>(views: &'a [ProviderView], s: &Settings, job: JobKind) -> Option<&'a ProviderView> {
    let pid = job.provider_id(s);
    views
        .iter()
        .find(|v| v.provider.id == pid)
        .or_else(|| views.iter().find(|v| v.provider.id == DEFAULT_PROVIDER_ID))
        .or_else(|| views.first())
}

pub fn needs_attention(views: &[ProviderView], s: &Settings, search: Option<&SearchStatus>) -> bool {
    let job_warn = JobKind::ALL
        .iter()
        .any(|&job| job_provider(views, s, job).and_then(|v| v.problem()).is_some());
    let search_warn = search.is_some_and(|st| st.pinned.is_some() && !st.available);
    job_warn || search_warn
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpenJobPicker {
    Model(JobKind),
    Thinking(JobKind),
    /// The Voice page's voice and speech-to-text pickers.
    Voice,
    Listen,
}

#[derive(Default)]
pub struct ProvidersUiState {
    pub open_picker: Option<OpenJobPicker>,
    pub model_query: String,
    pub add_menu_open: bool,
    pub expanded_providers: HashSet<String>,
    pub changing_address: HashSet<String>,
    /// The New provider form is open.
    pub creating: bool,
    pub new_kind: Option<ProviderKind>,
    pub pinned_providers: HashSet<String>,
    pub fields: HashMap<FieldId, FieldState>,
    pub active_field: Option<FieldId>,
    pub search_menu_open: bool,
    pub expanded_search: HashSet<SearchEngine>,
}

impl ProvidersUiState {
    /// The New provider form has a name, and an address or a command.
    pub fn new_ready(&self) -> bool {
        let kind = self.new_kind.unwrap_or(ProviderKind::OpenAi);
        let reach = if super::new_needs_address(kind) { super::fields::NewField::Address } else { super::fields::NewField::Command };
        let filled = |f| self.fields.get(&FieldId::New(f)).is_some_and(|s| !s.text().trim().is_empty());
        filled(super::fields::NewField::Name) && filled(reach)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    s: &Settings,
    views: &[ProviderView],
    cred_error: Option<&str>,
    search_status: Option<&SearchStatus>,
    search_error: Option<&str>,
    ui_state: &ProvidersUiState,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> AnyElement {
    // 1. Models section (3 JobRows)
    let mut jobs_card = div()
        .mt(r(20.))
        .border_1()
        .border_color(t.c.rule)
        .rounded(r(12.))
        .flex()
        .flex_col();

    for (i, job) in JobKind::ALL.into_iter().enumerate() {
        let Some(current) = job_provider(views, s, job) else {
            continue;
        };
        let model = job.model(s);
        let model_label = if model.is_empty() { "Choose model" } else { model };
        let problem = current.problem();
        let model_open = ui_state.open_picker == Some(OpenJobPicker::Model(job));
        let thinking_open = ui_state.open_picker == Some(OpenJobPicker::Thinking(job));

        let mut name_line = div()
            .flex()
            .items_baseline()
            .gap(r(8.))
            .min_w_0()
            .child(
                div()
                    .flex_none()
                    .text_size(r(13.5))
                    .line_height(relative(1.3))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.c.ink)
                    .child(job.name()),
            );
        if let Some(prob) = problem {
            name_line = name_line.child(
                div()
                    .flex()
                    .items_center()
                    .gap(r(5.))
                    .text_size(r(12.))
                    .text_color(t.c.graphite)
                    .child(div().size(r(6.)).rounded_full().bg(t.c.bulb))
                    .child(prob),
            );
        } else {
            name_line = name_line.child(
                div()
                    .text_size(r(12.))
                    .text_color(t.c.faint)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(current.provider.name.clone()),
            );
        }

        let model_trigger = ui::select_trigger(
            SharedString::from(format!("job-model-{}", job.name())),
            model_label.to_string(),
            model_open,
            window,
            cx,
        )
        .w(r(172.))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.toggle_job_picker(OpenJobPicker::Model(job), window, cx);
            }),
        );

        let mut model_ctrl = div().relative().w(r(172.)).flex_none().child(model_trigger);
        if model_open {
            model_ctrl = model_ctrl.child(render_model_picker(job, current, views, model, &ui_state.model_query, t, window, cx));
        }

        let think_trigger = ui::select_trigger(
            SharedString::from(format!("job-think-{}", job.name())),
            thinking_label(job.thinking(s)),
            thinking_open,
            window,
            cx,
        )
        .min_w(r(104.))
        .w(r(104.))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.toggle_job_picker(OpenJobPicker::Thinking(job), window, cx);
            }),
        );

        let mut think_ctrl = div().relative().w(r(104.)).flex_none().child(think_trigger);
        if thinking_open {
            think_ctrl = think_ctrl.child(render_thinking_picker(job, job.thinking(s), t, window, cx));
        }

        let mut row = div()
            .flex()
            .items_center()
            .gap(r(10.))
            .min_h(r(60.))
            .py(r(10.))
            .pl(r(16.))
            .pr(r(14.));
        if i > 0 {
            row = row.border_t_1().border_color(t.c.rule);
        }
        row = row
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pr(r(6.))
                    .flex()
                    .flex_col()
                    .child(name_line)
                    .child(div().mt(r(2.)).text_size(r(12.5)).line_height(relative(1.4)).text_color(t.c.faint).child(job.desc())),
            )
            .child(model_ctrl)
            .child(think_ctrl);

        jobs_card = jobs_card.child(row);
    }

    // 2. ProvidersPanel
    let shown: Vec<&ProviderView> = views
        .iter()
        .filter(|v| v.listed || ui_state.pinned_providers.contains(&v.provider.id))
        .collect();
    let others: Vec<&ProviderView> = views
        .iter()
        .filter(|v| !v.listed && !ui_state.pinned_providers.contains(&v.provider.id))
        .collect();

    let add_btn = div()
        .id("providers-add-btn")
        .flex()
        .items_center()
        .gap(r(6.))
        .h(r(30.))
        .pl(r(11.))
        .pr(r(14.))
        .rounded_full()
        .border_1()
        .border_color(if ui_state.add_menu_open { t.c.faint } else { t.c.rule })
        .text_size(r(13.))
        .text_color(t.c.ink)
        .cursor(crate::cursors::hand())
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.providers_ui.add_menu_open = !this.providers_ui.add_menu_open;
                this.providers_ui.open_picker = None;
                cx.notify();
            }),
        )
        .child(icon_with_stroke(Icon::Plus, r(14.), Stroke::W15).text_color(t.c.ink))
        .child("Add");

    let mut adder = div().relative().flex_none().child(add_btn);
    if ui_state.add_menu_open {
        let vh = f32::from(window.viewport_size().height);
        let add_max_h = (vh - 160.0).clamp(120.0, 300.0);
        let mut menu_content = div()
            .id("providers-add-list")
            .w(r(260.))
            .max_h(px(add_max_h))
            .overflow_y_scroll()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col();
        let local_others: Vec<&&ProviderView> = others.iter().filter(|v| v.provider.kind.is_local_server()).collect();
        let http_others: Vec<&&ProviderView> = others.iter().filter(|v| !v.provider.kind.is_local_server()).collect();
        for (heading, group) in [("On this computer", local_others), ("With an API key", http_others)] {
            if group.is_empty() {
                continue;
            }
            menu_content = menu_content.child(
                div()
                    .px(r(10.))
                    .pt(r(8.))
                    .pb(r(4.))
                    .text_size(r(12.))
                    .text_color(t.c.faint)
                    .child(heading),
            );
            for v in group {
                let pid = v.provider.id.clone();
                let first_field = match v.provider.kind {
                    k if k.needs_key() => FieldId::Key(KeyTarget::Provider(pid.clone())),
                    k if k.is_local_server() => FieldId::Address(pid.clone()),
                    _ => FieldId::Command(pid.clone()),
                };
                menu_content = menu_content.child(
                    div()
                        .id(SharedString::from(format!("add-prov-{pid}")))
                        .px(r(10.))
                        .py(r(6.))
                        .rounded(r(7.))
                        .text_size(r(13.5))
                        .text_color(t.c.ink)
                        .cursor(crate::cursors::hand())
                        .hover(|st| st.bg(t.c.shelf))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.providers_ui.add_menu_open = false;
                                this.providers_ui.pinned_providers.insert(pid.clone());
                                this.providers_ui.expanded_providers.insert(pid.clone());
                                this.focus_field(first_field.clone(), window, cx);
                                cx.notify();
                            }),
                        )
                        .child(v.provider.name.clone()),
                );
            }
            menu_content = menu_content.child(ui::menu_separator(cx));
        }
        menu_content = menu_content.child(
            div()
                .id("add-prov-custom")
                .px(r(10.))
                .py(r(6.))
                .rounded(r(7.))
                .text_size(r(13.5))
                .text_color(t.c.ink)
                .cursor(crate::cursors::hand())
                .hover(|st| st.bg(t.c.shelf))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.providers_ui.add_menu_open = false;
                        this.begin_new_provider(window, cx);
                    }),
                )
                .child("Something else…"),
        );
        if let Some(pop) = ui::popover("providers-add-pop", true, false, menu_content, window, cx) {
            adder = adder.child(deferred(div().absolute().right_0().top(r(36.)).child(pop)).with_priority(35));
        }
    }

    let mut prov_list = div()
        .mt(r(12.))
        .border_1()
        .border_color(t.c.rule)
        .rounded(r(12.))
        .flex()
        .flex_col();

    let creating = ui_state.creating;
    if creating {
        prov_list = prov_list.child(render_new_provider(ui_state, ui_state.new_ready(), t, cx));
    }

    for (i, v) in shown.iter().enumerate() {
        let pid = v.provider.id.clone();
        let expanded = ui_state.expanded_providers.contains(&pid);
        let jobs_text = if v.jobs.is_empty() {
            String::new()
        } else {
            let names: Vec<&str> = v.jobs.iter().map(|j| j.name()).collect();
            format!("for {}", names.join(", "))
        };
        let status_text = v.access.text();
        let has_warn = v.problem().is_some();

        let head_pid = pid.clone();
        let head = div()
            .id(SharedString::from(format!("prov-head-{pid}")))
            .flex()
            .items_center()
            .gap(r(12.))
            .min_h(r(48.))
            .px(r(16.))
            .py(r(10.))
            .cursor(crate::cursors::hand())
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.providers_ui.expanded_providers.remove(&head_pid) {
                    this.providers_ui.expanded_providers.insert(head_pid.clone());
                }
                cx.notify();
            }))
            .child(
                div()
                    .text_size(r(13.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.c.ink)
                    .child(v.provider.name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(r(12.5))
                    .text_color(t.c.faint)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(jobs_text),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(r(6.))
                    .text_size(r(12.5))
                    .text_color(if has_warn { t.c.graphite } else { t.c.faint })
                    .children(has_warn.then(|| div().size(r(6.)).rounded_full().bg(t.c.bulb)))
                    .child(status_text),
            )
            .child(
                icon_with_stroke(
                    if expanded { Icon::ChevronDown } else { Icon::ChevronRight },
                    r(14.),
                    Stroke::W17,
                )
                .text_color(t.c.faint),
            );

        let mut item = div().flex().flex_col();
        if i > 0 || creating {
            item = item.border_t_1().border_color(t.c.rule);
        }
        item = item.child(head);

        if expanded {
            item = item.child(render_provider_body(v, search_status, ui_state, t, cx));
        }

        prov_list = prov_list.child(item);
    }

    let mut providers_panel = div()
        .mt(r(28.))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_end()
                .justify_between()
                .gap(r(20.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_size(r(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.c.ink).child("Providers"))
                        .child(
                            div()
                                .mt(r(3.))
                                .text_size(r(13.))
                                .text_color(t.c.faint)
                                .child("Where models come from. A key goes only to its own provider."),
                        ),
                )
                .child(adder),
        );
    if let Some(err) = cred_error {
        providers_panel = providers_panel.child(div().mt(r(12.)).text_size(r(13.)).text_color(t.c.text(TextColor::Red)).child(format!("{err}.")));
    }
    providers_panel = providers_panel.child(prov_list);

    // 3. Web search section
    let web_section = render_web_search(s, search_status, search_error, ui_state, t, window, cx);

    div()
        .flex()
        .flex_col()
        .child(section_head("Models", "Which model does each job, and how hard it thinks.", t))
        .child(jobs_card)
        .child(providers_panel)
        .child(web_section)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_model_picker(
    job: JobKind,
    current: &ProviderView,
    views: &[ProviderView],
    current_model: &str,
    query: &str,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> AnyElement {
    let typed = query.trim();
    let q = typed.to_ascii_lowercase();

    let mut choices: Vec<&ProviderView> = vec![current];
    for v in views {
        if v.provider.id != current.provider.id && v.access.is_ready() {
            choices.push(v);
        }
    }

    let vh = f32::from(window.viewport_size().height);
    let list_max_h = (vh - 200.0).clamp(120.0, 280.0);
    let mut list = div()
        .id("model-picker-list")
        .max_h(px(list_max_h))
        .overflow_y_scroll()
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .flex()
        .flex_col()
        .p(r(4.));
    type Group = (String, String, Vec<(String, String)>);
    let mut groups: Vec<Group> = Vec::new();
    for v in &choices {
        let mut models = v.models();
        if v.provider.id == current.provider.id && !current_model.is_empty() && !models.iter().any(|m| m == current_model) {
            models.insert(0, current_model.to_string());
        }
        let matches: Vec<String> = if q.is_empty() || v.provider.name.to_ascii_lowercase().contains(&q) {
            models
        } else {
            models.into_iter().filter(|m| m.to_ascii_lowercase().contains(&q)).collect()
        };
        if !matches.is_empty() {
            groups.push((v.provider.name.clone(), v.provider.id.clone(), matches.into_iter().map(|m| (m.clone(), m)).collect()));
        }
    }
    if !typed.is_empty() {
        let free: Vec<(String, String)> = choices
            .iter()
            .filter(|v| !groups.iter().any(|(_, pid, ms)| *pid == v.provider.id && ms.iter().any(|(m, _)| m == typed)))
            .map(|v| (typed.to_string(), v.provider.name.clone()))
            .collect();
        if !free.is_empty() {
            groups.push((format!("Use “{typed}” with"), String::new(), free));
        }
    }
    for (label, group_pid, entries) in groups {
        list = list.child(div().px(r(10.)).pt(r(8.)).pb(r(4.)).text_size(r(12.)).text_color(t.c.faint).child(label.clone()));
        for (m, text) in entries {
            let free_group = group_pid.is_empty();
            let pid = if free_group {
                choices.iter().find(|v| v.provider.name == text).map(|v| v.provider.id.clone()).unwrap_or_default()
            } else {
                group_pid.clone()
            };
            let is_cur = pid == current.provider.id && m == current_model;
            let model_name = m.clone();
            let opt_id = ElementId::Name(format!("mp-{}-{pid}-{m}", job.name()).into());
            let (hov, on_hov) = ui::hover(&opt_id, window, cx);
            let bg = ui::color(
                (opt_id.clone(), "bg"),
                if hov || is_cur { t.c.riddle_wash } else { with_alpha(t.c.riddle_wash, 0.0) },
                tokens::UI_FAST,
                window,
                cx,
            );
            let mut opt = div()
                .id(opt_id)
                .flex()
                .items_center()
                .justify_between()
                .gap(r(8.))
                .h(r(30.))
                .px(r(10.))
                .rounded(r(7.))
                .bg(bg)
                .text_size(r(13.))
                .text_color(t.c.ink)
                .cursor(crate::cursors::hand())
                .on_hover(on_hov)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.providers_ui.open_picker = None;
                        this.providers_ui.model_query.clear();
                        if is_cur || pid.is_empty() {
                            cx.notify();
                            return;
                        }
                        let pid = pid.clone();
                        let model_name = model_name.clone();
                        Models::cloned(cx).settings.update(cx, |st, cx| {
                            st.update(
                                move |s| match job {
                                    JobKind::Read => {
                                        s.read_provider = pid;
                                        s.read_model = model_name;
                                    }
                                    JobKind::Chat => {
                                        s.chat_provider = pid;
                                        s.chat_model = model_name;
                                    }
                                    JobKind::Draw => {
                                        s.draw_provider = pid;
                                        s.draw_model = model_name;
                                    }
                                },
                                cx,
                            );
                        });
                        cx.notify();
                    }),
                )
                .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().child(text));
            if is_cur {
                opt = opt.child(icon_with_stroke(Icon::Check, r(14.), Stroke::W16).text_color(t.c.graphite));
            }
            list = list.child(opt);
        }
    }

    let search_text = if query.is_empty() {
        div().text_color(with_alpha(t.c.faint, 0.8)).child("Filter or type model…")
    } else {
        div().text_color(t.c.ink).child(query.to_string())
    };

    let card = div()
        .id("model-picker-card")
        .w(r(280.))
        .max_h(px(list_max_h + 44.0))
        .overflow_hidden()
        .rounded(r(10.))
        .border_1()
        .border_color(t.c.rule)
        .bg(t.c.paper)
        .shadow(ui::shadows(&t.shadow.lift))
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex()
                .items_center()
                .gap(r(8.))
                .h(r(38.))
                .px(r(12.))
                .border_b_1()
                .border_color(t.c.rule)
                .text_size(r(13.))
                .child(icon_with_stroke(Icon::Search, r(14.), Stroke::W15).text_color(t.c.faint))
                .child(search_text),
        )
        .child(list);

    deferred(div().absolute().right_0().top(r(38.)).child(card))
        .with_priority(40)
        .into_any_element()
}

fn render_thinking_picker(
    job: JobKind,
    current: ThinkingLevel,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> AnyElement {
    let mut content = div().w(r(120.)).flex().flex_col();
    for &(level, label) in THINKING_LEVELS {
        let active = level == current;
        let id = ElementId::Name(format!("think-{}-{}", job.name(), level.as_str()).into());
        let (hov, on_hov) = ui::hover(&id, window, cx);
        let bg = ui::color(
            (id.clone(), "bg"),
            if hov { t.c.riddle_wash } else { with_alpha(t.c.riddle_wash, 0.0) },
            tokens::UI_FAST,
            window,
            cx,
        );
        let mut row = div()
            .id(id)
            .flex()
            .items_center()
            .justify_between()
            .h(r(30.))
            .px(r(10.))
            .rounded(r(8.))
            .bg(bg)
            .text_size(r(13.))
            .text_color(if active || hov { t.c.ink } else { t.c.graphite })
            .cursor(crate::cursors::hand())
            .on_hover(on_hov)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.providers_ui.open_picker = None;
                    Models::cloned(cx).settings.update(cx, |st, cx| {
                        st.update(
                            move |s| match job {
                                JobKind::Read => s.read_thinking = level,
                                JobKind::Chat => s.chat_thinking = level,
                                JobKind::Draw => s.draw_thinking = level,
                            },
                            cx,
                        );
                    });
                    cx.notify();
                }),
            )
            .child(label);
        if active {
            row = row.font_weight(FontWeight::MEDIUM).child(icon_with_stroke(Icon::Check, r(14.), Stroke::W16).text_color(t.c.graphite));
        }
        content = content.child(row);
    }

    let card = div()
        .id("thinking-picker-card")
        .w(r(128.))
        .overflow_hidden()
        .p(r(4.))
        .rounded(r(10.))
        .border_1()
        .border_color(t.c.rule)
        .bg(t.c.paper)
        .shadow(ui::shadows(&t.shadow.lift))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(content);

    deferred(div().absolute().right_0().top(r(38.)).child(card))
        .with_priority(40)
        .into_any_element()
}

fn quiet_button(id: SharedString, label: &'static str, danger: bool, t: &Theme) -> Stateful<Div> {
    let hover = if danger { t.c.text(TextColor::Red) } else { t.c.ink };
    div()
        .id(id)
        .flex_none()
        .text_size(r(13.))
        .text_color(t.c.graphite)
        .cursor(crate::cursors::hand())
        .hover(move |st| st.text_color(hover))
        .child(label)
}

fn solid_button(id: SharedString, label: &'static str, enabled: bool, t: &Theme) -> Stateful<Div> {
    let b = div()
        .id(id)
        .flex()
        .items_center()
        .h(r(34.))
        .px(r(14.))
        .rounded_full()
        .bg(t.c.ink)
        .text_color(t.c.paper)
        .text_size(r(13.))
        .child(label);
    if enabled {
        b.cursor(crate::cursors::hand())
    } else {
        b.opacity(0.35)
    }
}

fn help_line(text: impl Into<SharedString>, t: &Theme) -> Div {
    div()
        .mt(r(7.))
        .text_size(r(13.))
        .line_height(relative(1.4))
        .text_color(t.c.faint)
        .child(text.into())
}

fn host_of(address: &str) -> String {
    let rest = address.split_once("://").map_or(address, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if host.is_empty() { address.to_string() } else { host.to_string() }
}

/// The API-key input with its Save button, error line, and the system-key note.
pub fn key_field(
    target: KeyTarget,
    saved: bool,
    hint: Option<&str>,
    env_var: Option<&str>,
    ui_state: &ProvidersUiState,
    t: &Theme,
    cx: &mut Context<CustomizeDialog>,
) -> Div {
    let id = FieldId::Key(target.clone());
    let state = ui_state.fields.get(&id);
    let draft = state.map(|f| f.text().to_string()).unwrap_or_default();
    let can_save = !draft.trim().is_empty();
    let save_target = target.clone();
    let mut save = solid_button(SharedString::from(format!("{id:?}-save")), "Save", can_save, t);
    if can_save {
        save = save.on_click(cx.listener(move |this, _, _, cx| this.submit_key(save_target.clone(), cx)));
    }
    let label = match hint {
        Some(h) => format!("API key  {h}"),
        None => "API key".to_string(),
    };
    let mut out = div().flex().flex_col().child(field_input(
        FieldView {
            id: id.clone(),
            label: &label,
            placeholder: if saved { "Paste a new key to replace it" } else { "Paste a key" },
            shown: draft,
            masked: true,
            focused: ui_state.active_field.as_ref() == Some(&id),
            error: state.and_then(|f| f.error.as_deref()),
        },
        Some(save.into_any_element()),
        t,
        cx,
    ));
    if let Some(var) = env_var {
        out = out.child(help_line(format!("Using the one in {var}. A key saved here is used instead."), t));
    }
    out
}

fn render_provider_body(
    v: &ProviderView,
    search_status: Option<&SearchStatus>,
    ui_state: &ProvidersUiState,
    t: &Theme,
    cx: &mut Context<CustomizeDialog>,
) -> Div {
    use duragon_core::model::ProviderKind as K;
    let p = &v.provider;
    let pid = p.id.clone();
    let key_target = KeyTarget::Provider(pid.clone());
    let text_field = |id: FieldId, label: &str, committed: String, error: Option<String>, after: Option<AnyElement>, cx: &mut Context<CustomizeDialog>| {
        let state = ui_state.fields.get(&id);
        let shown = state.and_then(|f| f.draft.clone()).unwrap_or(committed);
        field_input(
            FieldView {
                focused: ui_state.active_field.as_ref() == Some(&id),
                id,
                label,
                placeholder: "",
                shown,
                masked: false,
                error: error.as_deref(),
            },
            after,
            t,
            cx,
        )
    };
    let env_var = match &v.access {
        Access::System(var) => var.as_deref(),
        _ => None,
    };
    let changing = ui_state.changing_address.contains(&pid);
    let http = matches!(p.kind, K::OpenAi | K::Anthropic | K::Gemini);

    let mut body = div().px(r(16.)).pt(r(2.)).pb(r(16.)).flex().flex_col();
    if http {
        body = body.child(key_field(key_target.clone(), v.saved, None, env_var, ui_state, t, cx));
        if changing || p.base_url.is_none() {
            body = body.child(div().pt(r(14.)).child(text_field(
                FieldId::Address(pid.clone()),
                "Address",
                p.base_url.clone().unwrap_or_default(),
                None,
                None,
                cx,
            )));
        }
    } else if p.kind.is_local_server() {
        let check_pid = pid.clone();
        let check = solid_button(SharedString::from(format!("prov-check-{pid}")), "Check", true, t)
            .on_click(cx.listener(move |this, _, _, cx| {
                let pid = check_pid.clone();
                Models::cloned(cx).settings.update(cx, |st, cx| st.check_servers(Some(pid), cx));
                this.blur_fields(cx);
            }))
            .into_any_element();
        let error = match &v.access {
            Access::Stopped(reason) => Some(format!("{reason}.")),
            _ => None,
        };
        body = body.child(text_field(
            FieldId::Address(pid.clone()),
            "Address",
            p.base_url.clone().unwrap_or_default(),
            error,
            Some(check),
            cx,
        ));
        let tip = match pid.as_str() {
            "ollama" => "Get a model with ollama pull, and it shows up here.",
            "llama-cpp" => "Start llama-server with a model, and it shows up here.",
            "vllm" => "Start vllm serve with a model, and it shows up here.",
            _ => "Its models show up here while it runs.",
        };
        let web = if search_status.is_some_and(|s| s.available) {
            "Uses your web search engine when Web is on."
        } else {
            "It can’t search the web."
        };
        body = body.child(help_line(format!("{tip} {web}"), t));
        if p.kind == K::Local {
            body = body.child(div().pt(r(14.)).child(key_field(
                key_target.clone(),
                v.saved,
                Some("Only if it asks for one"),
                None,
                ui_state,
                t,
                cx,
            )));
        }
    } else {
        let mut two = div().flex().gap(r(10.)).child(div().flex_1().min_w_0().child(text_field(
            FieldId::Command(pid.clone()),
            "Command",
            p.command.clone().unwrap_or_default(),
            None,
            None,
            cx,
        )));
        if p.kind != K::ClaudeCli {
            two = two.child(div().flex_1().min_w_0().child(text_field(
                FieldId::Options(pid.clone()),
                "Options",
                p.args.join(" "),
                None,
                None,
                cx,
            )));
        }
        body = body.child(two);
        let sign_in = match p.kind {
            K::ClaudeCli => Some("Uses your Claude subscription. Run claude once in a terminal to sign in."),
            K::CodexCli => Some("Uses your ChatGPT subscription. Run codex login once in a terminal to sign in."),
            K::AgyAcp => Some("Uses your Antigravity account. Run agy once in a terminal to sign in."),
            _ => None,
        };
        if let Some(text) = sign_in {
            body = body.child(help_line(text, t));
        }
    }

    let shows_address = http && p.base_url.is_some();
    if shows_address || v.saved || !p.builtin {
        let mut foot = div().mt(r(14.)).flex().flex_wrap().items_center().gap_x(r(16.)).gap_y(r(8.));
        if shows_address {
            let url = p.base_url.clone().unwrap_or_default();
            let mut to = div().flex().min_w_0().gap(r(6.)).text_size(r(13.)).text_color(t.c.graphite).child(
                div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(format!("Connects to {}", host_of(&url))),
            );
            if !changing {
                let change_pid = pid.clone();
                to = to.child(div().text_color(t.c.faint).child("·")).child(
                    quiet_button(SharedString::from(format!("prov-change-{pid}")), "Change", false, t).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.providers_ui.changing_address.insert(change_pid.clone());
                            this.focus_field(FieldId::Address(change_pid.clone()), window, cx);
                        },
                    )),
                );
            }
            foot = foot.child(to);
        }
        if v.saved {
            let del = key_target.clone();
            foot = foot.child(
                quiet_button(SharedString::from(format!("prov-key-del-{pid}")), "Remove key", false, t)
                    .ml_auto()
                    .on_click(cx.listener(move |this, _, _, cx| this.remove_key(del.clone(), cx))),
            );
        }
        if !p.builtin {
            let rm_pid = pid.clone();
            let mut rm = quiet_button(SharedString::from(format!("prov-rm-{pid}")), "Remove provider", true, t).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.providers_ui.expanded_providers.remove(&rm_pid);
                    this.providers_ui.pinned_providers.remove(&rm_pid);
                    Models::cloned(cx).settings.update(cx, |st, cx| st.remove_provider(rm_pid.clone(), cx));
                }),
            );
            if !v.saved {
                rm = rm.ml_auto();
            }
            foot = foot.child(rm);
        }
        body = body.child(foot);
    }
    body
}

fn render_new_provider(ui_state: &ProvidersUiState, ready: bool, t: &Theme, cx: &mut Context<CustomizeDialog>) -> Div {
    use super::fields::NewField;
    let kind = ui_state.new_kind.unwrap_or(ProviderKind::OpenAi);
    let http = super::new_needs_address(kind);
    let field = |f: NewField, label: &str, placeholder: &str, cx: &mut Context<CustomizeDialog>| {
        let id = FieldId::New(f);
        field_input(
            FieldView {
                focused: ui_state.active_field.as_ref() == Some(&id),
                shown: ui_state.fields.get(&id).map(|s| s.text().to_string()).unwrap_or_default(),
                id,
                label,
                placeholder,
                masked: false,
                error: None,
            },
            None,
            t,
            cx,
        )
    };
    let mut pills = div().flex().flex_wrap().gap(r(6.));
    for (k, name) in [
        (ProviderKind::OpenAi, "OpenAI"),
        (ProviderKind::Anthropic, "Anthropic"),
        (ProviderKind::Gemini, "Gemini"),
        (ProviderKind::Local, "A local server"),
        (ProviderKind::Acp, "A command"),
    ] {
        pills = pills.child(
            div()
                .id(SharedString::from(format!("new-kind-{}", k.as_str())))
                .h(r(30.))
                .px(r(12.))
                .flex()
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(if k == kind { t.c.ink } else { t.c.rule })
                .text_size(r(13.))
                .text_color(t.c.ink)
                .cursor(crate::cursors::hand())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.pick_new_kind(k, cx);
                    }),
                )
                .child(name),
        );
    }
    let two = |a: Div, b: Div| div().flex().gap(r(10.)).child(div().flex_1().min_w_0().child(a)).child(div().flex_1().min_w_0().child(b));
    let mut form = div()
        .px(r(16.))
        .pb(r(16.))
        .flex()
        .flex_col()
        .gap(r(14.))
        .child(div().min_h(r(38.)).flex().items_center().text_size(r(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.c.ink).child("New provider"))
        .child(
            div()
                .flex()
                .flex_col()
                .child(div().mb(r(6.)).text_size(r(13.)).text_color(t.c.graphite).child("Works like"))
                .child(pills),
        );
    let name_ph = match kind {
        ProviderKind::Local => "LM Studio",
        ProviderKind::Acp => "My agent",
        _ => "Groq",
    };
    if http {
        let addr_ph = match kind {
            ProviderKind::OpenAi => "https://api.groq.com/openai/v1",
            ProviderKind::Local => "http://localhost:1234/v1",
            _ => "https://api.example.com",
        };
        form = form.child(two(field(NewField::Name, "Name", name_ph, cx), field(NewField::Address, "Address", addr_ph, cx)));
        if kind == ProviderKind::Local {
            form = form.child(help_line("It speaks OpenAI’s API, and lists its own models.", t));
        } else {
            form = form.child(field(NewField::Models, "Models  Optional, separated by commas", "llama-3.3-70b-versatile, openai/gpt-oss-120b", cx));
        }
    } else {
        form = form
            .child(two(field(NewField::Name, "Name", name_ph, cx), field(NewField::Command, "Command", "my-agent", cx)))
            .child(two(
                field(NewField::Options, "Options", "acp", cx),
                field(NewField::Models, "Models  Optional, separated by commas", "llama-3.3-70b-versatile", cx),
            ));
    }
    let mut add = solid_button("new-provider-add".into(), "Add provider", ready, t);
    if ready {
        add = add.on_click(cx.listener(|this, _, window, cx| this.submit_new_provider(window, cx)));
    }
    form.child(
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap(r(8.))
            .child(
                quiet_button("new-provider-cancel".into(), "Cancel", false, t)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_new_provider(cx))),
            )
            .child(add),
    )
}

fn render_web_search(
    s: &Settings,
    status: Option<&SearchStatus>,
    search_error: Option<&str>,
    ui_state: &ProvidersUiState,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> Div {
    let pinned = s.web_search_engine;
    let pinned_label = pinned.map(|e| e.label()).unwrap_or("Automatic");
    let status_line = status.map(|st| st.reason.as_str()).unwrap_or("No search engine key set");
    let missing_pinned = status.is_some_and(|st| st.pinned.is_some() && !st.available);

    let picker_btn = div()
        .id("search-engine-picker")
        .flex()
        .items_center()
        .gap(r(6.))
        .h(r(30.))
        .pl(r(13.))
        .pr(r(10.))
        .rounded_full()
        .border_1()
        .border_color(if ui_state.search_menu_open { t.c.faint } else { t.c.rule })
        .text_size(r(13.))
        .text_color(t.c.ink)
        .cursor(crate::cursors::hand())
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.providers_ui.search_menu_open = !this.providers_ui.search_menu_open;
                cx.notify();
            }),
        )
        .child(pinned_label)
        .child(icon_with_stroke(Icon::ChevronDown, r(14.), Stroke::W17).text_color(t.c.faint));

    let mut picker_wrap = div().relative().flex_none().child(picker_btn);
    if ui_state.search_menu_open {
        let vh = f32::from(window.viewport_size().height);
        let search_max_h = (vh - 160.0).clamp(120.0, 280.0);
        let mut content = div()
            .id("search-engine-list")
            .w(r(220.))
            .max_h(px(search_max_h))
            .overflow_y_scroll()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col();
        content = content
            .child(
                div()
                    .id("search-pick-auto")
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(r(10.))
                    .py(r(6.))
                    .rounded(r(7.))
                    .text_size(r(13.5))
                    .text_color(t.c.ink)
                    .cursor(crate::cursors::hand())
                    .hover(|st| st.bg(t.c.shelf))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.providers_ui.search_menu_open = false;
                            Models::cloned(cx)
                                .settings
                                .update(cx, |st, cx| st.update(|v| v.web_search_engine = None, cx));
                            cx.notify();
                        }),
                    )
                    .child("Automatic")
                    .children(pinned.is_none().then(|| icon_with_stroke(Icon::Check, r(14.), Stroke::W18).text_color(t.c.graphite))),
            )
            .child(ui::menu_separator(cx));
        for eng in SearchEngine::ALL {
            let eng_has_key = status
                .and_then(|st| st.engines.iter().find(|e| e.engine == eng))
                .is_some_and(|e| e.has_stored_key || e.has_env_key);
            content = content.child(
                div()
                    .id(SharedString::from(format!("search-pick-{}", eng.as_str())))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(r(10.))
                    .py(r(6.))
                    .rounded(r(7.))
                    .text_size(r(13.5))
                    .text_color(t.c.ink)
                    .cursor(crate::cursors::hand())
                    .hover(|st| st.bg(t.c.shelf))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.providers_ui.search_menu_open = false;
                            Models::cloned(cx)
                                .settings
                                .update(cx, |st, cx| st.update(|v| v.web_search_engine = Some(eng), cx));
                            if !eng_has_key && this.providers_ui.expanded_search.insert(eng) {
                                this.focus_field(FieldId::Key(KeyTarget::Search(eng)), window, cx);
                            }
                            cx.notify();
                        }),
                    )
                    .child(div().flex_1().child(eng.label()))
                    .children(eng_has_key.then(|| div().mr(r(8.)).text_size(r(12.)).text_color(t.c.faint).child("Key set")))
                    .children((pinned == Some(eng)).then(|| icon_with_stroke(Icon::Check, r(14.), Stroke::W18).text_color(t.c.graphite))),
            );
        }
        if let Some(pop) = ui::popover("search-engine-pop", true, true, content, window, cx) {
            picker_wrap = picker_wrap.child(deferred(div().absolute().right_0().bottom(r(36.)).child(pop)).with_priority(35));
        }
    }

    let mut list = div()
        .mt(r(12.))
        .border_1()
        .border_color(t.c.rule)
        .rounded(r(12.))
        .flex()
        .flex_col();

    for (i, eng) in SearchEngine::ALL.into_iter().enumerate() {
        let eng_status = status.and_then(|st| st.engines.iter().find(|e| e.engine == eng));
        let active = status.is_some_and(|st| st.engine == Some(eng));
        let expanded = ui_state.expanded_search.contains(&eng);
        let key_text = match eng_status {
            Some(e) if e.has_stored_key => e.masked_key.clone().unwrap_or_else(|| "Key saved".into()),
            Some(e) if e.has_env_key => "Key from your system".into(),
            Some(e) if e.error.is_some() => "Key can’t be read".into(),
            _ => "Not set".into(),
        };

        let mut row = div().flex().flex_col();
        if i > 0 {
            row = row.border_t_1().border_color(t.c.rule);
        }
        row = row.child(
            div()
                .id(SharedString::from(format!("search-eng-{}", eng.as_str())))
                .flex()
                .items_center()
                .gap(r(12.))
                .min_h(r(48.))
                .px(r(16.))
                .py(r(10.))
                .cursor(crate::cursors::hand())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.providers_ui.expanded_search.remove(&eng) {
                        this.providers_ui.expanded_search.insert(eng);
                    }
                    cx.notify();
                }))
                .child(div().text_size(r(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.c.ink).child(eng.label()))
                .child(
                    div()
                        .flex_1()
                        .children(active.then(|| {
                            div()
                                .flex()
                                .items_center()
                                .px(r(8.))
                                .py(r(2.))
                                .rounded_full()
                                .bg(t.c.shelf)
                                .text_size(r(11.5))
                                .text_color(t.c.graphite)
                                .child("Active")
                        })),
                )
                .child(div().text_size(r(12.5)).text_color(t.c.faint).child(key_text))
                .child(
                    icon_with_stroke(
                        if expanded { Icon::ChevronDown } else { Icon::ChevronRight },
                        r(14.),
                        Stroke::W17,
                    )
                    .text_color(t.c.faint),
                ),
        );
        if expanded {
            let target = KeyTarget::Search(eng);
            let saved = eng_status.is_some_and(|e| e.has_stored_key);
            let env = eng_status.filter(|e| e.has_env_key && !e.has_stored_key).map(|e| e.env_var.as_str());
            let mut foot = div().mt(r(12.)).flex().flex_wrap().items_center().gap_x(r(16.)).gap_y(r(8.));
            if let Some(url) = eng_status.map(|e| e.docs_url.clone()) {
                foot = foot.child(
                    quiet_button(SharedString::from(format!("search-docs-{}", eng.as_str())), "Get a key", false, t)
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
            if saved {
                let del = target.clone();
                foot = foot.child(
                    quiet_button(SharedString::from(format!("search-key-del-{}", eng.as_str())), "Remove key", false, t)
                        .ml_auto()
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_key(del.clone(), cx))),
                );
            }
            row = row.child(
                div()
                    .px(r(16.))
                    .pt(r(2.))
                    .pb(r(16.))
                    .flex()
                    .flex_col()
                    .child(key_field(target, saved, None, env, ui_state, t, cx))
                    .child(foot),
            );
        }
        list = list.child(row);
    }

    let mut section = div()
        .mt(r(34.))
        .flex()
        .flex_col()
        .child(section_head("Web search", "Search engines for HTTP and local models when Web is on.", t))
        .child(
            div()
                .mt(r(22.))
                .flex()
                .items_end()
                .justify_between()
                .gap(r(20.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_size(r(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.c.ink).child("Search engine"))
                        .child(
                            div()
                                .mt(r(3.))
                                .flex()
                                .items_center()
                                .gap(r(7.))
                                .text_size(r(13.))
                                .text_color(t.c.faint)
                                .children(missing_pinned.then(|| div().size(r(6.)).rounded_full().bg(t.c.bulb)))
                                .child(status_line.to_string()),
                        ),
                )
                .child(picker_wrap),
        );
    if let Some(err) = search_error {
        section = section.child(div().mt(r(12.)).text_size(r(13.)).text_color(t.c.text(TextColor::Red)).child(format!("{err}.")));
    }
    section.child(list)
}
