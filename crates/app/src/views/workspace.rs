//! The root app shell.
//!
//! Composes Page, Vim pill placeholder, "Hold Alt to speak" hint placeholder, Sidebar, TopBar,
//! modals (Palette, Trash, History, Customize, MindDialog), page-width drag cursor cover,
//! Toast, and the G1 exact theme cross-fade overlay in spec 4 Z-order.
use std::sync::Arc;

use gpui_kit::*;

use duragon_editor::vim::{Pending, VimMode};

use crate::editor::caret::{CaretLayer, PlaceholderLayer, PlaceholderOverlay};
use crate::editor::find_bar::{ActiveFindBar, FindBar};
use crate::editor::menus::render_inline_menu;
use crate::editor::toolbar::{ActiveToolbar, SelectionToolbar};
use crate::motion::{self, tokens};
use crate::state::{Layer, LayersEvent, Models, VoiceMode};
use crate::theme::{theme, ThemeState};
use crate::ui;
use crate::verify::test_id::{TestId, TestIdExt};

use super::chat::ChatPanel;
use super::customize::CustomizeDialog;
use super::drawing::DrawingDialog;
use super::history::HistoryDialog;
use super::listening_pill::ListeningPillView;
use super::mind_dialog::MindDialog;
use super::page::Page;
use super::palette::CommandPalette;
use super::sidebar::Sidebar;
use super::thread_dialog::ThreadDialog;
use super::top_bar::TopBar;
use super::trash::TrashDialog;

/// The frame before a light/dark switch, fading out over the new theme.
struct ThemeCrossFade {
    snapshot: Arc<RenderImage>,
    generation: u64,
}

impl Global for ThemeCrossFade {}

/// Pictures the frame the window still holds, the old theme, to fade out over the new one. Master keeps the fade under
/// reduced motion: the view transition is not in its reduced-motion rules.
fn start_theme_cross_fade(window: &mut Window, cx: &mut App) {
    if let Some(prev) = cx.try_global::<ThemeCrossFade>().is_some().then(|| cx.remove_global::<ThemeCrossFade>()) {
        let _ = window.drop_image(prev.snapshot);
    }
    if let Ok(snapshot) = window.snapshot_frame() {
        let generation = cx.global::<ThemeState>().generation();
        cx.set_global(ThemeCrossFade { snapshot, generation });
    }
}

/// A toast as it was shown, kept so it can leave after the next one replaces it.
#[derive(Clone)]
struct ToastSnap {
    seq: u64,
    text: String,
    action: Option<SharedString>,
}

pub struct Workspace {
    focus: FocusHandle,
    pub top_bar: Entity<TopBar>,
    pub sidebar: Entity<Sidebar>,
    pub page: Entity<Page>,
    pub find_bar: Entity<FindBar>,
    pub selection_toolbar: Entity<SelectionToolbar>,
    pub chat: Entity<ChatPanel>,
    pub palette: Entity<CommandPalette>,
    pub thread_dialog: Entity<ThreadDialog>,
    pub trash: Entity<TrashDialog>,
    pub history: Entity<HistoryDialog>,
    pub drawing_dialog: Entity<DrawingDialog>,
    pub customize: Entity<CustomizeDialog>,
    pub mind_dialog: Entity<MindDialog>,
    /// Last non-empty toast text & action so exit animations still show the leaving text.
    toast_trail: Vec<ToastSnap>,
    /// The listening pill is its own view so mic levels do not redraw the workspace.
    listening_pill: Entity<ListeningPillView>,
    /// Draws empty-block placeholders above the page so their fade-in does not repaint the note.
    placeholders: Entity<PlaceholderLayer>,
    /// Draws the note caret above the page, so a blink redraws only the caret.
    caret: Entity<CaretLayer>,
    /// Number of times `Workspace::render` has run (used by idle-frame tests).
    render_count: u64,
    /// What the latest close owes back, with the render count it was owed at.
    owed: Option<(u64, Option<FocusHandle>)>,
    /// Keeps `Workspace` subscribed to the active `NoteEditor` so `SelectionToolbar`, `FindBar`, and `VimPill` update.
    observed_editor: Option<(EntityId, Subscription)>,
}

