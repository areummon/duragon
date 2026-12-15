//! Note header row (`src/lib/components/NoteHeaderRow.svelte`, spec 4.8).
//!
//! Renders Mind picker, Tell <mind>, Reading mode picker, Voice & Web toggles, History button, and
//! Export menu. Becomes a centered sticky pill when the page is scrolled (`layout.scrolled`).
use duragon_core::model::{NoteMetaPatch, ReadingMode, Riddler};
use gpui_kit::*;

use crate::effects::blot::blot;
use crate::motion::{self, tokens};
use crate::state::{CustomizePage, ExportFormat, Layer, MindTarget, Modal, Models};
use crate::theme::{theme, Theme, ThemeState};
use crate::ui::{self, icon_with_stroke, r, Icon, KeyStop, Stroke};
use crate::verify::test_id::{TestId, TestIdExt};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HeaderMenu {
    Mind,
    Mode,
    Export,
}

pub struct NoteHeaderRow {
    open_menu: Option<HeaderMenu>,
    reflow: motion::Reflow,
}

struct ItemBtnSpec {
    test_id: TestId,
    expanded: bool,
    icon_only: bool,
    gap_px: f32,
}

impl NoteHeaderRow {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.library, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layout, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.settings, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        Self { open_menu: None, reflow: motion::Reflow::default() }
    }

    pub fn open_menu(&self) -> Option<HeaderMenu> {
        self.open_menu
    }

    pub fn set_menu(&mut self, menu: Option<HeaderMenu>, cx: &mut Context<Self>) {
        if self.open_menu != menu {
            self.open_menu = menu;
            cx.notify();
        }
    }

    pub fn toggle_menu(&mut self, menu: HeaderMenu, cx: &mut Context<Self>) {
        self.open_menu = if self.open_menu == Some(menu) { None } else { Some(menu) };
        cx.notify();
    }

    /// What Tab does to an open menu.
    fn tab_close(&self, cx: &mut Context<Self>) -> ui::CloseFn {
        let me = cx.entity().downgrade();
        std::rc::Rc::new(move |_, cx| {
            let _ = me.update(cx, |this, cx| this.close_menu(cx));
        })
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.open_menu.take().is_some() {
            cx.notify();
            return true;
        }
        false
    }

    fn render_item_button(
        &self,
        spec: ItemBtnSpec,
        children: Vec<AnyElement>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        t: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = spec.test_id.element_id();
        let (hovered, on_hover) = ui::hover(&id, window, cx);
        let active = hovered || spec.expanded;
        let bg = ui::color(
            (id.clone(), "bg"),
            if active { t.c.shelf } else { crate::theme::with_alpha(t.c.shelf, 0.0) },
            tokens::UI,
            window,
            cx,
        );
        let fg = ui::color((id, "fg"), if active { t.c.ink } else { t.c.graphite }, tokens::UI, window, cx);

        let mut btn = div()
            .test_id(spec.test_id)
            .flex()
            .flex_none()
            .items_center()
            .h(px(30.))
            .rounded(px(6.))
            .bg(bg)
            .font_family(t.font.serif)
            .text_size(px(14.))
            .line_height(relative(1.0))
            .text_color(fg)
            .cursor(crate::cursors::hand())
            .on_hover(on_hover)
            .press(
                t,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    on_click(this, window, cx);
                }),
            );

        btn = if spec.icon_only {
            btn.w(px(28.)).justify_center()
        } else {
            btn.px(px(5.)).gap(px(spec.gap_px))
        };

        btn.children(children)
    }

    fn render_mind_option(
        &self,
        riddler: &Riddler,
        selected: bool,
        t: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let rid = riddler.id.clone();
        let id = ElementId::Name(format!("header-mind-opt-{rid}").into());
        let (hovered, on_hover) = ui::hover(&id, window, cx);
        let bg = ui::color(
            (id.clone(), "bg"),
            if hovered { t.c.shelf } else { crate::theme::with_alpha(t.c.shelf, 0.0) },
            tokens::UI_FAST,
            window,
            cx,
        );
        let mut row = div()
            .id(id)
            .flex()
            .items_start()
            .gap(r(12.))
            .w_full()
            .px(r(10.))
            .py(r(8.))
            .rounded(r(7.))
            .bg(bg)
            .cursor(crate::cursors::hand())
            .on_hover(on_hover)
            .press_item(
                t,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.open_menu = None;
                    let patch = NoteMetaPatch { riddler_id: Some(rid.clone()), ..Default::default() };
                    Models::cloned(cx).session.update(cx, |s, cx| s.update_meta(patch, cx));
                    cx.notify();
                }),
            )
            .child(div().mt(r(2.)).child(blot("duragon", r(15.), t.c.riddle)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(r(3.))
                    .child(div().text_size(r(14.)).line_height(relative(1.3)).text_color(t.c.ink).child(riddler.name.clone()))
                    .child(
                        div()
                            .text_size(r(12.5))
                            .line_height(relative(1.4))
                            .text_color(t.c.faint)
                            .child(riddler.description.clone()),
                    ),
            );

        if selected {
            row = row.child(div().mt(r(2.)).child(icon_with_stroke(Icon::Check, r(15.), Stroke::W16).text_color(t.c.graphite)));
        }
        row
    }

    fn render_mind_popover(
        &self,
        current_id: &str,
        t: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.open_menu == Some(HeaderMenu::Mind);
        if !ui::rising_live("header-mind-popover", open, window, cx) {
            return None;
        }
        let riddlers = Models::get(cx).library.read(cx).minds.clone();
        let builtins: Vec<&Riddler> = riddlers.iter().filter(|r| r.builtin).collect();
        let custom: Vec<&Riddler> = riddlers.iter().filter(|r| !r.builtin).collect();
        let vh = f32::from(window.viewport_size().height);
        let list_max_h = (vh - 180.0).clamp(120.0, 340.0);

        let mut list = div()
            .id("header-mind-list")
            .max_h(px(list_max_h))
            .overflow_y_scroll()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col();
        for r in builtins {
            list = list.child(self.render_mind_option(r, r.id == current_id, t, window, cx));
        }
        if !custom.is_empty() {
            list = list.child(
                div()
                    .pt(r(8.))
                    .px(r(10.))
                    .pb(r(4.))
                    .text_size(r(12.))
                    .line_height(relative(1.3))
                    .text_color(t.c.faint)
                    .child("Yours"),
            );
            for r in custom {
                list = list.child(self.render_mind_option(r, r.id == current_id, t, window, cx));
            }
        }
        let mut content = div().w(r(280.)).flex().flex_col().child(list);

        let new_id = ElementId::Name("header-mind-new".into());
        let (new_hov, on_new_hov) = ui::hover(&new_id, window, cx);
        let new_bg = ui::color(
            "header-mind-new-bg",
            if new_hov { t.c.shelf } else { crate::theme::with_alpha(t.c.shelf, 0.0) },
            tokens::UI_FAST,
            window,
            cx,
        );
        let new_fg = ui::color("header-mind-new-fg", if new_hov { t.c.ink } else { t.c.graphite }, tokens::UI_FAST, window, cx);
        let new_btn = div()
            .id(new_id)
            .flex()
            .items_center()
            .gap(r(6.))
            .h(r(32.))
            .px(r(8.))
            .rounded(r(8.))
            .bg(new_bg)
            .text_size(r(13.))
            .text_color(new_fg)
            .cursor(crate::cursors::hand())
            .on_hover(on_new_hov)
            .press_item(
                t,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_menu = None;
                    Models::cloned(cx)
                        .layers
                        .update(cx, |l, cx| l.open(Layer::Modal(Modal::Mind(MindTarget::New { assign: true })), window, cx));
                    cx.notify();
                }),
            )
            .child(icon_with_stroke(Icon::Plus, r(14.), Stroke::W15).text_color(new_fg))
            .child("New Mind");

        let mgr_id = ElementId::Name("header-mind-manage".into());
        let (mgr_hov, on_mgr_hov) = ui::hover(&mgr_id, window, cx);
        let mgr_bg = ui::color(
            "header-mind-manage-bg",
            if mgr_hov { t.c.shelf } else { crate::theme::with_alpha(t.c.shelf, 0.0) },
            tokens::UI_FAST,
            window,
            cx,
        );
        let mgr_fg = ui::color("header-mind-manage-fg", if mgr_hov { t.c.ink } else { t.c.faint }, tokens::UI_FAST, window, cx);
        let manage_btn = div()
            .id(mgr_id)
            .ml_auto()
            .flex()
            .items_center()
            .h(r(32.))
            .px(r(8.))
            .rounded(r(8.))
            .bg(mgr_bg)
            .text_size(r(13.))
            .text_color(mgr_fg)
            .cursor(crate::cursors::hand())
            .on_hover(on_mgr_hov)
            .press_item(
                t,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_menu = None;
                    Models::cloned(cx)
                        .layers
                        .update(cx, |l, cx| l.open(Layer::Modal(Modal::Customize(CustomizePage::Minds)), window, cx));
                    cx.notify();
                }),
            )
            .child("Manage");

        content = content.child(
            div()
                .flex()
                .items_center()
                .gap(r(4.))
                .mt(r(4.))
                .pt(r(6.))
                .px(r(4.))
                .border_t_1()
                .border_color(t.c.rule)
                .child(new_btn)
                .child(manage_btn),
        );

        let pop = ui::popover("header-mind-popover", open, ui::Origin::TopLeft, content, self.tab_close(cx), window, cx)?;
        Some(deferred(div().absolute().left_0().top(px(36.)).child(pop)).with_priority(30).into_any_element())
    }

    fn render_mode_popover(&self, current: ReadingMode, t: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.open_menu == Some(HeaderMenu::Mode);
        if !ui::rising_live("header-mode-popover", open, window, cx) {
            return None;
        }
        let modes = [
            (
                ReadingMode::Thinks,
                "Thinks with you",
                "Reads along and speaks up when something’s worth a second look.",
            ),
            (
                ReadingMode::Asks,
                "When you ask",
                "Quiet until you ask: say its name, select words, or open the chat.",
            ),
        ];

        let mut content = div().w(r(290.)).flex().flex_col();
        for (mode, label, desc) in modes {
            let selected = mode == current;
            let id = ElementId::Name(format!("header-mode-opt-{}", mode.as_str()).into());
            let (hovered, on_hover) = ui::hover(&id, window, cx);
            let bg = ui::color(
                (id.clone(), "bg"),
                if hovered { t.c.shelf } else { crate::theme::with_alpha(t.c.shelf, 0.0) },
                tokens::UI_FAST,
                window,
                cx,
            );
            let ic = match mode {
                ReadingMode::Thinks => {
                    let color = if selected { t.c.bulb } else { t.c.graphite };
                    icon_with_stroke(Icon::Lightbulb, r(15.), Stroke::W15).text_color(color)
                }
                ReadingMode::Asks => icon_with_stroke(Icon::MessageCircle, r(15.), Stroke::W15).text_color(t.c.graphite),
            };
            let mut row = div()
                .id(id)
                .flex()
                .items_start()
                .gap(r(12.))
                .w_full()
                .px(r(10.))
                .py(r(8.))
                .rounded(r(7.))
                .bg(bg)
                .cursor(crate::cursors::hand())
                .on_hover(on_hover)
                .press_item(
                    t,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.open_menu = None;
                        let patch = NoteMetaPatch { mode: Some(mode), ..Default::default() };
                        Models::cloned(cx).session.update(cx, |s, cx| s.update_meta(patch, cx));
                        cx.notify();
                    }),
                )
                .child(div().mt(r(2.)).child(ic))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(r(3.))
                        .child(div().text_size(r(14.)).line_height(relative(1.3)).text_color(t.c.ink).child(label))
                        .child(div().text_size(r(12.5)).line_height(relative(1.4)).text_color(t.c.faint).child(desc)),
                );
            if selected {
                row = row.child(div().mt(r(2.)).child(icon_with_stroke(Icon::Check, r(15.), Stroke::W16).text_color(t.c.graphite)));
            }
            content = content.child(row);
        }

        let pop = ui::popover("header-mode-popover", open, ui::Origin::TopLeft, content, self.tab_close(cx), window, cx)?;
        Some(deferred(div().absolute().left_0().top(px(36.)).child(pop)).with_priority(30).into_any_element())
    }

    fn render_export_popover(&self, t: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.open_menu == Some(HeaderMenu::Export);
        if !ui::rising_live("header-export-popover", open, window, cx) {
            return None;
        }
        let entries = [
            ("header-export-md", "Markdown", ExportFormat::Markdown),
            ("header-export-docx", "Word", ExportFormat::Docx),
            ("header-export-pdf", "PDF", ExportFormat::Pdf),
        ];

        let mut content = div().w(r(142.)).flex().flex_col();
        for (raw_id, label, fmt) in entries {
            let id = ElementId::Name(raw_id.into());
            let (hovered, on_hover) = ui::hover(&id, window, cx);
            let bg = ui::color(
                (id.clone(), "bg"),
                if hovered { t.c.shelf } else { crate::theme::with_alpha(t.c.shelf, 0.0) },
                tokens::UI_FAST,
                window,
                cx,
            );
            content = content.child(
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .w_full()
                    .min_h(r(32.))
                    .px(r(10.))
                    .py(r(6.))
                    .rounded(r(7.))
                    .bg(bg)
                    .text_size(r(14.))
                    .line_height(relative(1.3))
                    .text_color(t.c.ink)
                    .cursor(crate::cursors::hand())
                    .on_hover(on_hover)
                    .press_item(
                        t,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_menu = None;
                            Models::cloned(cx).session.update(cx, |s, cx| s.export_note(fmt, cx));
                            cx.notify();
                        }),
                    )
                    .child(label),
            );
        }

        let keys = ui::menu_keys(&"header-export-menu".into(), open, self.tab_close(cx), window, cx);
        let card = keys
            .wrap(div().id("header-export-card"))
            .bg(t.c.paper)
            .border(t.size.border_thickness)
            .border_color(t.c.rule)
            .shadow(ui::shadows(&t.shadow.lift))
            .w(r(150.))
            .overflow_hidden()
            .p(r(4.))
            .rounded(r(8.))
            .font_family(t.font.serif)
            .text_size(r(14.))
            .line_height(relative(1.3))
            .text_color(t.c.ink)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(content);
        let pop = ui::rising("header-export-popover", open, ui::Rising::popover(ui::Origin::TopRight), card, window, cx)?;
        Some(deferred(div().absolute().right_0().top(px(36.)).child(pop)).with_priority(30).into_any_element())
    }
}

