//! Providers page (`ProvidersPage.svelte`, `JobRow.svelte`, `ModelPicker.svelte`,
//! `ProvidersPanel.svelte`, `WebSearchPanel.svelte`, spec 4.21).
use std::collections::{HashMap, HashSet};

use duragon_core::model::{
    ProviderConfig, ProviderCredentialStatus, SearchEngine, SearchStatus, Settings, ThinkingLevel,
    DEFAULT_PROVIDER_ID,
};
use gpui_kit::*;

use crate::motion::tokens;
use crate::state::{Models, ServerState};
use crate::theme::{with_alpha, TextColor, Theme};
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};

use super::controls::section_head;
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
    System,
    Missing,
    Unknown,
    Checking,
    Running(Vec<String>),
    Stopped(String),
}

impl Access {
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Local | Self::Saved(_) | Self::System | Self::Running(_))
    }

    pub fn text(&self) -> String {
        match self {
            Self::Local => "On this computer".into(),
            Self::Saved(masked) => masked.clone(),
            Self::System => "Key from your system".into(),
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
                Access::System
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

pub fn needs_attention(
    s: &Settings,
    statuses: &[ProviderCredentialStatus],
    lookup_failed: bool,
    servers: &HashMap<String, ServerState>,
    search: Option<&SearchStatus>,
) -> bool {
    let views = build_provider_views(s, statuses, lookup_failed, servers);
    let job_warn = JobKind::ALL
        .iter()
        .any(|&job| job_provider(&views, s, job).and_then(|v| v.problem()).is_some());
    let search_warn = search.is_some_and(|st| st.pinned.is_some() && !st.available);
    job_warn || search_warn
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpenJobPicker {
    Model(JobKind),
    Thinking(JobKind),
}

#[derive(Default)]
pub struct ProvidersUiState {
    pub open_picker: Option<OpenJobPicker>,
    pub model_query: String,
    pub add_menu_open: bool,
    pub expanded_providers: HashSet<String>,
    pub pinned_providers: HashSet<String>,
    pub api_key_drafts: HashMap<String, String>,
    pub active_key_provider: Option<String>,
    pub search_menu_open: bool,
    pub expanded_search: HashSet<SearchEngine>,
    pub search_key_drafts: HashMap<SearchEngine, String>,
    pub active_search_engine: Option<SearchEngine>,
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    s: &Settings,
    statuses: &[ProviderCredentialStatus],
    cred_error: Option<&str>,
    search_status: Option<&SearchStatus>,
    search_error: Option<&str>,
    servers: &HashMap<String, ServerState>,
    ui_state: &ProvidersUiState,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> AnyElement {
    let views = build_provider_views(s, statuses, cred_error.is_some(), servers);

    // 1. Models section (3 JobRows)
    let mut jobs_card = div()
        .mt(r(20.))
        .border_1()
        .border_color(t.c.rule)
        .rounded(r(12.))
        .flex()
        .flex_col();

    for (i, job) in JobKind::ALL.into_iter().enumerate() {
        let Some(current) = job_provider(&views, s, job) else {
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
            model_ctrl = model_ctrl.child(render_model_picker(job, current, &views, model, &ui_state.model_query, t, window, cx));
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
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.providers_ui.add_menu_open = false;
                                this.providers_ui.pinned_providers.insert(pid.clone());
                                this.providers_ui.expanded_providers.insert(pid.clone());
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
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.providers_ui.add_menu_open = false;
                        cx.notify();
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
        if i > 0 {
            item = item.border_t_1().border_color(t.c.rule);
        }
        item = item.child(head);

        if expanded {
            let mut body = div().px(r(16.)).pb(r(14.)).flex().flex_col().gap(r(10.));
            if v.provider.kind.needs_key() {
                let draft = ui_state.api_key_drafts.get(&pid).cloned().unwrap_or_default();
                let focused = ui_state.active_key_provider.as_deref() == Some(pid.as_str());
                let placeholder = if v.saved { "Paste a new key to replace it" } else { "Paste a key" };
                let masked_display = if draft.is_empty() {
                    div().text_color(with_alpha(t.c.faint, 0.8)).child(placeholder)
                } else {
                    div().text_color(t.c.ink).child("•".repeat(draft.chars().count()))
                };
                let focus_pid = pid.clone();
                let save_pid = pid.clone();
                let can_save = !draft.trim().is_empty();
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(r(8.))
                        .child(
                            div()
                                .id(SharedString::from(format!("prov-key-input-{pid}")))
                                .flex_1()
                                .h(r(34.))
                                .px(r(11.))
                                .border_1()
                                .border_color(if focused { t.c.faint } else { t.c.rule })
                                .rounded(r(9.))
                                .flex()
                                .items_center()
                                .text_size(r(13.))
                                .cursor_text()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        this.focus_provider_key(focus_pid.clone(), window, cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(masked_display),
                        )
                        .child({
                            let mut btn = div()
                                .id(SharedString::from(format!("prov-key-save-{pid}")))
                                .flex()
                                .items_center()
                                .h(r(34.))
                                .px(r(14.))
                                .rounded_full()
                                .bg(t.c.ink)
                                .text_color(t.c.paper)
                                .text_size(r(13.))
                                .child("Save");
                            if can_save {
                                btn = btn.cursor(crate::cursors::hand()).on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(key) = this.providers_ui.api_key_drafts.remove(&save_pid) {
                                        Models::cloned(cx)
                                            .settings
                                            .update(cx, |st, cx| st.set_provider_key(save_pid.clone(), key, cx));
                                        cx.notify();
                                    }
                                }));
                            } else {
                                btn = btn.opacity(0.35);
                            }
                            btn
                        }),
                );
            } else if let Some(cmd) = &v.provider.command {
                body = body.child(
                    div()
                        .text_size(r(12.5))
                        .text_color(t.c.faint)
                        .child(format!("Command: {cmd}")),
                );
            }

            let mut foot = div().flex().items_center().gap(r(12.)).text_size(r(12.5)).text_color(t.c.faint);
            if let Some(url) = &v.provider.base_url {
                foot = foot.child(format!("Connects to {url}"));
            }
            if v.saved {
                let del_pid = pid.clone();
                foot = foot.child(
                    div()
                        .id(SharedString::from(format!("prov-key-del-{pid}")))
                        .text_color(t.c.faint)
                        .cursor(crate::cursors::hand())
                        .hover(|st| st.text_color(t.c.text(TextColor::Red)))
                        .on_click(move |_, _, cx| {
                            Models::cloned(cx)
                                .settings
                                .update(cx, |st, cx| st.delete_provider_key(del_pid.clone(), cx));
                        })
                        .child("Remove key"),
                );
            }
            if !v.provider.builtin {
                let rm_pid = pid.clone();
                foot = foot.child(
                    div()
                        .id(SharedString::from(format!("prov-rm-{pid}")))
                        .ml_auto()
                        .text_color(t.c.faint)
                        .cursor(crate::cursors::hand())
                        .hover(|st| st.text_color(t.c.text(TextColor::Red)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.providers_ui.expanded_providers.remove(&rm_pid);
                            this.providers_ui.pinned_providers.remove(&rm_pid);
                            Models::cloned(cx)
                                .settings
                                .update(cx, |st, cx| st.remove_provider(rm_pid.clone(), cx));
                        }))
                        .child("Remove provider"),
                );
            }
            body = body.child(foot);
            item = item.child(body);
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
        if matches.is_empty() {
            continue;
        }
        list = list.child(
            div()
                .px(r(10.))
                .pt(r(8.))
                .pb(r(4.))
                .text_size(r(12.))
                .text_color(t.c.faint)
                .child(v.provider.name.clone()),
        );
        for m in matches {
            let is_cur = v.provider.id == current.provider.id && m == current_model;
            let pid = v.provider.id.clone();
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
                .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().child(m));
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
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.providers_ui.search_menu_open = false;
                            Models::cloned(cx)
                                .settings
                                .update(cx, |st, cx| st.update(|v| v.web_search_engine = Some(eng), cx));
                            cx.notify();
                        }),
                    )
                    .child(eng.label())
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
