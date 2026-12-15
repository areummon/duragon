//! Customize dialog (`src/lib/components/customize/CustomizeDialog.svelte`, spec 4.21).
//!
//! 8 pages: General, Appearance, Keyboard, Providers, Minds, About you, Voice, Help.
pub mod about;
pub mod appearance;
pub mod controls;
pub mod fields;
pub mod general;
pub mod help;
pub mod keyboard;
pub mod minds;
pub mod providers;
pub mod voice;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use crate::motion::scroll::{FollowScroll, SmoothScroll, Target};
use crate::ui::KeyStop;
use gpui_kit::base::FocusTrapElement;
use gpui_kit::*;

use crate::motion::{presence, tokens, Enter, VisualExt};
use crate::state::keymap::{is_modifier_only_key, AppAction, Chord};
use crate::state::{CustomizePage, KeyDone, KeyOp, Layer, LayersEvent, Modal, Models, SaveDone};
use crate::theme::{theme, with_alpha, ThemeState};
use crate::ui::text_field::{EnterKey, TextField, TextFieldEvent};
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};
use crate::verify::test_id::{TestId, TestIdExt};

use duragon_core::model::{default_providers, ProviderConfig};
use duragon_core::model::ProviderKind;
use fields::{FieldId, KeyTarget, NewField};
use providers::{OpenJobPicker, ProvidersUiState};

struct NavItem {
    page: CustomizePage,
    label: &'static str,
    title: &'static str,
    icon: Icon,
    gap_top: bool,
    push_bottom: bool,
}

const NAV: &[NavItem] = &[
    NavItem { page: CustomizePage::General, label: "General", title: "General", icon: Icon::SlidersHorizontal, gap_top: false, push_bottom: false },
    NavItem { page: CustomizePage::Appearance, label: "Appearance", title: "Appearance", icon: Icon::Palette, gap_top: false, push_bottom: false },
    NavItem { page: CustomizePage::Keyboard, label: "Keyboard", title: "Keyboard", icon: Icon::Keyboard, gap_top: false, push_bottom: false },
    NavItem { page: CustomizePage::Providers, label: "Providers", title: "Providers", icon: Icon::KeyRound, gap_top: true, push_bottom: false },
    NavItem { page: CustomizePage::Minds, label: "Minds", title: "Minds", icon: Icon::Users, gap_top: false, push_bottom: false },
    NavItem { page: CustomizePage::About, label: "About you", title: "About you", icon: Icon::User, gap_top: false, push_bottom: false },
    NavItem { page: CustomizePage::Voice, label: "Voice", title: "Voice", icon: Icon::Volume2, gap_top: false, push_bottom: false },
    NavItem { page: CustomizePage::Help, label: "Help", title: "Help", icon: Icon::CircleHelp, gap_top: false, push_bottom: true },
];

/// What choosing an option of an open picker does.
#[derive(Clone, Debug)]
pub enum Pick {
    Model { job: providers::JobKind, pid: String, model: String, current: bool },
    Voice { id: String, current: bool },
    Listen { id: String, current: bool },
    /// The note that a model name has to be typed: it cannot be chosen.
    Nothing,
}

/// Reports the window-space vertical bounds of the currently unfolding block to [`FollowScroll`].
#[derive(Clone, Default)]
pub struct FollowTracker {
    pub target: Option<SharedString>,
    pub bounds: Rc<Cell<Option<(f32, f32)>>>,
}

