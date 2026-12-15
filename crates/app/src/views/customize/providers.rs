//! Providers page (`ProvidersPage.svelte`, `JobRow.svelte`, `ModelPicker.svelte`,
//! `ProvidersPanel.svelte`, `WebSearchPanel.svelte`, spec 4.21).
use std::collections::{HashMap, HashSet};

use crate::ui::KeyStop;
use duragon_core::model::{
    ProviderConfig, ProviderKind, ProviderCredentialStatus, SearchEngine, SearchStatus, Settings, ThinkingLevel,
    DEFAULT_PROVIDER_ID,
};
use gpui_kit::*;

use crate::motion::{tokens, Ease, Motion};
use crate::state::{Models, ServerState};
use crate::theme::{with_alpha, TextColor, Theme};
use crate::ui::text_field::TextField;
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};

use super::controls::section_head;
use super::fields::{field_input, FieldId, FieldView, Fields, KeyTarget};
use super::{CustomizeDialog, FollowTracker, Pick};

const PROVIDER_ROW_FOLD_MS: u64 = 200;
/// `ProviderRow.svelte:148-149`: 180ms `ease-ui` on status text color and warning dot background.
pub const PROVIDER_STATUS_MOTION: Motion = Motion::new(180, Ease::Ui);

/// Animated `(status_text_color, dot_bg_color)` for a provider row (`180ms var(--ease-ui)`).
pub fn status_colors(pid: &str, has_warn: bool, t: &Theme, window: &mut Window, cx: &mut App) -> (Rgba, Rgba) {
    let fg = ui::color(
        SharedString::from(format!("prov-status-fg-{pid}")),
        if has_warn { t.c.graphite } else { t.c.faint },
        PROVIDER_STATUS_MOTION,
        window,
        cx,
    );
    let dot = ui::color(
        SharedString::from(format!("prov-status-dot-{pid}")),
        if has_warn { t.c.bulb } else { with_alpha(t.c.bulb, 0.0) },
        PROVIDER_STATUS_MOTION,
        window,
        cx,
    );
    (fg, dot)
}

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
            Self::Unknown => "Key can\u{2019}t be read".into(),
            Self::Checking => "Checking\u{2026}".into(),
            Self::Stopped(_) => "Can\u{2019}t be reached".into(),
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
            Access::Stopped(_) => Some(format!("{} can\u{2019}t be reached", self.provider.name)),
            Access::Unknown => Some(format!("{}\u{2019}s key can\u{2019}t be read", self.provider.name)),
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
    /// The highlighted option of the open picker; `None` starts on the current choice (or the typed one).
    pub picker_index: Option<usize>,
    pub picker_scroll: ScrollHandle,
    pub add_menu_open: bool,
    pub expanded_providers: HashSet<String>,
    pub changing_address: HashSet<String>,
    /// The New provider form is open.
    pub creating: bool,
    pub new_kind: Option<ProviderKind>,
    pub pinned_providers: HashSet<String>,
    pub fields: Fields,
    /// Why a provider could not be removed, by provider id.
    pub remove_errors: HashMap<String, String>,
    pub search_menu_open: bool,
    pub expanded_search: HashSet<SearchEngine>,
    pub providers_mounted: bool,
    pub initial_providers: HashSet<String>,
    pub last_shown: Vec<ProviderView>,
    pub leaving_providers: Vec<(usize, ProviderView, std::time::Instant)>,
}

impl ProvidersUiState {
    pub fn reset_rows(&mut self) {
        self.providers_mounted = false;
        self.initial_providers.clear();
        self.last_shown.clear();
        self.leaving_providers.clear();
    }

    /// Reconciles `leaving_providers` against the current shown list, dropping leaving rows immediately under reduced motion.
    pub fn sync_shown(&mut self, views: &[ProviderView], now: std::time::Instant, reduced_motion: bool) {
        let shown: Vec<ProviderView> = views
            .iter()
            .filter(|v| v.listed || self.pinned_providers.contains(&v.provider.id))
            .cloned()
            .collect();
        if !self.providers_mounted {
            self.providers_mounted = true;
            self.initial_providers = shown.iter().map(|v| v.provider.id.clone()).collect();
            self.leaving_providers.clear();
            self.last_shown = shown;
            return;
        }
        if reduced_motion {
            self.leaving_providers.clear();
        } else {
            let fold = std::time::Duration::from_millis(PROVIDER_ROW_FOLD_MS);
            self.leaving_providers.retain(|(_, v, at)| {
                now.saturating_duration_since(*at) < fold
                    && !shown.iter().any(|s| s.provider.id == v.provider.id)
            });
            for (i, old) in self.last_shown.iter().enumerate() {
                if !shown.iter().any(|s| s.provider.id == old.provider.id)
                    && !self.leaving_providers.iter().any(|(_, v, _)| v.provider.id == old.provider.id)
                {
                    self.initial_providers.remove(&old.provider.id);
                    self.leaving_providers.push((i, old.clone(), now));
                }
            }
        }
        self.last_shown = shown;
    }