impl Render for NoteHeaderRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let models = Models::get(cx).clone();
        let Some(scope) = models.session.read(cx).scope().cloned() else {
            return div().into_any_element();
        };
        let (riddler_id, brief_empty, mode, voice_on, web_on) = {
            let n = &scope.note.read(cx).note;
            (n.riddler_id.clone(), n.brief.trim().is_empty(), n.mode, n.voice_on, n.web_on)
        };
        let mind_name = models
            .library
            .read(cx)
            .minds
            .iter()
            .find(|r| r.id == riddler_id)
            .map(|r| r.name.clone())
            .unwrap_or_else(|| "Duragon".to_string());
        let scrolled = models.layout.read(cx).scrolled;
        let settings = models.settings.read(cx).value().clone();
        let page_w = models.layout.read(cx).rendered_page_width(&settings);
        let tell_open = models.layers.read(cx).is_open(&Layer::TellCard);
        let history_open = models.layers.read(cx).has(|l| matches!(l, Layer::Modal(Modal::History)));
        let t = theme(cx);

        // 1. Mind picker slot
        let mind_btn = self.render_item_button(
            ItemBtnSpec { test_id: TestId::HeaderMind, expanded: self.open_menu == Some(HeaderMenu::Mind), icon_only: false, gap_px: 6.0 },
            vec![
                blot("duragon", r(15.), t.c.riddle).into_any_element(),
                div().whitespace_nowrap().child(mind_name.clone()).into_any_element(),
                div()
                    .ml(px(-1.))
                    .child(icon_with_stroke(Icon::ChevronDown, r(13.), Stroke::W16).text_color(t.c.faint))
                    .into_any_element(),
            ],
            |this, _, cx| this.toggle_menu(HeaderMenu::Mind, cx),
            &t,
            window,
            cx,
        );
        let mut mind_slot = div().relative().child(mind_btn);
        if let Some(pop) = self.render_mind_popover(&riddler_id, &t, window, cx) {
            mind_slot = mind_slot.child(pop);
        }

        // 2. Tell <mind> (hidden when brief is present)
        let tell_el = if brief_empty {
            Some(self.render_item_button(
                ItemBtnSpec { test_id: TestId::HeaderTell, expanded: tell_open, icon_only: false, gap_px: 6.0 },
                vec![
                    icon_with_stroke(Icon::Pencil, r(15.), Stroke::W15).text_color(t.c.graphite).into_any_element(),
                    div().whitespace_nowrap().child(format!("Tell {mind_name}")).into_any_element(),
                ],
                |this, window, cx| {
                    this.open_menu = None;
                    let layers = Models::cloned(cx).layers;
                    let open = layers.read(cx).is_open(&Layer::TellCard);
                    layers.update(cx, |l, cx| {
                        if open {
                            l.close(|layer| matches!(layer, Layer::TellCard), window, cx);
                        } else {
                            l.open(Layer::TellCard, window, cx);
                        }
                    });
                    cx.notify();
                },
                &t,
                window,
                cx,
            ))
        } else {
            None
        };

        // 3. Reading mode picker slot
        let (mode_icon, mode_label) = match mode {
            ReadingMode::Thinks => (
                icon_with_stroke(Icon::Lightbulb, r(15.), Stroke::W15).text_color(t.c.bulb),
                "Thinks with you",
            ),
            ReadingMode::Asks => (
                icon_with_stroke(Icon::MessageCircle, r(15.), Stroke::W15).text_color(t.c.graphite),
                "When you ask",
            ),
        };
        let mode_btn = self.render_item_button(
            ItemBtnSpec { test_id: TestId::HeaderMode, expanded: self.open_menu == Some(HeaderMenu::Mode), icon_only: false, gap_px: 6.0 },
            vec![
                mode_icon.into_any_element(),
                div().whitespace_nowrap().child(mode_label).into_any_element(),
                div()
                    .ml(px(-1.))
                    .child(icon_with_stroke(Icon::ChevronDown, r(13.), Stroke::W16).text_color(t.c.faint))
                    .into_any_element(),
            ],
            |this, _, cx| this.toggle_menu(HeaderMenu::Mode, cx),
            &t,
            window,
            cx,
        );
        let mut mode_slot = div().relative().child(mode_btn);
        if let Some(pop) = self.render_mode_popover(mode, &t, window, cx) {
            mode_slot = mode_slot.child(pop);
        }

        // 4. Voice switch
        let voice_btn = self.render_item_button(
            ItemBtnSpec { test_id: TestId::HeaderVoice, expanded: false, icon_only: false, gap_px: 5.0 },
            vec![
                icon_with_stroke(Icon::Volume2, r(14.), Stroke::W15).text_color(t.c.graphite).into_any_element(),
                div().whitespace_nowrap().child("Voice").into_any_element(),
                div().ml(px(1.)).child(ui::toggle("header-voice-toggle", voice_on, window, cx)).into_any_element(),
            ],
            move |_, _, cx| {
                let patch = NoteMetaPatch { voice_on: Some(!voice_on), ..Default::default() };
                Models::cloned(cx).session.update(cx, |s, cx| s.update_meta(patch, cx));
            },
            &t,
            window,
            cx,
        );

        // 5. Web switch
        let web_btn = self.render_item_button(
            ItemBtnSpec { test_id: TestId::HeaderWeb, expanded: false, icon_only: false, gap_px: 5.0 },
            vec![
                icon_with_stroke(Icon::Globe, r(14.), Stroke::W15).text_color(t.c.graphite).into_any_element(),
                div().whitespace_nowrap().child("Web").into_any_element(),
                div().ml(px(1.)).child(ui::toggle("header-web-toggle", web_on, window, cx)).into_any_element(),
            ],
            move |_, _, cx| {
                let patch = NoteMetaPatch { web_on: Some(!web_on), ..Default::default() };
                Models::cloned(cx).session.update(cx, |s, cx| s.update_meta(patch, cx));
            },
            &t,
            window,
            cx,
        );

        // 6. Right-aligned .end group: History + Export
        let history_btn = self.render_item_button(
            ItemBtnSpec { test_id: TestId::HeaderHistory, expanded: history_open, icon_only: true, gap_px: 0.0 },
            vec![icon_with_stroke(Icon::History, r(15.), Stroke::W15).text_color(t.c.graphite).into_any_element()],
            |this, window, cx| {
                this.open_menu = None;
                Models::cloned(cx)
                    .layers
                    .update(cx, |l, cx| l.open(Layer::Modal(Modal::History), window, cx));
                cx.notify();
            },
            &t,
            window,
            cx,
        );

        let export_btn = self.render_item_button(
            ItemBtnSpec { test_id: TestId::HeaderExport, expanded: self.open_menu == Some(HeaderMenu::Export), icon_only: false, gap_px: 6.0 },
            vec![
                icon_with_stroke(Icon::Share, r(15.), Stroke::W15).text_color(t.c.graphite).into_any_element(),
                div().whitespace_nowrap().child("Export").into_any_element(),
            ],
            |this, _, cx| this.toggle_menu(HeaderMenu::Export, cx),
            &t,
            window,
            cx,
        );
        let mut export_slot = div().relative().child(export_btn);
        if let Some(pop) = self.render_export_popover(&t, window, cx) {
            export_slot = export_slot.child(pop);
        }

        let end_group = div().ml_auto().flex().items_center().gap(px(2.)).child(history_btn).child(export_slot);

        let border_col = ui::color(
            "header-pill-border",
            if scrolled { t.c.rule } else { crate::theme::with_alpha(t.c.rule, 0.0) },
            tokens::PILL,
            window,
            cx,
        );
        let bg_col = ui::color(
            "header-pill-bg",
            if scrolled { t.c.paper } else { crate::theme::with_alpha(t.c.paper, 0.0) },
            tokens::PILL,
            window,
            cx,
        );

        let vw = f32::from(window.viewport_size().width);
        let mut row = div()
            .test_id(TestId::HeaderRow)
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.))
            .min_h(px(30.))
            .border(t.size.border_thickness)
            .border_color(border_col)
            .bg(bg_col)
            .font_family(t.font.serif)
            .text_size(px(14.))
            .line_height(relative(1.0))
            .text_color(t.c.graphite)
            .child(self.reflow.item("header-reflow-mind", false, mind_slot));

        if let Some(tell) = tell_el {
            row = row.child(self.reflow.item("header-reflow-tell", false, tell));
        }

        row = row
            .child(self.reflow.item("header-reflow-mode", false, mode_slot))
            .child(self.reflow.item("header-reflow-voice", false, voice_btn))
            .child(self.reflow.item("header-reflow-web", false, web_btn))
            .child(self.reflow.item("header-reflow-end", true, end_group));

        if scrolled {
            let pill_w = (page_w + 36.0).min((vw - 32.0).max(280.0));
            row = row.px(px(10.)).rounded(px(18.)).w(px(pill_w));
        } else {
            row = row.mx(px(-6.)).rounded_full();
        }

        self.reflow.row(row).into_any_element()
    }
}