impl FollowTracker {
    pub fn track(&self, id: &str, el: Div) -> Div {
        if self.target.as_deref() != Some(id) {
            return el;
        }
        let slot = self.bounds.clone();
        el.relative().child(
            canvas(
                move |bounds, _, _| slot.set(Some((f32::from(bounds.top()), f32::from(bounds.bottom())))),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
    }
}

pub struct CustomizeDialog {
    focus: FocusHandle,
    scroll: ScrollHandle,
    smooth: SmoothScroll,
    follow: FollowScroll,
    follow_id: Option<SharedString>,
    follow_bounds: Rc<Cell<Option<(f32, f32)>>>,
    last_page: Option<CustomizePage>,
    /// Active Keyboard rebinding state.
    rebinding: Option<AppAction>,
    rebind_error: Option<(AppAction, String)>,
    about: Entity<TextField>,
    /// The writer's own words until they are stored (`AboutPage.svelte` `edit`).
    about_edit: Option<String>,
    about_save_task: Option<Task<()>>,
    /// The filter of whichever picker is open.
    picker_query: Entity<TextField>,
    /// Providers sub-UI state (open model/thinking picker, expanded rows, fields).
    pub providers_ui: ProvidersUiState,
}

impl CustomizeDialog {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        let focus = cx.focus_handle();
        let about = cx.new(|cx| {
            TextField::new(cx)
                .multi_line(EnterKey::Newline)
                .rows(5)
                .max_len(about::ABOUT_LIMIT)
                .placeholder("Nothing yet. Write what Duragon should know: what you do, what you’re working toward, how you like feedback.")
                .placeholder_color(fields::faint_placeholder)
        });
        let picker_query = cx.new(|cx| TextField::new(cx).placeholder_color(fields::faint_placeholder));

        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe_in(&models.settings, window, |this, _, window, cx| {
            this.sync_stored_fields(window, cx);
            cx.notify();
        })
        .detach();
        cx.observe(&models.library, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.keymap, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.voice, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.cancel_rebind(cx);
            }
        })
        .detach();
        cx.subscribe(&about, |this, _, event, cx| match event {
            TextFieldEvent::Changed => {
                this.about_edit = Some(this.about.read(cx).text().to_string());
                this.schedule_about_save(cx);
                cx.notify();
            }
            TextFieldEvent::Blur => this.flush_about(cx),
            TextFieldEvent::Focus => this.cancel_rebind(cx),
            TextFieldEvent::Submit { .. } => {}
        })
        .detach();
        cx.subscribe(&picker_query, |this, _, event, cx| {
            if *event == TextFieldEvent::Changed {
                this.providers_ui.picker_index = None;
                this.providers_ui.picker_scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        })
        .detach();

        cx.subscribe_in(&models.layers, window, |this, _, event, window, cx| match event {
            LayersEvent::Opened(Layer::Modal(Modal::Customize(page))) => {
                if *page == CustomizePage::Providers {
                    Models::cloned(cx).settings.update(cx, |s, cx| {
                        s.refresh_credentials(cx);
                        s.refresh_search_status(cx);
                        s.check_servers(None, cx);
                    });
                }
                if *page == CustomizePage::Voice {
                    Models::cloned(cx).voice.update(cx, |v, cx| {
                        v.refresh_voices(true, cx);
                        v.load_local_whisper(cx);
                    });
                }
                window.focus(&this.focus, cx);
                cx.notify();
            }
            LayersEvent::Closed(Layer::Modal(Modal::Customize(_))) => {
                this.flush_about(cx);
                this.cancel_rebind(cx);
                this.cancel_follow();
                this.providers_ui.open_picker = None;
                this.providers_ui.add_menu_open = false;
                this.providers_ui.search_menu_open = false;
                this.providers_ui.reset_rows();
                this.drop_fields(cx);
            }
            _ => {}
        })
        .detach();

        Self {
            focus,
            scroll: ScrollHandle::new(),
            smooth: SmoothScroll::default(),
            follow: FollowScroll::default(),
            follow_id: None,
            follow_bounds: Rc::new(Cell::new(None)),
            last_page: None,
            rebinding: None,
            rebind_error: None,
            about,
            about_edit: None,
            about_save_task: None,
            picker_query,
            providers_ui: ProvidersUiState::default(),
        }
    }

    /// Scrolls the page to its end, where the Voice page keeps its models.
    pub fn scroll_to_end(&mut self, window: &mut Window, cx: &mut App) {
        self.cancel_follow();
        self.smooth.scroll(&self.scroll, Target::Bottom, window, cx);
    }

    /// Keeps an unfolding block (`id`) in view inside the Customize scroll container for [`FOLLOW_MS`].
    pub fn follow_fold(&mut self, id: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.follow_id = Some(id.into());
        self.follow_bounds.set(None);
        self.follow.start(&self.scroll, cx);
        cx.notify();
    }

    pub fn cancel_follow(&mut self) {
        self.follow.cancel();
        self.follow_id = None;
        self.follow_bounds.set(None);
    }