impl Workspace {
    /// How many toasts are drawn right now: the current one and any still leaving.
    pub fn toasts_on_screen(&self) -> usize {
        self.toast_trail.len()
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);

        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.settings, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&models.layers, window, |this, _, event, window, cx| {
            if let LayersEvent::Closed(layer) = event {
                this.layer_closed(layer, window, cx);
            }
        })
        .detach();
        cx.on_focus_lost(window, |this, window, cx| this.restore_lost_focus(window, cx)).detach();
        cx.observe(&models.toasts, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layout, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.voice, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        cx.observe_window_activation(window, |_, window, cx| {
            let models = Models::cloned(cx);
            models.toasts.update(cx, |t, cx| t.set_window_active(window.is_window_active(), cx));
            if !window.is_window_active() {
                models.voice.update(cx, |v, cx| v.on_blur(window, cx));
            }
            // The note caret blinks only while the window is active, so re-render it on change.
            if let Some(editor) = models.session.read(cx).scope().and_then(|s| s.editor.clone()) {
                editor.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();

        let find_bar = cx.new(|cx| FindBar::new(window, cx));
        let selection_toolbar = cx.new(|cx| SelectionToolbar::new(window, cx));
        cx.set_global(ActiveFindBar(find_bar.downgrade()));
        cx.set_global(ActiveToolbar(selection_toolbar.downgrade()));

        Self {
            focus,
            top_bar: cx.new(TopBar::new),
            sidebar: cx.new(Sidebar::new),
            page: cx.new(|cx| Page::new(window, cx)),
            find_bar,
            selection_toolbar,
            chat: cx.new(|cx| ChatPanel::new(window, cx)),
            palette: cx.new(|cx| CommandPalette::new(window, cx)),
            thread_dialog: cx.new(ThreadDialog::new),
            trash: cx.new(|cx| TrashDialog::new(window, cx)),
            history: cx.new(|cx| HistoryDialog::new(window, cx)),
            drawing_dialog: cx.new(DrawingDialog::new),
            customize: cx.new(|cx| CustomizeDialog::new(window, cx)),
            mind_dialog: cx.new(|cx| MindDialog::new(window, cx)),
            toast_trail: Vec::new(),
            listening_pill: cx.new(ListeningPillView::new),
            placeholders: PlaceholderLayer::install(cx),
            caret: CaretLayer::install(cx),
            render_count: 0,
            owed: None,
            observed_editor: None,
        }
    }

    pub fn listening_pill_mounted(&self, cx: &App) -> bool {
        self.listening_pill.read(cx).mounted()
    }

    pub fn render_count(&self) -> u64 {
        self.render_count
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// The handle a layer's own surface tracks, for the layers that have one.
    fn layer_focus(&self, layer: &Layer, cx: &App) -> Option<FocusHandle> {
        use crate::state::Modal;
        match layer {
            Layer::Modal(Modal::Palette) => Some(self.palette.read(cx).focus_handle(cx)),
            Layer::Modal(Modal::Trash) => Some(self.trash.read(cx).focus_handle()),
            Layer::Modal(Modal::ThreadFull(_)) => Some(self.thread_dialog.read(cx).focus_handle()),
            Layer::Modal(Modal::Drawing(_)) => Some(self.drawing_dialog.read(cx).focus_handle()),
            Layer::Modal(Modal::History) => Some(self.history.read(cx).focus_handle()),
            Layer::Modal(Modal::Customize(_)) => Some(self.customize.read(cx).focus_handle()),
            Layer::Modal(Modal::Mind(_)) => Some(self.mind_dialog.read(cx).focus_handle()),
            Layer::Chat => Some(self.chat.read(cx).focus_handle()),
            Layer::FindBar => Some(self.find_bar.read(cx).focus_handle(cx)),
            _ => None,
        }
    }

    /// A layer left. Focus it held goes back at once, since a layer on its way out takes no keys, and a layer that
    /// unmounts takes its focus with it on the next draw, which `restore_lost_focus` then answers.
    fn layer_closed(&mut self, layer: &Layer, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(layer, Layer::Sidebar(_)) && !Models::get(cx).layers.read(cx).sidebar_open() {
            self.sidebar.update(cx, |s, cx| {
                if s.has_open_popover() {
                    s.close_popovers(window, cx);
                }
            });
        }
        if let Some(saved) = Models::cloned(cx).layers.update(cx, |l, _| l.take_owed_focus()) {
            self.owed = Some((self.render_count, saved));
        }
        let held = self.layer_focus(layer, cx).is_some_and(|h| h.contains_focused(window, cx));
        if held || window.focused(cx).is_none_or(|h| !window.is_focusable_now(&h)) {
            self.give_focus_back(window, cx);
        }
    }

    fn restore_lost_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.owed.as_ref().is_some_and(|(at, _)| self.render_count <= at + 1) {
            self.give_focus_back(window, cx);
        } else if window.focused(cx).is_none() {
            self.focus_fallback(None, window, cx);
        }
        self.owed = None;
    }

    /// To what had focus before the layer opened, else the top dialog, else the note, else the workspace root
    ///. Handles that are not drawn are skipped.
    fn give_focus_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, saved)) = self.owed.take() else {
            return;
        };
        self.focus_fallback(saved, window, cx);
    }

    fn focus_fallback(&mut self, saved: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) {
        let top_dialog = Models::get(cx).layers.read(cx).top_modal().map(|m| Layer::Modal(m.clone())).and_then(|l| self.layer_focus(&l, cx));
        let editor = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).map(|e| e.focus_handle(cx));
        let target = [saved, top_dialog, editor, Some(self.focus.clone())].into_iter().flatten().find(|h| window.is_focusable_now(h));
        if let Some(target) = target {
            window.focus(&target, cx);
        }
    }

    /// Bubble-phase Escape: stops hands-free/hold voice, then cancels active inline menus/toolbar/drag/popovers/confirmations/rebinding before popping `Layers`.
    pub fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let composing = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).is_some_and(|e| e.read(cx).is_composing());
        if composing {
            return false;
        }
        let stopped_voice = Models::cloned(cx).voice.update(cx, |v, cx| v.on_escape(window, cx));
        // The toolbar and inline menus sit below any modal, so a modal on top closes first.
        if Models::get(cx).layers.read(cx).top_modal().is_none() {
            if let Some(editor) = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()) {
                if editor.update(cx, |e, cx| e.dismiss_inline_menu(cx) || e.close_code_picker(cx)) {
                    return true;
                }
            }
            if self.selection_toolbar.update(cx, |tb, cx| tb.hide(window, cx)) {
                return true;
            }
        }
        if self.sidebar.update(cx, |sb, cx| sb.cancel_drag(cx)) {
            return true;
        }
        if self.sidebar.update(cx, |sb, cx| sb.close_popovers(window, cx)) {
            return true;
        }
        if self.page.update(cx, |p, cx| p.close_header_menu(cx) || p.close_margin_menus(cx)) {
            return true;
        }
        if self.thread_dialog.update(cx, |td, cx| td.close_menu(cx)) {
            return true;
        }
        if self.trash.update(cx, |tr, cx| tr.handle_escape(cx)) {
            return true;
        }
        if self.customize.update(cx, |c, cx| c.handle_escape(cx)) {
            return true;
        }
        if Models::cloned(cx).layers.update(cx, |l, cx| l.close_top(window, cx)) {
            return true;
        }
        if let Some(threads) = Models::get(cx).session.read(cx).scope().map(|s| s.threads.clone()) {
            if threads.read(cx).open.is_some() {
                threads.update(cx, |th, cx| th.open_thread(None, cx));
                return true;
            }
        }
        stopped_voice
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count += 1;
        crate::editor::math::release_evicted_images(window);
        crate::editor::images::release_evicted_images(window);
        crate::views::drawing::release_evicted_images(window);
        if crate::theme::paint_switch(window, cx) {
            start_theme_cross_fade(window, cx);
        }
        let t = theme(cx);
        let models = Models::get(cx).clone();
        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);
        models.layout.update(cx, |l, cx| l.set_viewport_width(vw, cx));

        let session = models.session.read(cx);
        if !session.ready() {
            let mut empty = div()
                .test_id(TestId::Workspace)
                .size_full()
                .bg(t.c.paper)
                .text_color(t.c.graphite)
                .font_family(t.font.sans)
                .text_size(t.size.note)
                .p_8();
            if let Some(err) = session.failure() {
                empty = empty.child(format!("Could not read the notebook: {err}"));
            }
            return empty.into_any_element();
        }
        let active_editor = session.scope().and_then(|s| s.editor.clone());
        let active_editor_id = active_editor.as_ref().map(Entity::entity_id);
        if self.observed_editor.as_ref().map(|(id, _)| *id) != active_editor_id {
            if let Some(overlay) = cx.try_global::<PlaceholderOverlay>() {
                overlay.clear();
            }
            // Find belongs to one note: the editor resets it whenever a note mounts or tears down.
            if models.layers.read(cx).is_open(&Layer::FindBar) {
                let layers = models.layers.clone();
                cx.defer_in(window, move |_, window, cx| {
                    layers.update(cx, |l, cx| l.close(|layer| matches!(layer, Layer::FindBar), window, cx));
                });
            }
            let tb = self.selection_toolbar.clone();
            let fb = self.find_bar.clone();
            self.observed_editor = active_editor.as_ref().map(|ed| {
                let init = ed.read(cx);
                let mut last_vim = (init.vim_mode(), init.vim_pending());
                let mut was_menu_open = init.inline_menu().is_open();
                let sub = cx.observe(ed, move |_, ed, cx| {
                    let r = ed.read(cx);
                    let has_sel = !r.state().selection.is_empty(&r.state().doc);
                    let vim_state = (r.vim_mode(), r.vim_pending());
                    let menu_open = r.inline_menu().is_open();
                    let models = Models::get(cx);
                    let find_open = models.layers.read(cx).is_open(&Layer::FindBar);
                    let vim_enabled = models.settings.read(cx).value().vim_mode;

                    if find_open {
                        fb.update(cx, |_, cx| cx.notify());
                    }
                    if has_sel || tb.read(cx).needs_editor_notify() {
                        tb.update(cx, |_, cx| cx.notify());
                    }
                    let vim_changed = vim_state != last_vim;
                    last_vim = vim_state;
                    let menu_active = menu_open || was_menu_open;
                    was_menu_open = menu_open;
                    if (vim_enabled && vim_changed) || menu_active {
                        cx.notify();
                    }
                });
                (ed.entity_id(), sub)
            });
        }
        let (vim_cur_mode, vim_cur_pending) = active_editor
            .as_ref()
            .map(|ed| {
                let r = ed.read(cx);
                (r.vim_mode(), r.vim_pending())
            })
            .unwrap_or((VimMode::Normal, Pending::None));

        let vim_mode = models.settings.read(cx).value().vim_mode;
        let layers = models.layers.read(cx);
        let sidebar_open = layers.sidebar_open();
        let overlay_open = layers.overlay_open();
        let dragging_width = models.layout.read(cx).drag_side.is_some();

        // Capture latest toast content so exit transition animates out the text that was shown.
        let current_toast = {
            let toasts = models.toasts.read(cx);
            toasts.text().map(|text| ToastSnap { seq: toasts.seq(), text: text.to_string(), action: toasts.action_label().map(|s| SharedString::from(s.to_string())) })
        };
        if let Some(now) = &current_toast {
            if self.toast_trail.last().map(|s| s.seq) != Some(now.seq) {
                self.toast_trail.push(now.clone());
            }
        }
        let current_seq = current_toast.map(|s| s.seq);

        let mut root = div()
            .test_id(TestId::Workspace)
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(t.c.paper)
            .text_color(t.c.ink)
            .font_family(t.font.sans)
            .text_size(t.size.note)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key.eq_ignore_ascii_case("escape") && this.handle_escape(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_modifiers_changed(cx.listener(|_, e: &ModifiersChangedEvent, window, cx| {
                Models::cloned(cx).voice.update(cx, |v, cx| v.on_modifiers_changed(e.modifiers.alt, window, cx));
            }))
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, window, cx| {
                if this.page.read(cx).is_dragging_width() {
                    this.page.update(cx, |p, cx| p.update_width_drag(f32::from(e.position.x), cx));
                }
                let pressed = e.pressed_button.is_some();
                this.sidebar.update(cx, |sb, cx| sb.on_window_mouse_move(e.position, pressed, vw, window, cx));
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.sidebar.update(cx, |sb, _| sb.on_window_mouse_down(e.position));
                    let in_editor = this.page.read(cx).editor_bounds().is_some_and(|b| b.contains(&e.position));
                    if !in_editor {
                        this.selection_toolbar.update(cx, |tb, cx| tb.on_outside_press(window, cx));
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.page.read(cx).is_dragging_width() {
                        this.page.update(cx, |p, cx| p.finish_width_drag(cx));
                    }
                    this.sidebar.update(cx, |sb, cx| sb.on_window_mouse_up(cx));
                }),
            )
            // 1. Page stage (z auto)
            .child(self.page.clone().cached_flow(StyleRefinement::default().size_full()))
            .child(self.placeholders.clone())
            .child(self.caret.clone());

        // 2. Vim mode pill (z 5, hidden while an overlay is open).
        if vim_mode {
            root = root.child(super::vim_pill::render_vim_pill(
                vim_cur_mode,
                vim_cur_pending,
                overlay_open,
                &t,
                window,
                cx,
            ));
        }

        // 3. Bottom-right voice hint or ListeningPill.
        if models.voice.read(cx).mode == VoiceMode::Off {
            root = root.child(
                div()
                    .test_id(TestId::VoiceHint)
                    .absolute()
                    .right(px(24.))
                    .bottom(px(24.))
                    .text_size(px(12.5))
                    .line_height(relative(1.0))
                    .text_color(t.c.faint)
                    .child("Hold Alt to speak · tap twice for hands-free"),
            );
        }
        root = root.child(ui::layer(&self.listening_pill));

        // 4. Sidebar (scrim z 9, drawer z 10, peek strip z 30, popovers, drag ghost z 40).
        root = root.child(ui::layer(&self.sidebar));

        // 5. TopBar (z 20, sits above sidebar's top padding so hamburger/wordmark stay visible).
        root = root.child(ui::layer(&self.top_bar));

        // 5b. Editor floating surfaces: SelectionToolbar (z 25), FindBar (z 35), InlineMenuPopup (z 40).
        root = root.child(ui::layer(&self.selection_toolbar)).child(ui::layer(&self.find_bar));
        if let Some(ref ed) = active_editor {
            if let Some(menu_el) = render_inline_menu(ed, vw, vh, &t, window, cx) {
                root = root.child(menu_el);
            }
        }

        // 5c. Chat panel (scrim z 38, drawer z 40).
        root = root.child(ui::layer(&self.chat));

        // 6. Modals in spec 4 Z-order: Command Palette (z 50), ThreadDialog & Trash (z 55), History (z 60),
        //    DrawingDialog (z 60), Customize (z 70), Mind Dialog (z 75).
        root = root
            .child(ui::layer(&self.palette))
            .child(ui::layer(&self.thread_dialog))
            .child(ui::layer(&self.trash))
            .child(ui::layer(&self.history))
            .child(ui::layer(&self.drawing_dialog))
            .child(ui::layer(&self.customize))
            .child(ui::layer(&self.mind_dialog));

        // 7. Page-width drag cursor cover (z 1000).
        if dragging_width {
            root = root.child(
                div()
                    .id("page-width-drag-cover")
                    .absolute()
                    .inset_0()
                    .cursor(crate::cursors::col_resize()),
            );
        }

        // 8. Toast (z 80, left 24 or 312 beside open sidebar on >= 768px windows).
        // A new toast replaces the old one the way `{#key toast.seq}` does: the old rises out as the new rises in.
        let trail = std::mem::take(&mut self.toast_trail);
        for snap in trail {
            let shown = current_seq == Some(snap.seq);
            let on_action: Option<ui::ClickHandler> = (shown && snap.action.is_some()).then(|| {
                Box::new(|_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    Models::cloned(cx).toasts.update(cx, |t, cx| {
                        t.trigger_action(window, cx);
                    });
                }) as ui::ClickHandler
            });
            let toast_id = SharedString::from(format!("app-toast-{}", snap.seq));
            let Some(toast_el) = ui::toast_with_action(toast_id, shown, snap.text.clone(), snap.action.clone(), on_action, window, cx) else {
                continue;
            };
            let toast_left = if sidebar_open && vw >= 768.0 { 312.0 } else { 24.0 };
            let slot = div().absolute().left(px(toast_left)).bottom(px(20.)).child(toast_el);
            root = root.child(if shown { slot.test_id(TestId::Toast).into_any_element() } else { slot.into_any_element() });
            self.toast_trail.push(snap);
        }

        // 9. Theme cross-fade: the old frame over everything, deferred popovers included.
        if let Some((snapshot, generation)) = cx.try_global::<ThemeCrossFade>().map(|f| (f.snapshot.clone(), f.generation)) {
            let old = motion::frames(tokens::THEME.ease, [(0.0, 1.0f32), (1.0, 0.0)]);
            let id = SharedString::from(format!("theme-cross-fade-{generation}"));
            let opacity = motion::keyframes(id, &old, tokens::THEME, false, motion::Reduced::Same, window, cx);
            if opacity <= 0.001 {
                let fade = cx.remove_global::<ThemeCrossFade>();
                let _ = window.drop_image(fade.snapshot);
            } else {
                let overlay = div().id("theme-cross-fade-overlay").absolute().inset_0().opacity(opacity).child(img(ImageSource::Render(snapshot)).size_full());
                root = root.child(deferred(overlay).with_priority(usize::MAX));
            }
        }

        root.into_any_element()
    }
}