    /// The New provider form has a name, and an address or a command.
    pub fn new_ready(&self, cx: &App) -> bool {
        let kind = self.new_kind.unwrap_or(ProviderKind::OpenAi);
        let reach = if super::new_needs_address(kind) { super::fields::NewField::Address } else { super::fields::NewField::Command };
        let filled = |f| self.fields.text(&FieldId::New(f), cx).is_some_and(|s| !s.trim().is_empty());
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
    query: &Entity<TextField>,
    follow: &FollowTracker,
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
        .press(
            t,
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.toggle_job_picker(OpenJobPicker::Model(job), window, cx);
            }),
        );

        let mut model_ctrl = div().relative().w(r(172.)).flex_none().child(model_trigger);
        if ui::rising_live(format!("model-picker-{}", job.name()), model_open, window, cx) {
            model_ctrl = model_ctrl.children(render_model_picker(job, model_open, current, views, model, query, ui_state.picker_index, ui_state, t, window, cx));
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
        .press(
            t,
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.toggle_job_picker(OpenJobPicker::Thinking(job), window, cx);
            }),
        );

        let mut think_ctrl = div().relative().w(r(104.)).flex_none().child(think_trigger);
        if ui::rising_live(format!("thinking-picker-{}", job.name()), thinking_open, window, cx) {
            think_ctrl = think_ctrl.children(render_thinking_picker(job, thinking_open, job.thinking(s), t, window, cx));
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
        .press(
            t,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.providers_ui.add_menu_open = !this.providers_ui.add_menu_open;
                this.providers_ui.open_picker = None;
                cx.notify();
            }),
        )
        .child(icon_with_stroke(Icon::Plus, r(14.), Stroke::W15).text_color(t.c.ink))
        .child("Add");

    let add_btn = ui::pressable(&"providers-add-btn".into(), 0.97, tokens::PRESS, add_btn, window, cx);
    let mut adder = div().relative().flex_none().child(add_btn);
    if ui::rising_live("providers-add-pop", ui_state.add_menu_open, window, cx) {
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
                let rid = ElementId::from(SharedString::from(format!("add-prov-{pid}")));
                let (hot, on_hover) = ui::hot(&rid, window, cx);
                let bg = hot.color("bg", with_alpha(t.c.shelf, 0.0), t.c.shelf, tokens::UI_FAST, window, cx);
                menu_content = menu_content.child(
                    div()
                        .id(rid)
                        .px(r(10.))
                        .py(r(6.))
                        .rounded(r(7.))
                        .text_size(r(13.5))
                        .text_color(t.c.ink)
                        .cursor(crate::cursors::hand())
                        .bg(bg)
.on_hover(on_hover)
                        .press_item(
                            t,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.providers_ui.add_menu_open = false;
                                this.providers_ui.pinned_providers.insert(pid.clone());
                                this.providers_ui.expanded_providers.insert(pid.clone());
                                this.follow_fold(format!("prov-row-fold-{pid}"), cx);
                                this.focus_field(first_field.clone(), window, cx);
                                cx.notify();
                            }),
                        )
                        .child(v.provider.name.clone()),
                );
            }
            menu_content = menu_content.child(ui::menu_separator(cx));
        }
        let rid = ElementId::from("add-prov-custom");
        let (hot, on_hover) = ui::hot(&rid, window, cx);
        let bg = hot.color("bg", with_alpha(t.c.shelf, 0.0), t.c.shelf, tokens::UI_FAST, window, cx);
        menu_content = menu_content.child(
            div()
                .id(rid)
                .px(r(10.))
                .py(r(6.))
                .rounded(r(7.))
                .text_size(r(13.5))
                .text_color(t.c.ink)
                .cursor(crate::cursors::hand())
                .bg(bg)
.on_hover(on_hover)
                .press_item(
                    t,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.providers_ui.add_menu_open = false;
                        this.begin_new_provider(window, cx);
                    }),
                )
                .child("Something else\u{2026}"),
        );
        if let Some(pop) = ui::popover("providers-add-pop", ui_state.add_menu_open, ui::Origin::TopRight, menu_content, { let me = cx.entity().downgrade(); std::rc::Rc::new(move |_, cx| { let _ = me.update(cx, |this, cx| { this.providers_ui.add_menu_open = false; cx.notify(); }); }) }, window, cx) {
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
    if ui::unfolding_live("prov-new-fold", creating, window, cx) {
        let ready = ui_state.new_ready(cx);
        let form = follow.track("prov-new-fold", render_new_provider(ui_state, ready, t, window, cx));
        prov_list = prov_list.children(ui::unfolding("prov-new-fold", creating, 200, form, window, cx));
    }

    let mut rows: Vec<(ProviderView, bool)> = shown.iter().map(|v| ((*v).clone(), true)).collect();
    for (idx, leaving, _) in &ui_state.leaving_providers {
        rows.insert((*idx).min(rows.len()), (leaving.clone(), false));
    }

    for (i, (v, present)) in rows.iter().enumerate() {
        let pid = v.provider.id.clone();
        let expanded = *present && ui_state.expanded_providers.contains(&pid);
        let jobs_text = if v.jobs.is_empty() {
            String::new()
        } else {
            let names: Vec<&str> = v.jobs.iter().map(|j| j.name()).collect();
            format!("for {}", names.join(", "))
        };
        let status_text = v.access.text();
        let has_warn = v.problem().is_some();
        let (status_fg, dot_bg) = status_colors(&pid, has_warn, t, window, cx);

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
            .button_stop_inside(t).on_click(cx.listener(move |this, _, _, cx| {
                if !this.providers_ui.expanded_providers.remove(&head_pid) {
                    this.providers_ui.expanded_providers.insert(head_pid.clone());
                    this.follow_fold(format!("prov-fold-{head_pid}"), cx);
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
                    .text_color(status_fg)
                    .child(div().size(r(6.)).rounded_full().bg(dot_bg))
                    .child(status_text),
            )
            .child(
                icon_with_stroke(Icon::ChevronRight, r(14.), Stroke::W17)
                    .text_color(t.c.faint)
                    .with_transformation(Transformation::rotate(radians(ui::chevron_turn(SharedString::from(format!("prov-row-chev-{pid}")), expanded, std::f32::consts::FRAC_PI_2, window, cx)))),
            );

        let mut item = div().flex().flex_col();
        if i > 0 || creating {
            item = item.border_t_1().border_color(t.c.rule);
        }
        item = item.child(head);

        let fold_id = SharedString::from(format!("prov-fold-{pid}"));
        if ui::unfolding_live(fold_id.clone(), expanded, window, cx) {
            let body = follow.track(
                fold_id.as_ref(),
                render_provider_body(v, search_status, ui_state, follow, t, window, cx),
            );
            item = item.children(ui::unfolding(fold_id, expanded, 200, body, window, cx));
        }

        let row_fold_id = SharedString::from(format!("prov-row-fold-{pid}"));
        let item = follow.track(row_fold_id.as_ref(), item);
        let row_el = if ui_state.initial_providers.contains(&pid) {
            ui::unfolding_local(row_fold_id, *present, 200, item, window, cx)
        } else {
            ui::unfolding(row_fold_id, *present, 200, item, window, cx)
        };
        prov_list = prov_list.children(row_el);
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
    let web_section = render_web_search(s, search_status, search_error, ui_state, follow, t, window, cx);

    div()
        .flex()
        .flex_col()
        .child(section_head("Models", "Which model does each job, and how hard it thinks.", t))
        .child(jobs_card)
        .child(providers_panel)
        .child(web_section)
        .into_any_element()
}

pub struct ModelOption {
    pub pid: String,
    /// Empty only for the note that a model name has to be typed.
    pub model: String,
    pub text: String,
}

pub struct ModelGroup {
    pub label: String,
    pub options: Vec<ModelOption>,
}

/// The model picker's groups for `typed` (`ModelPicker.svelte` `groups`): each provider's matching models, then
/// "Use \u{201C}typed\u{201D} with" every ready provider that does not list it.
pub fn model_groups(current: &ProviderView, views: &[ProviderView], current_model: &str, typed: &str) -> Vec<ModelGroup> {
    let q = typed.to_lowercase();
    let mut choices: Vec<&ProviderView> = vec![current];
    choices.extend(views.iter().filter(|v| v.provider.id != current.provider.id && v.access.is_ready()));
    let mut groups: Vec<ModelGroup> = choices
        .iter()
        .map(|v| {
            let mut models = v.models();
            if v.provider.id == current.provider.id && !current_model.is_empty() && !models.iter().any(|m| m == current_model) {
                models.insert(0, current_model.to_string());
            }
            let matches: Vec<String> = if v.provider.name.to_lowercase().contains(&q) {
                if models.is_empty() { vec![String::new()] } else { models }
            } else {
                models.into_iter().filter(|m| m.to_lowercase().contains(&q)).collect()
            };
            let options = matches
                .into_iter()
                .map(|m| ModelOption {
                    pid: v.provider.id.clone(),
                    text: if m.is_empty() { "Type the name of its model".to_string() } else { m.clone() },
                    model: m,
                })
                .collect();
            ModelGroup { label: v.provider.name.clone(), options }
        })
        .collect();
    let free: Vec<ModelOption> = choices
        .iter()
        .filter(|v| {
            !typed.is_empty()
                && v.access.is_ready()
                && !groups.iter().any(|g| g.options.iter().any(|o| o.pid == v.provider.id && o.model == typed))
        })
        .map(|v| ModelOption { pid: v.provider.id.clone(), model: typed.to_string(), text: v.provider.name.clone() })
        .collect();
    groups.push(ModelGroup { label: format!("Use \u{201C}{typed}\u{201D} with"), options: free });
    groups.retain(|g| !g.options.is_empty());
    groups
}

/// Where the highlight starts: the option named exactly as typed, else the model in use (`start`).
pub fn model_start(groups: &[ModelGroup], current_pid: &str, current_model: &str, typed: &str, views: &[ProviderView]) -> usize {
    let name_of = |pid: &str| views.iter().find(|v| v.provider.id == pid).map(|v| v.provider.name.as_str()).unwrap_or("");
    groups
        .iter()
        .flat_map(|g| &g.options)
        .position(|o| {
            if typed.is_empty() {
                o.pid == current_pid && o.model == current_model
            } else {
                o.text != name_of(&o.pid) && o.text.to_lowercase() == typed.to_lowercase()
            }
        })
        .unwrap_or(0)
}

/// `ModelPicker.svelte:105`: rise -4 / .97 / 160ms from the top-right corner.
pub const MODEL_PICKER: ui::Rising = ui::Rising { origin: ui::Origin::TopRight, y: -4.0, ms: 160 };
/// `JobRow.svelte:92`: the thinking-level popover, align=right, 180ms.
pub const THINKING_PICKER: ui::Rising = ui::Rising { origin: ui::Origin::TopRight, y: -4.0, ms: 180 };

#[allow(clippy::too_many_arguments)]
fn render_model_picker(
    job: JobKind,
    open: bool,
    current: &ProviderView,
    views: &[ProviderView],
    current_model: &str,
    query: &Entity<TextField>,
    picked: Option<usize>,
    ui_state: &ProvidersUiState,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> Option<AnyElement> {
    query.update(cx, |f, cx| f.set_placeholder("Filter or type model…", cx));
    let typed = query.read(cx).text().trim().to_string();
    let groups = model_groups(current, views, current_model, &typed);
    let count: usize = groups.iter().map(|g| g.options.len()).sum();
    let active = picked.unwrap_or_else(|| model_start(&groups, &current.provider.id, current_model, &typed, views)).min(count.saturating_sub(1));

    let vh = f32::from(window.viewport_size().height);
    let list_max_h = (vh - 200.0).clamp(120.0, 280.0);
    let mut list = div()
        .id("model-picker-list")
        .max_h(px(list_max_h))
        .overflow_y_scroll()
        .track_scroll(&ui_state.picker_scroll)
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .flex()
        .flex_col()
        .p(r(4.));
    let mut picks = Vec::with_capacity(count);
    let mut rows = Vec::with_capacity(count);
    let mut child = 0;
    for group in groups {
        list = list.child(div().px(r(10.)).pt(r(8.)).pb(r(4.)).text_size(r(12.)).text_color(t.c.faint).child(group.label));
        child += 1;
        for o in group.options {
            let i = picks.len();
            let is_cur = o.pid == current.provider.id && o.model == current_model;
            let pick = if o.model.is_empty() { Pick::Nothing } else { Pick::Model { job, pid: o.pid.clone(), model: o.model.clone(), current: is_cur } };
            let opt_id = ElementId::Name(format!("mp-{}-{}-{}", job.name(), o.pid, o.model).into());
            let bg = ui::color(
                (opt_id.clone(), "bg"),
                if i == active { t.c.riddle_wash } else { with_alpha(t.c.riddle_wash, 0.0) },
                tokens::UI_FAST,
                window,
                cx,
            );
            let on_pick = pick.clone();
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
                .text_color(if o.model.is_empty() { t.c.faint } else { t.c.ink })
                .cursor(crate::cursors::hand())
                .on_mouse_move(cx.listener(move |this, _, _, cx| this.highlight_option(i, cx)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.pick(&on_pick, cx);
                    }),
                )
                .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().child(o.text));
            if is_cur {
                opt = opt.child(icon_with_stroke(Icon::Check, r(14.), Stroke::W16).text_color(t.c.graphite));
            }
            list = list.child(opt);
            picks.push(pick);
            rows.push(child);
            child += 1;
        }
    }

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
        .capture_key_down(cx.listener(move |this, e, _, cx| this.picker_key(e, &picks, &rows, active, cx)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(search_line(query, t))
        .child(list);

    let rising = ui::rising(format!("model-picker-{}", job.name()), open, MODEL_PICKER, card, window, cx)?;
    Some(deferred(div().absolute().right_0().top(r(38.)).child(rising)).with_priority(40).into_any_element())
}

/// The filter line at the top of a picker.
pub fn search_line(query: &Entity<TextField>, t: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(r(8.))
        .h(r(38.))
        .px(r(12.))
        .border_b_1()
        .border_color(t.c.rule)
        .text_size(r(13.))
        .text_color(t.c.ink)
        .child(icon_with_stroke(Icon::Search, r(14.), Stroke::W15).text_color(t.c.faint))
        .child(div().flex_1().min_w_0().child(query.clone()))
}

fn render_thinking_picker(
    job: JobKind,
    open: bool,
    current: ThinkingLevel,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> Option<AnyElement> {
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
            .press_item(
                t,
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

    let rising = ui::rising(format!("thinking-picker-{}", job.name()), open, THINKING_PICKER, card, window, cx)?;
    Some(deferred(div().absolute().right_0().top(r(38.)).child(rising)).with_priority(40).into_any_element())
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

/// The solid button's press scale (`ui.css` `.solid:active`): 0.97 over 160ms, off when it cannot be pressed.
fn pressed(id: SharedString, enabled: bool, button: Stateful<Div>, window: &mut Window, cx: &mut App) -> AnyElement {
    if enabled { ui::pressable(&id.into(), 0.97, tokens::PRESS, button, window, cx) } else { button.into_any_element() }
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
#[allow(clippy::too_many_arguments)]
pub fn key_field(
    target: KeyTarget,
    saved: bool,
    hint: Option<&str>,
    env_var: Option<&str>,
    ui_state: &ProvidersUiState,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> Div {
    let id = FieldId::Key(target.clone());
    let draft = ui_state.fields.text(&id, cx).unwrap_or_default();
    let can_save = !draft.trim().is_empty();
    let save_target = target.clone();
    let save_id = SharedString::from(format!("{id:?}-save"));
    let mut save = solid_button(save_id.clone(), "Save", can_save, t);
    if can_save {
        save = save.button_stop(t).on_click(cx.listener(move |this, _, _, cx| this.submit_key(save_target.clone(), cx)));
    }
    let label = match hint {
        Some(h) => format!("API key  {h}"),
        None => "API key".to_string(),
    };
    let placeholder = if saved { "Paste a new key to replace it" } else { "Paste a key" };
    let view = FieldView { id, label: &label, placeholder, initial: String::new(), error: None };
    let mut out = div().flex().flex_col().child(field_input(view, &ui_state.fields, Some(pressed(save_id, can_save, save, window, cx)), t, window, cx));
    if let Some(var) = env_var {
        out = out.child(help_line(format!("Using the one in {var}. A key saved here is used instead."), t));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn render_provider_body(
    v: &ProviderView,
    search_status: Option<&SearchStatus>,
    ui_state: &ProvidersUiState,
    follow: &FollowTracker,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> Div {
    use duragon_core::model::ProviderKind as K;
    let p = &v.provider;
    let pid = p.id.clone();
    let key_target = KeyTarget::Provider(pid.clone());
    let text_field = |id: FieldId, label: &str, committed: String, error: Option<String>, after: Option<AnyElement>, window: &mut Window, cx: &mut Context<CustomizeDialog>| {
        field_input(FieldView { id, label, placeholder: "", initial: committed, error }, &ui_state.fields, after, t, window, cx)
    };
    let env_var = match &v.access {
        Access::System(var) => var.as_deref(),
        _ => None,
    };
    let changing = ui_state.changing_address.contains(&pid);
    let http = matches!(p.kind, K::OpenAi | K::Anthropic | K::Gemini);

    let mut body = div().px(r(16.)).pt(r(2.)).pb(r(16.)).flex().flex_col();
    if http {
        body = body.child(key_field(key_target.clone(), v.saved, None, env_var, ui_state, t, window, cx));
        let addr_open = changing || p.base_url.is_none();
        let addr_fold_id = SharedString::from(format!("prov-addr-fold-{pid}"));
        if ui::unfolding_live(addr_fold_id.clone(), addr_open, window, cx) {
            let addr = follow.track(
                addr_fold_id.as_ref(),
                div().pt(r(14.)).child(text_field(
                    FieldId::Address(pid.clone()),
                    "Address",
                    p.base_url.clone().unwrap_or_default(),
                    None,
                    None,
                    window,
                    cx,
                )),
            );
            body = body.children(ui::unfolding(addr_fold_id, addr_open, 200, addr, window, cx));
        }
    } else if p.kind.is_local_server() {
        let check_pid = pid.clone();
        let check_id = SharedString::from(format!("prov-check-{pid}"));
        let check = solid_button(check_id.clone(), "Check", true, t)
            .button_stop(t).on_click(cx.listener(move |this, _, window, cx| {
                this.commit_field(FieldId::Address(check_pid.clone()), cx);
                this.blur_fields(window, cx);
                let pid = check_pid.clone();
                Models::cloned(cx).settings.update(cx, |st, cx| st.check_servers(Some(pid), cx));
            }));
        let check = pressed(check_id, true, check, window, cx);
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
            window,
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
            "It can\u{2019}t search the web."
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
                window,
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
            window,
            cx,
        )));
        if p.kind != K::ClaudeCli {
            two = two.child(div().flex_1().min_w_0().child(text_field(
                FieldId::Options(pid.clone()),
                "Options",
                p.args.join(" "),
                None,
                None,
                window,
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
                to = to.child(div().text_color(t.c.faint).child("\u{00B7}")).child(
                    quiet_button(SharedString::from(format!("prov-change-{pid}")), "Change", false, t).button_stop(t).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.providers_ui.changing_address.insert(change_pid.clone());
                            this.follow_fold(format!("prov-addr-fold-{change_pid}"), cx);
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
                    .button_stop(t).on_click(cx.listener(move |this, _, _, cx| this.remove_key(del.clone(), cx))),
            );
        }
        if !p.builtin {
            let rm_pid = pid.clone();
            let mut rm = quiet_button(SharedString::from(format!("prov-rm-{pid}")), "Remove provider", true, t).button_stop(t).on_click(
                cx.listener(move |this, _, _, cx| this.remove_provider(rm_pid.clone(), cx)),
            );
            if !v.saved {
                rm = rm.ml_auto();
            }
            foot = foot.child(rm);
        }
        body = body.child(foot);
        if let Some(err) = ui_state.remove_errors.get(&pid) {
            body = body.child(div().mt(r(7.)).text_size(r(13.)).line_height(relative(1.4)).text_color(t.c.text(TextColor::Red)).child(err.clone()));
        }
    }
    body
}

fn render_new_provider(ui_state: &ProvidersUiState, ready: bool, t: &Theme, window: &mut Window, cx: &mut Context<CustomizeDialog>) -> Div {
    use super::fields::NewField;
    let kind = ui_state.new_kind.unwrap_or(ProviderKind::OpenAi);
    let http = super::new_needs_address(kind);
    let field = |f: NewField, label: &str, placeholder: &str, window: &mut Window, cx: &mut Context<CustomizeDialog>| {
        let view = FieldView { id: FieldId::New(f), label, placeholder, initial: String::new(), error: None };
        field_input(view, &ui_state.fields, None, t, window, cx)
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
                .press(
                    t,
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
        form = form.child(two(field(NewField::Name, "Name", name_ph, window, cx), field(NewField::Address, "Address", addr_ph, window, cx)));
        if kind == ProviderKind::Local {
            form = form.child(help_line("It speaks OpenAI\u{2019}s API, and lists its own models.", t));
        } else {
            form = form.child(field(NewField::Models, "Models  Optional, separated by commas", "llama-3.3-70b-versatile, openai/gpt-oss-120b", window, cx));
        }
    } else {
        form = form
            .child(two(field(NewField::Name, "Name", name_ph, window, cx), field(NewField::Command, "Command", "my-agent", window, cx)))
            .child(two(
                field(NewField::Options, "Options", "acp", window, cx),
                field(NewField::Models, "Models  Optional, separated by commas", "llama-3.3-70b-versatile", window, cx),
            ));
    }
    let mut add = solid_button("new-provider-add".into(), "Add provider", ready, t);
    if ready {
        add = add
            .button_stop(t).on_click(cx.listener(|this, _, window, cx| this.submit_new_provider(window, cx)));
    }
    form.child(
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap(r(8.))
            .child(
                quiet_button("new-provider-cancel".into(), "Cancel", false, t)
                    .button_stop(t).on_click(cx.listener(|this, _, _, cx| this.cancel_new_provider(cx))),
            )
            .child(pressed("new-provider-add".into(), ready, add, window, cx)),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_web_search(
    s: &Settings,
    status: Option<&SearchStatus>,
    search_error: Option<&str>,
    ui_state: &ProvidersUiState,
    follow: &FollowTracker,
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
        .press(
            t,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.providers_ui.search_menu_open = !this.providers_ui.search_menu_open;
                cx.notify();
            }),
        )
        .child(pinned_label)
        .child(icon_with_stroke(Icon::ChevronDown, r(14.), Stroke::W17).text_color(t.c.faint).with_transformation(Transformation::rotate(radians(ui::chevron_turn("search-engine-picker-chev", ui_state.search_menu_open, std::f32::consts::PI, window, cx)))));

    let picker_btn = ui::pressable(&"search-engine-picker".into(), 0.97, tokens::PRESS, picker_btn, window, cx);
    let mut picker_wrap = div().relative().flex_none().child(picker_btn);
    if ui::rising_live("search-engine-pop", ui_state.search_menu_open, window, cx) {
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
        let rid = ElementId::from("search-pick-auto");
        let (hot, on_hover) = ui::hot(&rid, window, cx);
        let bg = hot.color("bg", with_alpha(t.c.shelf, 0.0), t.c.shelf, tokens::UI_FAST, window, cx);
        content = content
            .child(
                div()
                    .id(rid)
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(r(10.))
                    .py(r(6.))
                    .rounded(r(7.))
                    .text_size(r(13.5))
                    .text_color(t.c.ink)
                    .cursor(crate::cursors::hand())
                    .bg(bg)
.on_hover(on_hover)
                    .press_item(
                        t,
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
            let rid = ElementId::from(SharedString::from(format!("search-pick-{}", eng.as_str())));
            let (hot, on_hover) = ui::hot(&rid, window, cx);
            let bg = hot.color("bg", with_alpha(t.c.shelf, 0.0), t.c.shelf, tokens::UI_FAST, window, cx);
            content = content.child(
                div()
                    .id(rid)
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(r(10.))
                    .py(r(6.))
                    .rounded(r(7.))
                    .text_size(r(13.5))
                    .text_color(t.c.ink)
                    .cursor(crate::cursors::hand())
                    .bg(bg)
.on_hover(on_hover)
                    .press_item(
                        t,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.providers_ui.search_menu_open = false;
                            Models::cloned(cx)
                                .settings
                                .update(cx, |st, cx| st.update(|v| v.web_search_engine = Some(eng), cx));
                            if !eng_has_key && this.providers_ui.expanded_search.insert(eng) {
                                this.follow_fold(format!("search-fold-{}", eng.as_str()), cx);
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
        if let Some(pop) = ui::popover("search-engine-pop", ui_state.search_menu_open, ui::Origin::TopRight, content, { let me = cx.entity().downgrade(); std::rc::Rc::new(move |_, cx| { let _ = me.update(cx, |this, cx| { this.providers_ui.search_menu_open = false; cx.notify(); }); }) }, window, cx) {
            picker_wrap = picker_wrap.child(deferred(div().absolute().right_0().top(r(36.)).child(pop)).with_priority(35));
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
            Some(e) if e.error.is_some() => "Key can\u{2019}t be read".into(),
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
                .button_stop_inside(t).on_click(cx.listener(move |this, _, _, cx| {
                    if !this.providers_ui.expanded_search.remove(&eng) {
                        this.providers_ui.expanded_search.insert(eng);
                        this.follow_fold(format!("search-fold-{}", eng.as_str()), cx);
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
                    icon_with_stroke(Icon::ChevronRight, r(14.), Stroke::W17)
                        .text_color(t.c.faint)
                        .with_transformation(Transformation::rotate(radians(ui::chevron_turn(SharedString::from(format!("search-row-chev-{}", eng.as_str())), expanded, std::f32::consts::FRAC_PI_2, window, cx)))),
                ),
        );
        let fold_id = SharedString::from(format!("search-fold-{}", eng.as_str()));
        if ui::unfolding_live(fold_id.clone(), expanded, window, cx) {
            let target = KeyTarget::Search(eng);
            let saved = eng_status.is_some_and(|e| e.has_stored_key);
            let env = eng_status.filter(|e| e.has_env_key && !e.has_stored_key).map(|e| e.env_var.as_str());
            let mut foot = div().mt(r(12.)).flex().flex_wrap().items_center().gap_x(r(16.)).gap_y(r(8.));
            if let Some(url) = eng_status.map(|e| e.docs_url.clone()) {
                foot = foot.child(
                    quiet_button(SharedString::from(format!("search-docs-{}", eng.as_str())), "Get a key", false, t)
                        .button_stop(t).on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
            if saved {
                let del = target.clone();
                foot = foot.child(
                    quiet_button(SharedString::from(format!("search-key-del-{}", eng.as_str())), "Remove key", false, t)
                        .ml_auto()
                        .button_stop(t).on_click(cx.listener(move |this, _, _, cx| this.remove_key(del.clone(), cx))),
                );
            }
            let body = follow.track(
                fold_id.as_ref(),
                div()
                    .px(r(16.))
                    .pt(r(2.))
                    .pb(r(16.))
                    .flex()
                    .flex_col()
                    .child(key_field(target, saved, None, env, ui_state, t, window, cx))
                    .child(foot),
            );
            row = row.children(ui::unfolding(fold_id, expanded, 200, body, window, cx));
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

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::theme::{theme, ThemeInputs};
    use crate::verify::probe::Rig;

    fn dummy_view(id: &str, listed: bool) -> ProviderView {
        ProviderView {
            provider: ProviderConfig {
                id: id.into(),
                name: id.into(),
                kind: ProviderKind::OpenAi,
                base_url: Some("https://api.example.com".into()),
                command: None,
                args: vec![],
                env_var: None,
                models: vec![],
                builtin: false,
            },
            access: Access::Missing,
            saved: false,
            jobs: vec![],
            listed,
        }
    }

    #[test]
    fn provider_status_colors_ease_over_180ms_ui() {
        let warn = Rc::new(Cell::new(false));
        let flag = warn.clone();
        let mut rig = Rig::new(false, move |w, cx| {
            let t = theme(cx);
            status_colors("openai", flag.get(), &t, w, cx)
        });
        let light = Theme::resolve(&ThemeInputs::default(), false);
        let (fg0, dot0) = rig.frame();
        assert!((fg0.r - light.c.faint.r).abs() < 1e-3);
        assert!(dot0.a < 1e-3, "dot starts transparent: {dot0:?}");

        warn.set(true);
        rig.frame();
        let (fg_mid, dot_mid) = rig.at(90);
        let e = Ease::Ui.sample(0.5);
        assert!((dot_mid.a - e).abs() < 2e-2, "dot at 90ms: {}, expected ~{e}", dot_mid.a);
        assert!(fg_mid.r != light.c.faint.r && fg_mid.r != light.c.graphite.r, "text easing mid-way: {fg_mid:?}");

        let (fg_end, dot_end) = rig.at(90);
        assert!((fg_end.r - light.c.graphite.r).abs() < 1e-3);
        assert!((dot_end.a - 1.0).abs() < 1e-3);
    }

    #[test]
    fn sync_shown_tracks_leaving_rows_for_200ms_and_drops_immediately_under_reduced_motion() {
        let t0 = Instant::now();
        let a = dummy_view("a", true);
        let b = dummy_view("b", true);

        // Normal motion: removing `b` keeps it in `leaving_providers` until 200ms elapse.
        let mut state = ProvidersUiState::default();
        state.sync_shown(&[a.clone(), b.clone()], t0, false);
        assert!(state.leaving_providers.is_empty());
        assert!(state.initial_providers.contains("a") && state.initial_providers.contains("b"));

        state.sync_shown(std::slice::from_ref(&a), t0 + Duration::from_millis(10), false);
        assert_eq!(state.leaving_providers.len(), 1);
        assert_eq!(state.leaving_providers[0].0, 1);
        assert_eq!(state.leaving_providers[0].1.provider.id, "b");
        assert!(!state.initial_providers.contains("b"));

        state.sync_shown(std::slice::from_ref(&a), t0 + Duration::from_millis(10 + 100), false);
        assert_eq!(state.leaving_providers.len(), 1);

        state.sync_shown(std::slice::from_ref(&a), t0 + Duration::from_millis(10 + PROVIDER_ROW_FOLD_MS), false);
        assert!(state.leaving_providers.is_empty());

        // Reduced motion: removing `b` drops it immediately with no leaving row held.
        let mut rm_state = ProvidersUiState::default();
        rm_state.sync_shown(&[a.clone(), b], t0, true);
        rm_state.sync_shown(&[a], t0 + Duration::from_millis(10), true);
        assert!(rm_state.leaving_providers.is_empty());
    }

    #[test]
    fn provider_address_fold_unfolds_over_200ms_and_snaps_under_reduced_motion() {
        use crate::motion::{presence, Enter};
        let open = Rc::new(Cell::new(false));
        let flag = open.clone();
        let mut rig = Rig::new(false, move |w, cx| {
            presence(("prov-addr-fold-openai", "unfold"), flag.get(), Enter::Unfold { ms: 200 }, w, cx)
        });
        assert!(rig.frame().is_none());
        open.set(true);
        rig.frame();
        let mid = rig.at(100).expect("mid unfold");
        let e = Ease::QuintOut.sample(0.5);
        assert!((mid.reveal - e).abs() < 2e-2, "mid reveal: {}, expected ~{e}", mid.reveal);
        let end = rig.at(100).expect("end unfold");
        assert!((end.reveal - 1.0).abs() < 1e-3);

        // Under reduced motion, unfold snaps immediately to full reveal.
        let rm_open = Rc::new(Cell::new(false));
        let rm_flag = rm_open.clone();
        let mut rm_rig = Rig::new(true, move |w, cx| {
            presence(("prov-addr-fold-rm", "unfold"), rm_flag.get(), Enter::Unfold { ms: 200 }, w, cx)
        });
        assert!(rm_rig.frame().is_none());
        rm_open.set(true);
        let snapped = rm_rig.frame().expect("snapped unfold");
        assert!((snapped.reveal - 1.0).abs() < 1e-3);
    }
}