    pub fn scroll_offset_y(&self) -> f32 {
        -f32::from(self.scroll.offset().y)
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn rebinding(&self) -> Option<AppAction> {
        self.rebinding
    }

    pub fn rebind_error(&self) -> Option<&(AppAction, String)> {
        self.rebind_error.as_ref()
    }

    pub fn begin_rebind(&mut self, action: AppAction, window: &mut Window, cx: &mut Context<Self>) {
        self.rebinding = Some(action);
        self.rebind_error = None;
        Models::cloned(cx).keymap.update(cx, |k, _| k.set_capturing(true));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn cancel_rebind(&mut self, cx: &mut Context<Self>) {
        let was_capturing = self.rebinding.take().is_some();
        let had_error = self.rebind_error.take().is_some();
        if was_capturing {
            Models::cloned(cx).keymap.update(cx, |k, _| k.set_capturing(false));
        }
        if was_capturing || had_error {
            cx.notify();
        }
    }

    pub fn reset_binding(&mut self, action: AppAction, cx: &mut Context<Self>) {
        if self.rebind_error.as_ref().is_some_and(|(a, _)| *a == action) {
            self.rebind_error = None;
        }
        Models::cloned(cx).keymap.update(cx, |k, cx| k.reset(action, cx));
        cx.notify();
    }

    pub fn reset_all_bindings(&mut self, cx: &mut Context<Self>) {
        self.cancel_rebind(cx);
        Models::cloned(cx).keymap.update(cx, |k, cx| k.reset_all(cx));
        cx.notify();
    }

    pub fn open_model_picker(&mut self, job: providers::JobKind, window: &mut Window, cx: &mut Context<Self>) {
        self.open_picker(OpenJobPicker::Model(job), window, cx);
    }

    fn open_picker(&mut self, picker: OpenJobPicker, window: &mut Window, cx: &mut Context<Self>) {
        self.providers_ui.open_picker = Some(picker);
        self.providers_ui.picker_index = None;
        self.picker_query.update(cx, |f, cx| f.set_text("", cx));
        if matches!(picker, OpenJobPicker::Model(_) | OpenJobPicker::Voice | OpenJobPicker::Listen) {
            TextField::focus(&self.picker_query, window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub fn toggle_job_picker(&mut self, picker: OpenJobPicker, window: &mut Window, cx: &mut Context<Self>) {
        if self.providers_ui.open_picker == Some(picker) {
            self.providers_ui.open_picker = None;
            window.focus(&self.focus, cx);
        } else {
            self.open_picker(picker, window, cx);
        }
        self.providers_ui.add_menu_open = false;
        self.providers_ui.search_menu_open = false;
        cx.notify();
    }

    /// The filter text of the open picker.
    pub fn picker_query<'a>(&self, cx: &'a App) -> &'a str {
        self.picker_query.read(cx).text()
    }

    pub fn highlight_option(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.providers_ui.picker_index != Some(index) {
            self.providers_ui.picker_index = Some(index);
            cx.notify();
        }
    }

    /// Arrows, Home, End and Enter inside a picker (`ModelPicker.svelte`, `VoicePicker.svelte` `onkeydown`).
    /// `rows` gives each option's child index in the list, to scroll it into view.
    pub fn picker_key(&mut self, e: &KeyDownEvent, picks: &[Pick], rows: &[usize], active: usize, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        if picks.is_empty() || m.shift || m.control || m.alt || m.platform || self.picker_query.read(cx).is_composing() {
            return;
        }
        let n = picks.len();
        let to = match e.keystroke.key.as_str() {
            "down" => (active + 1) % n,
            "up" => (active + n - 1) % n,
            "home" => 0,
            "end" => n - 1,
            "enter" => {
                cx.stop_propagation();
                self.pick(&picks[active.min(n - 1)], cx);
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        self.providers_ui.picker_index = Some(to);
        if to == 0 {
            self.providers_ui.picker_scroll.set_offset(point(px(0.), px(0.)));
        } else if let Some(&row) = rows.get(to) {
            self.providers_ui.picker_scroll.scroll_to_item(row);
        }
        cx.notify();
    }

    /// Chooses an option and closes the picker. Choosing what is already in use stores nothing.
    pub fn pick(&mut self, pick: &Pick, cx: &mut Context<Self>) {
        type Change = Box<dyn FnOnce(&mut duragon_core::model::Settings)>;
        let update: Option<Change> = match pick.clone() {
            Pick::Nothing => return,
            Pick::Model { current: true, .. } | Pick::Voice { current: true, .. } | Pick::Listen { current: true, .. } => None,
            Pick::Model { job, pid, model, .. } => Some(Box::new(move |s| match job {
                providers::JobKind::Read => {
                    s.read_provider = pid;
                    s.read_model = model;
                }
                providers::JobKind::Chat => {
                    s.chat_provider = pid;
                    s.chat_model = model;
                }
                providers::JobKind::Draw => {
                    s.draw_provider = pid;
                    s.draw_model = model;
                }
            })),
            Pick::Voice { id, .. } => Some(Box::new(move |s| s.voice_name = id)),
            Pick::Listen { id, .. } => Some(Box::new(move |s| s.listen_model = id)),
        };
        self.providers_ui.open_picker = None;
        self.picker_query.update(cx, |f, cx| f.set_text("", cx));
        if let Some(update) = update {
            Models::cloned(cx).settings.update(cx, |st, cx| st.update(update, cx));
        }
        cx.notify();
    }

    pub fn focus_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        TextField::focus(&self.about, window, cx);
        cx.notify();
    }

    /// The About you field, for tests and parity states.
    pub fn about_field(&self) -> Entity<TextField> {
        self.about.clone()
    }

    /// Takes focus off whatever field has it, so its edit is stored (the field's blur does that).
    pub fn blur_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = window.focused(cx);
        let in_field = focused.as_ref().is_some_and(|h| {
            *h == self.about.read(cx).focus_handle()
                || self.providers_ui.fields.input_handles(cx).iter().any(|f| f == h)
        });
        if in_field {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub fn focus_field(&mut self, id: FieldId, window: &mut Window, cx: &mut Context<Self>) {
        let initial = self.committed_text(&id, cx);
        let input = self.providers_ui.fields.ensure(&id, || initial, window, cx);
        TextField::focus(&input, window, cx);
        cx.notify();
    }

    /// The text of a field made so far, for tests and parity states.
    pub fn field_text(&self, id: &FieldId, cx: &App) -> Option<String> {
        self.providers_ui.fields.text(id, cx)
    }

    pub fn on_field_event(&mut self, id: FieldId, event: TextFieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TextFieldEvent::Changed => cx.notify(),
            TextFieldEvent::Focus => {
                self.cancel_rebind(cx);
                cx.notify();
            }
            TextFieldEvent::Blur => {
                if id.is_stored() {
                    self.commit_field(id, cx);
                }
                cx.notify();
            }
            TextFieldEvent::Submit { .. } => match id {
                FieldId::Key(target) => self.submit_key(target, cx),
                FieldId::New(_) => self.submit_new_provider(window, cx),
                stored => self.commit_field(stored, cx),
            },
        }
    }

    fn committed_text(&self, id: &FieldId, cx: &App) -> String {
        let settings = Models::get(cx).settings.read(cx);
        let provider = |pid: &str| settings.value().resolved_providers().into_iter().find(|p| p.id == pid);
        match id {
            FieldId::Key(_) | FieldId::New(_) => String::new(),
            FieldId::Address(pid) => provider(pid).and_then(|p| p.base_url).unwrap_or_default(),
            FieldId::Command(pid) => provider(pid).and_then(|p| p.command).unwrap_or_default(),
            FieldId::Options(pid) => provider(pid).map(|p| p.args.join(" ")).unwrap_or_default(),
        }
    }

    /// Shows the stored value in every stored-value field that is not being edited.
    fn sync_stored_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stored: Vec<(FieldId, Entity<TextField>)> = self
            .providers_ui
            .fields
            .get_mut()
            .iter()
            .filter(|(id, _)| id.is_stored())
            .map(|(id, f)| (id.clone(), f.input.clone()))
            .collect();
        for (id, input) in stored {
            if !input.read(cx).is_focused(window) {
                let text = self.committed_text(&id, cx);
                input.update(cx, |f, cx| f.set_text(&text, cx));
            }
        }
    }

    /// Stores a stored-value field's edit when it differs from what is stored (`<input onchange>`).
    /// A blank goes back to what the provider came with; the field then shows what was stored.
    fn commit_field(&mut self, id: FieldId, cx: &mut Context<Self>) {
        let Some(text) = self.providers_ui.fields.text(&id, cx) else { return };
        let committed = self.committed_text(&id, cx);
        if text == committed {
            return;
        }
        let text = text.trim().to_string();
        let preset = |pid: &str| default_providers().into_iter().find(|p| p.id == pid);
        let pid;
        let shown;
        let patch: Box<dyn Fn(&mut ProviderConfig)>;
        match id.clone() {
            FieldId::Address(p) => {
                let value = Some(text).filter(|t| !t.is_empty()).or_else(|| preset(&p).and_then(|d| d.base_url));
                shown = value.clone().unwrap_or(committed);
                pid = p;
                patch = Box::new(move |c| {
                    if let Some(v) = value.clone() {
                        c.base_url = Some(v);
                    }
                });
            }
            FieldId::Command(p) => {
                let value = Some(text).filter(|t| !t.is_empty()).or_else(|| preset(&p).and_then(|d| d.command));
                shown = value.clone().unwrap_or(committed);
                pid = p;
                patch = Box::new(move |c| {
                    if let Some(v) = value.clone() {
                        c.command = Some(v);
                    }
                });
            }
            FieldId::Options(p) => {
                let args: Vec<String> = text.split_whitespace().map(String::from).collect();
                shown = args.join(" ");
                pid = p;
                patch = Box::new(move |c| c.args = args.clone());
            }
            FieldId::Key(_) | FieldId::New(_) => return,
        }
        if let Some(input) = self.providers_ui.fields.input(&id) {
            input.update(cx, |f, cx| f.set_text(&shown, cx));
        }
        let unchanged = Models::get(cx).settings.read(cx).value().resolved_providers().iter().find(|c| c.id == pid).is_none_or(|old| {
            let mut new = old.clone();
            patch(&mut new);
            new == *old
        });
        if unchanged {
            cx.notify();
            return;
        }
        Models::cloned(cx).settings.update(cx, |st, cx| {
            st.update(
                move |s| {
                    let mut all = s.resolved_providers();
                    if let Some(c) = all.iter_mut().find(|c| c.id == pid) {
                        patch(c);
                    }
                    s.providers = all;
                },
                cx,
            )
        });
        cx.notify();
    }

    /// Closing the dialog stores what the stored-value fields hold and forgets every draft, keys included.
    fn drop_fields(&mut self, cx: &mut Context<Self>) {
        let stored: Vec<FieldId> = self.providers_ui.fields.get_mut().keys().filter(|id| id.is_stored()).cloned().collect();
        for id in stored {
            self.commit_field(id, cx);
        }
        self.providers_ui.fields.get_mut().clear();
        self.providers_ui.creating = false;
        self.picker_query.update(cx, |f, cx| f.set_text("", cx));
    }

    pub fn begin_new_provider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.providers_ui.fields.get_mut().retain(|id, _| !matches!(id, FieldId::New(_)));
        self.providers_ui.creating = true;
        self.providers_ui.new_kind = Some(ProviderKind::OpenAi);
        self.follow_fold("prov-new-fold", cx);
        self.focus_field(FieldId::New(NewField::Name), window, cx);
    }

    /// Removes a custom provider. A refusal brings it back open, with the reason under it (`ProviderRow.svelte` `remove`).
    pub fn remove_provider(&mut self, pid: String, cx: &mut Context<Self>) {
        self.providers_ui.remove_errors.remove(&pid);
        self.providers_ui.expanded_providers.remove(&pid);
        self.providers_ui.pinned_providers.remove(&pid);
        let weak = cx.weak_entity();
        let failed = pid.clone();
        let done: SaveDone = Box::new(move |res, cx| {
            let Err(reason) = res else {
                return;
            };
            let _ = weak.update(cx, |d, cx| {
                d.providers_ui.expanded_providers.insert(failed.clone());
                d.providers_ui.pinned_providers.insert(failed.clone());
                d.providers_ui.remove_errors.insert(failed, format!("The provider wasn’t removed: {reason}."));
                cx.notify();
            });
        });
        Models::cloned(cx).settings.update(cx, |st, cx| st.remove_provider(pid, Some(done), cx));
        cx.notify();
    }

    pub fn cancel_new_provider(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.providers_ui.creating) {
            self.providers_ui.fields.get_mut().retain(|id, _| !matches!(id, FieldId::New(_)));
            cx.notify();
        }
    }

    pub fn pick_new_kind(&mut self, kind: ProviderKind, cx: &mut Context<Self>) {
        self.providers_ui.new_kind = Some(kind);
        cx.notify();
    }

    fn new_text(&self, f: NewField, cx: &App) -> String {
        self.providers_ui.fields.text(&FieldId::New(f), cx).unwrap_or_default()
    }

    /// Whether the New provider form has what it needs: a name, and an address or a command.
    pub fn new_provider_ready(&self, cx: &App) -> bool {
        self.providers_ui.new_ready(cx)
    }

    pub fn submit_new_provider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.providers_ui.creating || !self.new_provider_ready(cx) {
            return;
        }
        let kind = self.providers_ui.new_kind.unwrap_or(ProviderKind::OpenAi);
        let http = new_needs_address(kind);
        let name = self.new_text(NewField::Name, cx).trim().to_string();
        let words = |text: String, split: &dyn Fn(char) -> bool| -> Vec<String> {
            text.split(split).map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect()
        };
        let mut models = words(self.new_text(NewField::Models, cx), &|c| c == ',');
        let mut seen = std::collections::HashSet::new();
        models.retain(|m| seen.insert(m.clone()));
        let slug: String = {
            let mut s = String::new();
            for c in name.to_lowercase().chars() {
                if c.is_ascii_alphanumeric() {
                    s.push(c);
                } else if !s.ends_with('-') {
                    s.push('-');
                }
            }
            s.trim_matches('-').to_string()
        };
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let id = format!("{}-{}", if slug.is_empty() { "custom" } else { &slug }, base36(millis));
        let provider = ProviderConfig {
            id: id.clone(),
            name,
            kind,
            base_url: http.then(|| self.new_text(NewField::Address, cx).trim().to_string()),
            command: (!http).then(|| self.new_text(NewField::Command, cx).trim().to_string()),
            args: if http { vec![] } else { words(self.new_text(NewField::Options, cx), &char::is_whitespace) },
            env_var: None,
            models,
            builtin: false,
        };
        self.providers_ui.creating = false;
        self.providers_ui.fields.get_mut().retain(|id, _| !matches!(id, FieldId::New(_)));
        self.providers_ui.pinned_providers.insert(id.clone());
        self.providers_ui.expanded_providers.insert(id.clone());
        self.follow_fold(format!("prov-row-fold-{id}"), cx);
        Models::cloned(cx).settings.update(cx, |st, cx| {
            st.update(move |s| {
                let mut all = s.resolved_providers();
                all.push(provider);
                s.providers = all;
            }, cx)
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn key_saved(&self, target: &KeyTarget, cx: &Context<Self>) -> bool {
        let st = Models::get(cx).settings.read(cx);
        match target {
            KeyTarget::Provider(pid) => st.credential_statuses().iter().any(|c| &c.provider_id == pid && c.has_stored_key),
            KeyTarget::Search(engine) => st
                .search_status()
                .is_some_and(|s| s.engines.iter().any(|e| e.engine == *engine && e.has_stored_key)),
        }
    }

    /// Saves the typed key. The draft stays, with the reason shown under it, when the core refuses.
    pub fn submit_key(&mut self, target: KeyTarget, cx: &mut Context<Self>) {
        let saved = self.key_saved(&target, cx);
        let id = FieldId::Key(target.clone());
        let key = self.providers_ui.fields.text(&id, cx).unwrap_or_default().trim().to_string();
        let Some(field) = self.providers_ui.fields.get_mut().get_mut(&id) else { return };
        if field.busy || key.is_empty() {
            return;
        }
        field.busy = true;
        field.error = None;
        let op = match &target {
            KeyTarget::Provider(id) => KeyOp::SetProvider { id: id.clone(), key },
            KeyTarget::Search(engine) => KeyOp::SetSearch { engine: *engine, key },
        };
        let failed = move |reason: String| {
            format!("The key wasn’t saved: {reason}.{}", if saved { " Your old key is still in place." } else { "" })
        };
        self.run_key_op(id, op, Some(failed), cx);
    }

    pub fn remove_key(&mut self, target: KeyTarget, cx: &mut Context<Self>) {
        let id = FieldId::Key(target.clone());
        if let Some(field) = self.providers_ui.fields.get_mut().get_mut(&id) {
            if field.busy {
                return;
            }
            field.busy = true;
            field.error = None;
        }
        let op = match &target {
            KeyTarget::Provider(id) => KeyOp::DeleteProvider { id: id.clone() },
            KeyTarget::Search(engine) => KeyOp::DeleteSearch { engine: *engine },
        };
        self.run_key_op(id, op, None::<fn(String) -> String>, cx);
        cx.notify();
    }

    /// Runs a key operation. Its outcome lands on the field if the field is still there; closing the dialog
    /// forgets it, as unmounting `ApiKeyField` does.
    fn run_key_op(
        &mut self,
        id: FieldId,
        op: KeyOp,
        save_failed: Option<impl Fn(String) -> String + 'static>,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.weak_entity();
        let saving = save_failed.is_some();
        let done: KeyDone = Box::new(move |res, cx| {
            let _ = weak.update(cx, |d, cx| {
                let Some(field) = d.providers_ui.fields.get_mut().get_mut(&id) else { return };
                field.busy = false;
                match res {
                    Ok(()) if saving => {
                        let input = field.input.clone();
                        input.update(cx, |f, cx| f.set_text("", cx));
                    }
                    Ok(()) => {}
                    Err(reason) => {
                        field.error = Some(match &save_failed {
                            Some(f) => f(reason),
                            None => format!("The key wasn’t removed: {reason}."),
                        });
                    }
                }
                cx.notify();
            });
        });
        Models::cloned(cx).settings.update(cx, |st, cx| st.run_key_op(op, done, cx));
        cx.notify();
    }

    fn flush_about(&mut self, cx: &mut Context<Self>) {
        self.about_save_task = None;
        let Some(text) = self.about_edit.clone() else {
            return;
        };
        let weak = cx.weak_entity();
        let sent = text.clone();
        let done: SaveDone = Box::new(move |stored, cx| {
            if stored.is_ok() {
                let _ = weak.update(cx, |d, cx| {
                    if d.about_edit.as_deref() == Some(sent.as_str()) {
                        d.about_edit = None;
                        cx.notify();
                    }
                });
            }
        });
        Models::cloned(cx)
            .settings
            .update(cx, |s, cx| s.update_then(move |v| v.about_you = text, Some(done), cx));
    }

    fn schedule_about_save(&mut self, cx: &mut Context<Self>) {
        self.about_save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let _ = this.update(cx, |d, cx| d.flush_about(cx));
        }));
    }

