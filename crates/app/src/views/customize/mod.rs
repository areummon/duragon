//! Customize dialog (`src/lib/components/customize/CustomizeDialog.svelte`, spec 4.21).
//!
//! 8 pages: General, Appearance, Keyboard, Providers, Minds, About you, Voice, Help.
pub mod about;
pub mod appearance;
pub mod controls;
pub mod general;
pub mod help;
pub mod keyboard;
pub mod minds;
pub mod providers;
pub mod voice;

use std::time::Duration;

use gpui_kit::*;

use crate::motion::{presence, tokens, Enter, VisualExt};
use crate::state::keymap::{is_modifier_only_key, AppAction, Chord};
use crate::state::{CustomizePage, Layer, LayersEvent, Modal, Models};
use crate::theme::{theme, with_alpha, ThemeState};
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};
use crate::verify::test_id::{TestId, TestIdExt};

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

pub struct CustomizeDialog {
    focus: FocusHandle,
    scroll: ScrollHandle,
    last_page: Option<CustomizePage>,
    /// Active Keyboard rebinding state.
    rebinding: Option<AppAction>,
    rebind_error: Option<(AppAction, String)>,
    /// About You draft & debounce timer.
    about_draft: Option<String>,
    about_focused: bool,
    about_save_task: Option<Task<()>>,
    /// Providers sub-UI state (open model/thinking picker, expanded rows, key drafts).
    pub providers_ui: ProvidersUiState,
}

impl CustomizeDialog {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        let focus = cx.focus_handle();

        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.settings, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.library, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.keymap, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.voice, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();

        cx.subscribe_in(&models.layers, window, |this, _, event, window, cx| match event {
            LayersEvent::Opened(Layer::Modal(Modal::Customize(page))) => {
                if *page == CustomizePage::Providers {
                    Models::cloned(cx).settings.update(cx, |s, cx| {
                        s.refresh_credentials(cx);
                        s.refresh_search_status(cx);
                    });
                }
                window.focus(&this.focus, cx);
                cx.notify();
            }
            LayersEvent::Closed(Layer::Modal(Modal::Customize(_))) => {
                this.flush_about(cx);
                this.cancel_rebind(cx);
                this.providers_ui.open_picker = None;
                this.providers_ui.add_menu_open = false;
                this.providers_ui.search_menu_open = false;
                this.providers_ui.active_key_provider = None;
                this.about_focused = false;
            }
            _ => {}
        })
        .detach();

        Self {
            focus,
            scroll: ScrollHandle::new(),
            last_page: None,
            rebinding: None,
            rebind_error: None,
            about_draft: None,
            about_focused: false,
            about_save_task: None,
            providers_ui: ProvidersUiState::default(),
        }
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
        self.about_focused = false;
        self.providers_ui.active_key_provider = None;
        Models::cloned(cx).keymap.update(cx, |k, _| k.set_capturing(true));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn cancel_rebind(&mut self, cx: &mut Context<Self>) {
        if self.rebinding.take().is_some() || self.rebind_error.take().is_some() {
            Models::cloned(cx).keymap.update(cx, |k, _| k.set_capturing(false));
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
        self.providers_ui.open_picker = Some(OpenJobPicker::Model(job));
        self.providers_ui.model_query.clear();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn toggle_job_picker(&mut self, picker: OpenJobPicker, window: &mut Window, cx: &mut Context<Self>) {
        if self.providers_ui.open_picker == Some(picker) {
            self.providers_ui.open_picker = None;
        } else {
            self.providers_ui.open_picker = Some(picker);
            self.providers_ui.model_query.clear();
            window.focus(&self.focus, cx);
        }
        self.providers_ui.add_menu_open = false;
        self.providers_ui.search_menu_open = false;
        cx.notify();
    }

    pub fn focus_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.about_focused = true;
        self.providers_ui.active_key_provider = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn focus_provider_key(&mut self, provider_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.providers_ui.active_key_provider = Some(provider_id);
        self.about_focused = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn flush_about(&mut self, cx: &mut Context<Self>) {
        self.about_save_task = None;
        if let Some(text) = self.about_draft.take() {
            Models::cloned(cx)
                .settings
                .update(cx, |s, cx| s.update(move |v| v.about_you = text, cx));
        }
    }

    fn schedule_about_save(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.about_draft.clone() else {
            return;
        };
        self.about_save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let _ = this.update(cx, |d, cx| {
                if d.about_draft.as_deref() == Some(text.as_str()) {
                    d.about_draft = None;
                    Models::cloned(cx)
                        .settings
                        .update(cx, |s, cx| s.update(move |v| v.about_you = text, cx));
                }
            });
        }));
    }