    /// Bubble-phase Escape hook called by `Workspace::handle_escape`.
    pub fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.rebinding.is_some() {
            self.cancel_rebind(cx);
            return true;
        }
        if self.providers_ui.creating {
            self.cancel_new_provider(cx);
            return true;
        }
        if self.providers_ui.open_picker.take().is_some()
            || std::mem::take(&mut self.providers_ui.add_menu_open)
            || std::mem::take(&mut self.providers_ui.search_menu_open)
        {
            cx.notify();
            return true;
        }
        false
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_about(cx);
        self.cancel_rebind(cx);
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.close(|layer| matches!(layer, Layer::Modal(Modal::Customize(_))), window, cx);
        });
    }

    /// Live keyboard shortcut rebinding: the next chord becomes the binding.
    fn on_key_down(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let Some(target) = self.rebinding else { return };
        cx.stop_propagation();
        if k.key.eq_ignore_ascii_case("escape") {
            self.cancel_rebind(cx);
            return;
        }
        if is_modifier_only_key(&k.key) {
            return;
        }
        let chord = Chord::from_keystroke(k);
        let res = Models::cloned(cx).keymap.update(cx, |km, cx| km.set_override(target, chord, cx));
        match res {
            Ok(()) => {
                self.rebinding = None;
                self.rebind_error = None;
                Models::cloned(cx).keymap.update(cx, |km, _| km.set_capturing(false));
            }
            Err(msg) => {
                self.rebind_error = Some((target, msg));
            }
        }
        cx.notify();
    }
}

impl Render for CustomizeDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.smooth.drive(&self.scroll, window, cx);
        self.follow.drive(&self.scroll, self.follow_bounds.get(), window, cx);
        if !self.follow.active() && self.follow_id.is_some() {
            self.follow_id = None;
            self.follow_bounds.set(None);
        }
        let models = Models::get(cx).clone();
        let active_page = models
            .layers
            .read(cx)
            .stack()
            .filter_map(|l| match l {
                Layer::Modal(Modal::Customize(p)) => Some(*p),
                _ => None,
            })
            .last();
        let open = active_page.is_some();
        let Some(scrim_v) = presence("customize-scrim", open, Enter::Veil { ms: 200 }, window, cx) else {
            crate::motion::reset_switches("customize-page", window, cx);
            return div().into_any_element();
        };
        let card_v = presence("customize-card", open, Enter::Pop { from: 0.98, ms: 200 }, window, cx);
        let page = active_page.or(self.last_page).unwrap_or(CustomizePage::General);
        if self.last_page != Some(page) {
            self.blur_fields(window, cx);
            self.cancel_follow();
            self.last_page = Some(page);
            self.scroll.set_offset(point(px(0.), px(0.)));
            self.providers_ui.open_picker = None;
            self.providers_ui.add_menu_open = false;
            self.providers_ui.search_menu_open = false;
            if page != CustomizePage::Providers {
                self.providers_ui.reset_rows();
            }
        }

        let t = theme(cx);
        let settings_store = models.settings.read(cx);
        let settings_val = settings_store.value().clone();
        let cred_error = settings_store.credential_error().map(String::from);
        let search_status = settings_store.search_status().cloned();
        let search_error = settings_store.search_error().map(String::from);
        let provider_views = providers::build_provider_views(
            &settings_val,
            settings_store.credential_statuses(),
            cred_error.is_some(),
            settings_store.servers(),
        );
        let providers_attention = providers::needs_attention(&provider_views, &settings_val, search_status.as_ref());

        let nav_width = if f32::from(window.viewport_size().width) < 700.0 { 156.0 } else { 216.0 };

        let mut layer = div()
            .id("customize-layer")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(r(24.))
            .focus_trap("customize-trap", &self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .id("customize-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(t.c.veil)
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
            let mut nav = div()
                .flex_none()
                .w(r(nav_width))
                .h_full()
                .flex()
                .flex_col()
                .gap(r(2.))
                .pt(r(20.))
                .px(r(10.))
                .pb(r(14.))
                .bg(t.c.shelf)
                .rounded_tl(r(14.))
                .rounded_bl(r(14.))
                .border_r_1()
                .border_color(t.c.rule);

            for item in NAV {
                let is_active = item.page == page;
                let id = TestId::CustomizeNav(item.page.as_str().into()).element_id();
                let (hov, on_hov) = ui::hover(&id, window, cx);
                let bg = ui::color(
                    (id.clone(), "bg"),
                    if is_active || hov { t.c.riddle_wash } else { with_alpha(t.c.riddle_wash, 0.0) },
                    tokens::UI,
                    window,
                    cx,
                );
                let fg = ui::color(
                    (id.clone(), "fg"),
                    if is_active || hov { t.c.ink } else { t.c.graphite },
                    tokens::UI,
                    window,
                    cx,
                );
                let ic_fg = ui::color(
                    (id.clone(), "ic"),
                    if is_active || hov { t.c.ink } else { t.c.faint },
                    tokens::UI,
                    window,
                    cx,
                );

                let target_page = item.page;
                let mut btn = div()
                    .test_id(TestId::CustomizeNav(item.page.as_str().into()))
                    .flex()
                    .items_center()
                    .gap(r(10.))
                    .h(r(34.))
                    .px(r(11.))
                    .rounded(r(8.))
                    .bg(bg)
                    .text_size(r(13.5))
                    .line_height(relative(1.3))
                    .text_color(fg)
                    .cursor(crate::cursors::hand())
                    .on_hover(on_hov)
                    .press(
                        &t,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.cancel_rebind(cx);
                            Models::cloned(cx).layers.update(cx, |l, cx| {
                                l.open(Layer::Modal(Modal::Customize(target_page)), window, cx);
                            });
                        }),
                    )
                    .child(icon_with_stroke(item.icon, r(15.), Stroke::W16).text_color(ic_fg))
                    .child(div().flex_1().child(item.label));

                if is_active {
                    btn = btn.font_weight(FontWeight::MEDIUM);
                }
                if item.gap_top {
                    btn = btn.mt(r(12.));
                }
                if item.push_bottom {
                    btn = btn.mt_auto();
                }
                if item.page == CustomizePage::Providers && providers_attention {
                    btn = btn.child(div().flex_none().size(r(6.)).rounded_full().bg(t.c.bulb));
                }
                nav = nav.child(btn);
            }

            if self.about_edit.is_none() && !self.about.read(cx).is_focused(window) {
                let stored = settings_val.about_you.clone();
                self.about.update(cx, |f, cx| f.set_text(&stored, cx));
            }
            let current_title = NAV.iter().find(|n| n.page == page).map(|n| n.title).unwrap_or("General");
            let follow = FollowTracker { target: self.follow_id.clone(), bounds: self.follow_bounds.clone() };
            if page == CustomizePage::Providers {
                self.providers_ui.sync_shown(&provider_views, cx.background_executor().now(), t.reduced_motion);
            }
            let page_body: AnyElement = match page {
                CustomizePage::General => general::render(&settings_val, &t, window, cx),
                CustomizePage::Appearance => appearance::render(&settings_val, &t, window, cx),
                CustomizePage::Keyboard => keyboard::render(
                    &settings_val,
                    self.rebinding,
                    self.rebind_error.as_ref(),
                    &follow,
                    &t,
                    window,
                    cx,
                ),
                CustomizePage::Providers => providers::render(
                    &settings_val,
                    &provider_views,
                    cred_error.as_deref(),
                    search_status.as_ref(),
                    search_error.as_deref(),
                    &self.providers_ui,
                    &self.picker_query,
                    &follow,
                    &t,
                    window,
                    cx,
                ),
                CustomizePage::Minds => {
                    let minds_list = models.library.read(cx).minds.clone();
                    minds::render(&minds_list, &t, window, cx)
                }
                CustomizePage::About => about::render(
                    &settings_val,
                    &self.about,
                    &t,
                    window,
                    cx,
                ),
                CustomizePage::Voice => {
                    let view = voice::VoiceView::read(models.voice.read(cx));
                    voice::render(
                        &settings_val,
                        &view,
                        self.providers_ui.open_picker,
                        &self.picker_query,
                        self.providers_ui.picker_index,
                        &self.providers_ui.picker_scroll,
                        &t,
                        window,
                        cx,
                    )
                }
                CustomizePage::Help => {
                    let keymap = models.keymap.read(cx);
                    help::render(keymap, &t)
                }
            };

            let (_, rise) = crate::motion::on_switch("customize-page", page.as_str(), Enter::Rise { y: 4.0, scale: 1.0, ms: 180 }, window, cx);
            let page_body = div().child(page_body).visual("customize-page-visual", rise).into_any_element();

            let close_btn = ui::close_button(
                "customize-close",
                Some(Box::new(|_, window, cx| {
                    Models::cloned(cx).layers.update(cx, |l, cx| {
                        l.close(|layer| matches!(layer, Layer::Modal(Modal::Customize(_))), window, cx);
                    });
                })),
                window,
                cx,
            );

            let main_col = div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .bg(t.c.paper)
                .rounded_tr(r(14.))
                .rounded_br(r(14.))
                .child(
                    div()
                        .flex_none()
                        .pt(r(20.))
                        .pr(r(64.))
                        .pb(r(16.))
                        .pl(r(40.))
                        .border_b_1()
                        .border_color(t.c.rule)
                        .bg(t.c.paper)
                        .rounded_tr(r(14.))
                        .child(
                            div()
                                .text_size(r(19.))
                                .line_height(relative(1.3))
                                .font_weight(FontWeight::MEDIUM)
                                .letter_spacing(px(19.0 * -0.01))
                                .text_color(t.c.ink)
                                .child(current_title),
                        ),
                )
                .child(
                    div()
                        .id("customize-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .on_scroll(cx.listener(|this, _, _, cx| {
                            this.cancel_follow();
                            cx.stop_propagation();
                        }))
                        .pt(r(24.))
                        .px(r(40.))
                        .pb(r(40.))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if this.providers_ui.open_picker.take().is_some()
                                    || std::mem::take(&mut this.providers_ui.add_menu_open)
                                    || std::mem::take(&mut this.providers_ui.search_menu_open)
                                {
                                    cx.notify();
                                }
                            }),
                        )
                        .child(page_body),
                );

            let card = div()
                .test_id(TestId::CustomizeDialog)
                .relative()
                .w(r(860.))
                .max_w_full()
                .h(r(720.))
                .max_h_full()
                .overflow_hidden()
                .rounded(r(14.))
                .bg(t.c.paper)
                .shadow(ui::shadows(&t.shadow.lift))
                .text_size(r(14.))
                .line_height(relative(1.4))
                .text_color(t.c.ink)
                .flex()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.blur_fields(window, cx);
                        this.cancel_rebind(cx);
                    }),
                )
                .child(nav)
                .child(main_col)
                .child(div().absolute().top(r(18.)).right(r(20.)).child(close_btn));

            layer = layer.child(card.visual("customize-card-visual", v));
        }

        layer.into_any_element()
    }
}

fn base36(mut n: u64) -> String {
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(char::from_digit((n % 36) as u32, 36).unwrap_or('0'));
        n /= 36;
    }
    out.iter().rev().collect()
}

/// Whether a provider of this kind is reached at an address rather than by running a command.
pub fn new_needs_address(kind: ProviderKind) -> bool {
    matches!(
        kind,
        ProviderKind::OpenAi | ProviderKind::Anthropic | ProviderKind::Gemini | ProviderKind::Ollama | ProviderKind::Local
    )
}