    /// Bubble-phase Escape hook called by `Workspace::handle_escape`.
    pub fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.rebinding.is_some() {
            self.cancel_rebind(cx);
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

    fn on_key_down(&mut self, e: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        // 1. Live keyboard shortcut rebinding takes priority.
        if let Some(target) = self.rebinding {
            cx.stop_propagation();
            if k.key.eq_ignore_ascii_case("escape") {
                self.cancel_rebind(cx);
                return;
            }
            if is_modifier_only_key(&k.key) {
                return;
            }
            let chord = Chord::from_keystroke(k);
            let res = Models::cloned(cx)
                .keymap
                .update(cx, |km, cx| km.set_override(target, chord, cx));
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
            return;
        }

        // 2. Typing into ModelPicker search input.
        if matches!(self.providers_ui.open_picker, Some(OpenJobPicker::Model(_))) {
            if k.modifiers.control || k.modifiers.platform || k.modifiers.alt {
                return;
            }
            match k.key.as_str() {
                "backspace" => {
                    if self.providers_ui.model_query.pop().is_some() {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
                "space" => {
                    self.providers_ui.model_query.push(' ');
                    cx.stop_propagation();
                    cx.notify();
                }
                _ => {
                    if let Some(ch) = &k.key_char {
                        if !ch.is_empty() && !ch.chars().all(|c| c.is_control()) {
                            self.providers_ui.model_query.push_str(ch);
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }
                }
            }
            return;
        }

        // 3. Typing into an expanded provider API key input.
        if let Some(pid) = self.providers_ui.active_key_provider.clone() {
            if k.modifiers.control || k.modifiers.platform || k.modifiers.alt {
                return;
            }
            match k.key.as_str() {
                "backspace" => {
                    if let Some(buf) = self.providers_ui.api_key_drafts.get_mut(&pid) {
                        buf.pop();
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
                "enter" | "return" => {
                    if let Some(key) = self.providers_ui.api_key_drafts.remove(&pid) {
                        if !key.trim().is_empty() {
                            Models::cloned(cx)
                                .settings
                                .update(cx, |st, cx| st.set_provider_key(pid, key, cx));
                        }
                    }
                    cx.stop_propagation();
                    cx.notify();
                }
                _ => {
                    if let Some(ch) = &k.key_char {
                        if !ch.is_empty() && !ch.chars().all(|c| c.is_control()) {
                            self.providers_ui.api_key_drafts.entry(pid).or_default().push_str(ch);
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }
                }
            }
            return;
        }

        // 4. Typing into About You textarea.
        if self.about_focused {
            if k.modifiers.control || k.modifiers.platform || k.modifiers.alt {
                return;
            }
            let current = self
                .about_draft
                .clone()
                .unwrap_or_else(|| Models::get(cx).settings.read(cx).value().about_you.clone());
            let mut next = current;
            let mut changed = false;
            match k.key.as_str() {
                "backspace" => {
                    changed = next.pop().is_some();
                }
                "enter" | "return" => {
                    if next.chars().count() < about::ABOUT_LIMIT {
                        next.push('\n');
                        changed = true;
                    }
                }
                "space" => {
                    if next.chars().count() < about::ABOUT_LIMIT {
                        next.push(' ');
                        changed = true;
                    }
                }
                _ => {
                    if let Some(ch) = &k.key_char {
                        if !ch.is_empty() && !ch.chars().all(|c| c.is_control()) {
                            for c in ch.chars() {
                                if next.chars().count() >= about::ABOUT_LIMIT {
                                    break;
                                }
                                next.push(c);
                                changed = true;
                            }
                        }
                    }
                }
            }
            if changed {
                self.about_draft = Some(next);
                self.schedule_about_save(cx);
                cx.stop_propagation();
                cx.notify();
            }
        }
    }
}

impl Render for CustomizeDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            return div().into_any_element();
        };
        let card_v = presence("customize-card", open, Enter::Pop { from: 0.98, ms: 200 }, window, cx);
        let page = active_page.or(self.last_page).unwrap_or(CustomizePage::General);
        if self.last_page != Some(page) {
            if self.last_page == Some(CustomizePage::About) {
                self.flush_about(cx);
            }
            self.last_page = Some(page);
            self.scroll.set_offset(point(px(0.), px(0.)));
            self.providers_ui.open_picker = None;
            self.providers_ui.add_menu_open = false;
            self.providers_ui.search_menu_open = false;
        }

        let t = theme(cx);
        let settings_store = models.settings.read(cx);
        let settings_val = settings_store.value().clone();
        let cred_statuses = settings_store.credential_statuses().to_vec();
        let cred_error = settings_store.credential_error().map(String::from);
        let search_status = settings_store.search_status().cloned();
        let search_error = settings_store.search_error().map(String::from);
        let servers = settings_store.servers().clone();
        let providers_attention = providers::needs_attention(
            &settings_val,
            &cred_statuses,
            cred_error.is_some(),
            &servers,
            search_status.as_ref(),
        );

        let nav_width = if f32::from(window.viewport_size().width) < 700.0 { 156.0 } else { 216.0 };

        let mut layer = div()
            .id("customize-layer")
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
                    .on_mouse_down(
                        MouseButton::Left,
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

            let current_title = NAV.iter().find(|n| n.page == page).map(|n| n.title).unwrap_or("General");
            let page_body: AnyElement = match page {
                CustomizePage::General => general::render(&settings_val, &t, window, cx),
                CustomizePage::Appearance => appearance::render(&settings_val, &t, window, cx),
                CustomizePage::Keyboard => keyboard::render(
                    &settings_val,
                    self.rebinding,
                    self.rebind_error.as_ref(),
                    &t,
                    window,
                    cx,
                ),
                CustomizePage::Providers => providers::render(
                    &settings_val,
                    &cred_statuses,
                    cred_error.as_deref(),
                    search_status.as_ref(),
                    search_error.as_deref(),
                    &servers,
                    &self.providers_ui,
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
                    self.about_draft.as_deref(),
                    self.about_focused,
                    &t,
                    window,
                    cx,
                ),
                CustomizePage::Voice => {
                    let voice_status = models.voice.read(cx).status.clone();
                    voice::render(&settings_val, voice_status.as_ref(), &t, window, cx)
                }
                CustomizePage::Help => {
                    let keymap = models.keymap.read(cx);
                    help::render(keymap, &t)
                }
            };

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
                        .on_scroll(|_, _, cx| cx.stop_propagation())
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
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(nav)
                .child(main_col)
                .child(div().absolute().top(r(18.)).right(r(20.)).child(close_btn));

            layer = layer.child(card.visual("customize-card-visual", v));
        }

        layer.into_any_element()
    }
}
