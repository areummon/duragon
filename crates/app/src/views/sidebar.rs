//! Sidebar drawer.
//!
//! Fixed left drawer (288px, max 78vw) with pinned/peek modes, top actions, recent/all root notes,
//! recursive unfolding folder tree, inline folder rename/create, note/folder/settings popovers, and
//! pointer drag-and-drop onto folders or list root.
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use duragon_core::model::{DeleteMode, Folder, NoteMeta};
use gpui_kit::*;

use crate::effects;
use crate::motion::{tokens, transition_visual, Enter, Visual, VisualExt};
use crate::state::{AppAction, CustomizePage, Layer, Modal, Models, SidebarMode};
use crate::theme::{theme, with_alpha, TextColor, Theme, ThemeState};
use crate::ui::text_field::{TextField, TextFieldEvent};
use crate::ui::{self, icon_with_stroke, r, Icon, KeyStop, Stroke};
use crate::verify::test_id::{TestId, TestIdExt};

const NEAR_EDGE_PX: f32 = 32.0;
const EDGE_REST_MS: u64 = 120;
const DRAG_THRESHOLD_PX: f32 = 4.0;
const ROW_FOLD_MS: u64 = 200;

/// A note row that left the library and is folding away. `index` is its place among the surviving notes of its container.
struct Leaving {
    note: NoteMeta,
    index: usize,
    since: std::time::Instant,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoteMenuView {
    Main,
    Move,
    Confirm,
}

#[derive(Clone, Debug)]
struct NoteMenuState {
    id: String,
    at: Point<Pixels>,
    view: NoteMenuView,
    mode: DeleteMode,
    prev_focus: Option<FocusHandle>,
}

#[derive(Clone, Debug)]
struct FolderMenuState {
    id: String,
    at: Point<Pixels>,
    confirm: bool,
    prev_focus: Option<FocusHandle>,
}

struct EditingFolder {
    /// `None` when creating a new folder; `Some(id)` when renaming an existing folder.
    id: Option<String>,
    input: Entity<TextField>,
    _events: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DragKind {
    Note,
    Folder,
}

#[derive(Clone, Debug)]
struct DraggedItem {
    kind: DragKind,
    id: String,
    label: String,
    from: Option<String>,
}

#[derive(Clone, Debug)]
struct PressState {
    item: DraggedItem,
    origin: Point<Pixels>,
}

#[derive(Clone, Debug)]
struct DragState {
    item: DraggedItem,
    pos: Point<Pixels>,
    /// `None` = invalid / no drop target; `Some(None)` = list root ("no folder"); `Some(Some(id))` = folder `id`.
    over: Option<Option<String>>,
}

/// Drop zone bounds captured during prepaint so drag hit-testing matches rendered geometry.
#[derive(Default)]
struct LayoutBoxes {
    list_root: Option<Bounds<Pixels>>,
    folders: Vec<(String, Bounds<Pixels>)>,
    note_more: HashMap<String, Bounds<Pixels>>,
    folder_more: HashMap<String, Bounds<Pixels>>,
}

struct ActionRowSpec {
    test_id: TestId,
    ic: Icon,
    label: &'static str,
    right: Option<SharedString>,
    height: f32,
    trailing_chevron: bool,
}

struct MenuBtnSpec {
    id: ElementId,
    label: SharedString,
    ic: Option<Icon>,
    kbd: Option<String>,
    danger: bool,
}

impl MenuBtnSpec {
    fn plain(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), ic: None, kbd: None, danger: false }
    }

    fn danger(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), ic: None, kbd: None, danger: true }
    }

    fn settings(id: impl Into<ElementId>, label: impl Into<SharedString>, ic: Icon, kbd: Option<String>) -> Self {
        Self { id: id.into(), label: label.into(), ic: Some(ic), kbd, danger: false }
    }
}

pub struct Sidebar {
    show_all: bool,
    collapsed: HashSet<String>,
    note_menu: Option<NoteMenuState>,
    folder_menu: Option<FolderMenuState>,
    settings_open: bool,
    settings_prev_focus: Option<FocusHandle>,
    editing: Option<EditingFolder>,
    press: Option<PressState>,
    drag: Option<DragState>,
    just_dragged: bool,
    edge_armed: bool,
    edge_timer: Option<Task<()>>,
    boxes: Rc<RefCell<LayoutBoxes>>,
    list_scroll: ScrollHandle,
    seen: Vec<NoteMeta>,
    leaving: Vec<Leaving>,
}

impl Sidebar {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        cx.observe(&models.library, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.settings, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.keymap, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        Self {
            show_all: false,
            collapsed: HashSet::new(),
            note_menu: None,
            folder_menu: None,
            settings_open: false,
            settings_prev_focus: None,
            editing: None,
            press: None,
            drag: None,
            just_dragged: false,
            edge_armed: true,
            edge_timer: None,
            boxes: Rc::new(RefCell::new(LayoutBoxes::default())),
            list_scroll: ScrollHandle::new(),
            seen: Vec::new(),
            leaving: Vec::new(),
        }
    }

    pub fn is_busy(&self, cx: &App) -> bool {
        self.drag.is_some()
            || self.note_menu.is_some()
            || self.folder_menu.is_some()
            || self.settings_open
            || self.editing.is_some()
            || Models::get(cx).layers.read(cx).top_modal().is_some()
    }

    pub fn has_active_drag(&self) -> bool {
        self.drag.is_some()
    }

    pub fn cancel_drag(&mut self, cx: &mut Context<Self>) -> bool {
        if self.drag.is_none() {
            return false;
        }
        self.press = None;
        self.drag = None;
        self.just_dragged = true;
        cx.notify();
        true
    }

    /// How an open menu closes itself, on Tab or when focus moves elsewhere: focus is already where it should be.
    fn menu_close(&self, cx: &mut Context<Self>) -> ui::CloseFn {
        let me = cx.entity().downgrade();
        Rc::new(move |_, cx| {
            let _ = me.update(cx, |this, cx| {
                this.note_menu = None;
                this.folder_menu = None;
                this.settings_open = false;
                cx.notify();
            });
        })
    }

    pub fn has_open_popover(&self) -> bool {
        self.note_menu.is_some() || self.folder_menu.is_some() || self.settings_open
    }

    /// Closes whichever sidebar popover (or inline folder edit) is open, restoring focus.
    pub fn close_popovers(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(menu) = self.note_menu.take() {
            if let Some(h) = menu.prev_focus {
                window.focus(&h, cx);
            }
            cx.notify();
            return true;
        }
        if let Some(menu) = self.folder_menu.take() {
            if let Some(h) = menu.prev_focus {
                window.focus(&h, cx);
            }
            cx.notify();
            return true;
        }
        if self.settings_open {
            self.settings_open = false;
            if let Some(h) = self.settings_prev_focus.take() {
                window.focus(&h, cx);
            }
            cx.notify();
            return true;
        }
        if self.editing.take().is_some() {
            cx.notify();
            return true;
        }
        false
    }

    /// Programmatic helpers for parity states and harness tests.
    pub fn open_note_menu_for(&mut self, note_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mode = Models::get(cx).settings.read(cx).value().deleted_notes;
        let at = self
            .boxes
            .borrow()
            .note_more
            .get(note_id)
            .map(|b| point(b.left(), b.bottom() + px(4.)))
            .unwrap_or_else(|| point(px(248.), px(252.)));
        self.folder_menu = None;
        self.settings_open = false;
        self.note_menu = Some(NoteMenuState {
            id: note_id.to_string(),
            at,
            view: NoteMenuView::Main,
            mode,
            prev_focus: window.focused(cx),
        });
        cx.notify();
    }

    pub fn set_note_menu_view(&mut self, view: NoteMenuView, cx: &mut Context<Self>) {
        if let Some(ref mut m) = self.note_menu {
            m.view = view;
            cx.notify();
        }
    }

    pub fn open_settings_menu(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.note_menu = None;
        self.folder_menu = None;
        if open && !self.settings_open {
            self.settings_prev_focus = window.focused(cx);
        }
        self.settings_open = open;
        cx.notify();
    }

    pub fn trigger_delete_from_note_menu(&mut self, cx: &mut Context<Self>) {
        let Some(mut menu) = self.note_menu.take() else {
            return;
        };
        if menu.mode == DeleteMode::Permanent && menu.view != NoteMenuView::Confirm {
            menu.view = NoteMenuView::Confirm;
            self.note_menu = Some(menu);
            cx.notify();
            return;
        }
        Models::cloned(cx).session.update(cx, |s, cx| s.delete_note(menu.id, menu.mode, cx));
        cx.notify();
    }

    /// Called by Workspace on pointer move anywhere in the window (drag tracking + edge/near-edge peek + unpeek).
    pub fn on_window_mouse_move(&mut self, pos: Point<Pixels>, buttons_pressed: bool, vw: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.track_drag(pos, cx);
        let sidebar_w = 288.0f32.min(vw * 0.78);
        if Models::get(cx).layers.read(cx).sidebar() == Some(SidebarMode::Peek) && f32::from(pos.x) > sidebar_w {
            self.maybe_unpeek(f32::from(pos.x), window, cx);
            return;
        }
        self.track_near_edge(pos, buttons_pressed, vw, window, cx);
    }

    /// Called by Workspace on pointer down anywhere in the window (disarms near-edge peek).
    pub fn on_window_mouse_down(&mut self, pos: Point<Pixels>) {
        self.edge_timer = None;
        if f32::from(pos.x) < NEAR_EDGE_PX {
            self.edge_armed = false;
        }
    }

    /// Called by Workspace on pointer up anywhere in the window (completes drag drop).
    pub fn on_window_mouse_up(&mut self, cx: &mut Context<Self>) {
        self.finish_drag(cx);
    }

    fn track_near_edge(&mut self, pos: Point<Pixels>, buttons_pressed: bool, vw: f32, window: &mut Window, cx: &mut Context<Self>) {
        let x = f32::from(pos.x);
        if x >= NEAR_EDGE_PX {
            self.edge_armed = true;
            self.edge_timer = None;
            return;
        }
        let sidebar_state = Models::get(cx).layers.read(cx).sidebar();
        if sidebar_state.is_some() {
            self.edge_armed = false;
            self.edge_timer = None;
            return;
        }
        if buttons_pressed || vw < 768.0 {
            self.edge_timer = None;
            return;
        }
        // Moving into the 8px edge strip opens peek immediately.
        if x < 8.0 {
            self.edge_timer = None;
            self.edge_armed = false;
            Models::cloned(cx).session.update(cx, |s, cx| s.peek_sidebar(window, cx));
            return;
        }
        if !self.edge_armed {
            self.edge_timer = None;
            return;
        }
        if self.edge_timer.is_none() {
            let handle = window.window_handle();
            self.edge_timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(EDGE_REST_MS)).await;
                cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |sb, cx| {
                            sb.edge_timer = None;
                            sb.edge_armed = false;
                            Models::cloned(cx).session.update(cx, |s, cx| s.peek_sidebar(window, cx));
                        });
                    });
                });
            }));
        }
    }

    fn maybe_unpeek(&mut self, mouse_x: f32, window: &mut Window, cx: &mut Context<Self>) {
        if mouse_x <= 40.0 || self.is_busy(cx) {
            return;
        }
        self.edge_armed = true;
        if Models::get(cx).layers.read(cx).sidebar() == Some(SidebarMode::Peek) {
            Models::cloned(cx).session.update(cx, |s, cx| s.unpeek_sidebar(window, cx));
        }
    }

    fn accepts_drop(&self, item: &DraggedItem, target: &Option<String>, cx: &App) -> bool {
        if *target == item.from {
            return false;
        }
        match (item.kind, target) {
            (DragKind::Note, _) => true,
            (DragKind::Folder, None) => true,
            (DragKind::Folder, Some(target_id)) => !Models::get(cx).library.read(cx).folder_within(Some(target_id.as_str()), &item.id),
        }
    }

    fn hit_drop_target(&self, pos: Point<Pixels>) -> Option<Option<String>> {
        let boxes = self.boxes.borrow();
        // Check folders in reverse order so nested subfolders win over enclosing parents.
        for (id, bounds) in boxes.folders.iter().rev() {
            if bounds.contains(&pos) {
                return Some(Some(id.clone()));
            }
        }
        if let Some(root) = boxes.list_root {
            if root.contains(&pos) {
                return Some(None);
            }
        }
        None
    }

    fn track_drag(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(ref press) = self.press else {
            return;
        };
        if self.drag.is_none() {
            let dx = f32::from(pos.x - press.origin.x);
            let dy = f32::from(pos.y - press.origin.y);
            if dx.hypot(dy) < DRAG_THRESHOLD_PX {
                return;
            }
        }
        let item = press.item.clone();
        let over = self.hit_drop_target(pos).filter(|target| self.accepts_drop(&item, target, cx));
        self.drag = Some(DragState { item, pos, over });
        cx.notify();
    }

    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        self.press = None;
        let Some(d) = self.drag.take() else {
            return;
        };
        self.just_dragged = true;
        if let Some(target) = d.over {
            if let Some(ref folder_id) = target {
                self.collapsed.remove(folder_id);
            }
            match d.item.kind {
                DragKind::Note => {
                    Models::cloned(cx).session.update(cx, |s, cx| s.move_note(d.item.id, target, cx));
                }
                DragKind::Folder => {
                    let _ = Models::cloned(cx).library.update(cx, |lib, cx| lib.move_folder(d.item.id, target, cx));
                }
            }
        }
        cx.notify();
    }

    fn start_editing(&mut self, id: Option<String>, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = if id.is_none() { "Folder name" } else { "" };
        let input = cx.new(|cx| {
            let mut f = TextField::new(cx).placeholder(placeholder);
            f.set_text(&name, cx);
            f
        });
        let events = cx.subscribe(&input, |this, _, event, cx| match event {
            TextFieldEvent::Submit { .. } | TextFieldEvent::Blur => this.commit_editing(cx),
            TextFieldEvent::Changed => cx.notify(),
            TextFieldEvent::Focus => {}
        });
        TextField::focus(&input, window, cx);
        self.editing = Some(EditingFolder { id, input, _events: events });
        cx.notify();
    }

    fn commit_editing(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.editing.take() else {
            return;
        };
        let trimmed = edit.input.read(cx).text().trim().to_string();
        match edit.id {
            Some(id) => {
                if !trimmed.is_empty() {
                    Models::cloned(cx).library.update(cx, |lib, cx| lib.rename_folder(id, trimmed, cx));
                }
            }
            None => {
                let name = if trimmed.is_empty() { "New folder".to_string() } else { trimmed };
                Models::cloned(cx).library.update(cx, |lib, cx| lib.create_folder(name, cx));
            }
        }
        cx.notify();
    }

    fn render_inline_folder_input(&self, edit: &EditingFolder, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("sidebar-folder-input")
            .flex_1()
            .min_w_0()
            .h(px(24.))
            .px(px(6.))
            .ml(px(-6.))
            .flex()
            .items_center()
            .border_1()
            .border_color(t.c.riddle_line)
            .rounded(px(6.))
            .text_size(px(14.))
            .text_color(t.c.ink)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.editing = None;
                    cx.notify();
                }
            }))
            .child(edit.input.clone())
    }

    fn render_action_row(
        &self,
        spec: ActionRowSpec,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        t: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = spec.test_id.element_id();
        let (hovered, on_hover) = ui::hover(&id, window, cx);
        let fg = ui::color((id.clone(), "fg"), if hovered { t.c.ink } else { t.c.graphite }, tokens::UI, window, cx);
        let mut row = div()
            .test_id(spec.test_id)
            .w_full()
            .h(px(spec.height))
            .px(px(10.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .gap(px(10.))
            .text_size(px(14.))
            .text_color(fg)
            .cursor(crate::cursors::hand())
            .on_hover(on_hover)
            .press(
                t,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    on_click(this, window, cx);
                }),
            )
            .child(icon_with_stroke(spec.ic, r(15.), Stroke::W15).text_color(fg))
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(spec.label));
        if let Some(r_text) = spec.right {
            row = row.child(
                div()
                    .ml_auto()
                    .text_size(px(12.))
                    .letter_spacing(px(12. * 0.02))
                    .text_color(t.c.faint)
                    .child(r_text),
            );
        }
        if spec.trailing_chevron {
            row = row.child(icon_with_stroke(Icon::ChevronDown, r(15.), Stroke::W15).text_color(fg));
        }
        row
    }

    /// Notes that left since the last frame fold away over `ROW_FOLD_MS`; inserts stay instant.
    fn track_departures(&mut self, notes: &[NoteMeta], now: std::time::Instant, reduced: bool) {
        let same = self.seen.len() == notes.len()
            && self.seen.iter().zip(notes).all(|(a, b)| {
                a.id == b.id
                    && a.folder_id == b.folder_id
                    && a.title == b.title
                    && a.has_open_question == b.has_open_question
            });
        if same && self.leaving.is_empty() {
            return;
        }
        if reduced {
            self.leaving.clear();
            if !same {
                self.seen = notes.to_vec();
            }
            return;
        }
        if !same && !self.seen.is_empty() {
            let present: HashSet<&str> = notes.iter().map(|n| n.id.as_str()).collect();
            let already_leaving: HashSet<&str> = self.leaving.iter().map(|l| l.note.id.as_str()).collect();
            let mut surviving_by_folder: HashMap<Option<&str>, usize> = HashMap::new();
            let mut added = Vec::new();
            for old in &self.seen {
                if present.contains(old.id.as_str()) {
                    *surviving_by_folder.entry(old.folder_id.as_deref()).or_insert(0) += 1;
                } else if !already_leaving.contains(old.id.as_str()) {
                    let index = surviving_by_folder.get(&old.folder_id.as_deref()).copied().unwrap_or(0);
                    added.push(Leaving { note: old.clone(), index, since: now });
                }
            }
            drop(already_leaving);
            self.leaving.extend(added);
        }
        let fold = Duration::from_millis(ROW_FOLD_MS);
        self.leaving.retain(|l| now.saturating_duration_since(l.since) < fold);
        if !same {
            self.seen = notes.to_vec();
        }
    }

    fn with_leaving(&self, folder_id: Option<&str>, mut notes: Vec<NoteMeta>) -> Vec<NoteMeta> {
        for l in self.leaving.iter().filter(|l| l.note.folder_id.as_deref() == folder_id) {
            notes.insert(l.index.min(notes.len()), l.note.clone());
        }
        notes
    }

    fn render_note_row(&self, note: &NoteMeta, t: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let dragging = self.drag.is_some();
        let lifted = self.drag.as_ref().is_some_and(|d| d.item.kind == DragKind::Note && d.item.id == note.id);
        let present = !self.leaving.iter().any(|l| l.note.id == note.id);
        let is_current = Models::get(cx).session.read(cx).open_note_id() == Some(note.id.as_str());
        let menu_open = self.note_menu.as_ref().is_some_and(|m| m.id == note.id);
        let row_tid = TestId::SidebarRow(note.id.clone());
        let row_id = row_tid.element_id();
        let (hovered, on_hover) = ui::hover(&row_id, window, cx);
        let wash = ui::color((row_id.clone(), "wash"), if hovered && !dragging { t.c.riddle_wash } else { crate::theme::with_alpha(t.c.riddle_wash, 0.0) }, tokens::UI_FAST, window, cx);
        let row_fg = if is_current { t.c.ink } else { t.c.graphite };

        let title = if note.title.is_empty() { "Untitled".to_string() } else { note.title.clone() };
        let open_id = note.id.clone();
        let grab_item = DraggedItem {
            kind: DragKind::Note,
            id: note.id.clone(),
            label: title.clone(),
            from: note.folder_id.clone(),
        };

        let mut open_btn = div()
            .id((row_id.clone(), "open"))
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(10.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor(if dragging { CursorStyle::ClosedHand } else { crate::cursors::hand() })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, _| {
                    this.just_dragged = false;
                    this.press = Some(PressState { item: grab_item.clone(), origin: e.position });
                }),
            )
            .button_stop(t).on_click(cx.listener(move |this, _, _, cx| {
                if this.just_dragged {
                    this.just_dragged = false;
                    return;
                }
                Models::cloned(cx).session.update(cx, |s, cx| s.open_note(open_id.clone(), cx));
            }))
            .child(icon_with_stroke(Icon::FileText, r(15.), Stroke::W15).text_color(row_fg))
            .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(title));
        if note.has_open_question {
            open_btn = open_btn.child(effects::blot("duragon", r(9.), t.c.riddle));
        }

        // `...` options button on hover or while its menu is open (suppressed while dragging).
        let more_tid = TestId::SidebarRowMenu(note.id.clone());
        let more_id = more_tid.element_id();
        let (more_hover, on_more_hover) = ui::hover(&more_id, window, cx);
        let more_op = transition_visual(
            (more_id.clone(), "op"),
            Visual::SHOWN.with_opacity(if !dragging && (hovered || menu_open) { 1.0 } else { 0.0 }),
            tokens::UI,
            window,
            cx,
        )
        .opacity;
        let more_fg = ui::color((more_id.clone(), "fg"), if more_hover { t.c.ink } else { t.c.faint }, tokens::UI_FAST, window, cx);
        let boxes = self.boxes.clone();
        let note_id_box = note.id.clone();
        let note_id_click = note.id.clone();

        let more_btn = div()
            .test_id(more_tid)
            .absolute()
            .right(px(4.))
            .top(px(4.))
            .size(px(24.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .opacity(more_op)
            .cursor(crate::cursors::hand())
            .on_hover(on_more_hover)
            .child(icon_with_stroke(Icon::Ellipsis, r(15.), Stroke::W15).text_color(more_fg))
            .press_revealed(
                t,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_note_menu_for(&note_id_click, window, cx);
                }),
            );

        let mut row = div()
            .test_id(row_tid)
            .relative()
            .w_full()
            .h(px(32.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .text_size(px(14.))
            .text_color(row_fg)
            .on_hover(on_hover)
            .child(
                canvas(
                    move |bounds, _, _| {
                        let more_bounds = Bounds::new(
                            point(bounds.right() - px(28.), bounds.top() + px(4.)),
                            size(px(24.), px(24.)),
                        );
                        boxes.borrow_mut().note_more.insert(note_id_box.clone(), more_bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(open_btn);
        row = row.bg(if is_current { t.c.riddle_wash } else { wash });
        if lifted {
            row = row.opacity(0.4);
        }
        row = row.child(more_btn);
        let fold = transition_visual(
            SharedString::from(format!("sidebar-row-fold-{}", note.id)),
            Visual::SHOWN.with_reveal(if present { 1.0 } else { 0.0 }).with_opacity(if present { 1.0 } else { 0.0 }),
            crate::motion::Motion::new(ROW_FOLD_MS as u32, crate::motion::Ease::QuintOut),
            window,
            cx,
        );
        row.visual(SharedString::from(format!("sidebar-row-vis-{}", note.id)), fold)
    }

    fn render_folder_tree(
        &self,
        folder: &Folder,
        folders_by_parent: &HashMap<String, Vec<Folder>>,
        notes_by_folder: &HashMap<String, Vec<NoteMeta>>,
        t: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dragging = self.drag.is_some();
        let lifted = self.drag.as_ref().is_some_and(|d| d.item.kind == DragKind::Folder && d.item.id == folder.id);
        let is_drop = self
            .drag
            .as_ref()
            .is_some_and(|d| d.over.as_ref().and_then(|o| o.as_deref()) == Some(folder.id.as_str()));
        let is_collapsed = self.collapsed.contains(&folder.id);
        let menu_open = self.folder_menu.as_ref().is_some_and(|m| m.id == folder.id);
        let is_editing = self.editing.as_ref().is_some_and(|e| e.id.as_deref() == Some(folder.id.as_str()));

        let tid = TestId::SidebarFolder(folder.id.clone());
        let id = tid.element_id();
        let (hovered, on_hover) = ui::hover(&id, window, cx);

        let boxes = self.boxes.clone();
        let fid_box = folder.id.clone();

        let mut row = div()
            .test_id(tid)
            .relative()
            .w_full()
            .h(px(32.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .text_size(px(14.))
            .text_color(if is_drop { t.c.ink } else { t.c.graphite })
            .on_hover(on_hover)
            .child(
                canvas(
                    move |bounds, _, _| {
                        boxes.borrow_mut().folders.push((fid_box.clone(), bounds));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );

        if is_drop {
            row = row.bg(t.c.riddle_wash).border_1().border_color(t.c.riddle_line);
        } else {
            row = row.bg(ui::color((id.clone(), "wash"), if hovered && !dragging { t.c.riddle_wash } else { crate::theme::with_alpha(t.c.riddle_wash, 0.0) }, tokens::UI_FAST, window, cx));
        }
        if lifted {
            row = row.opacity(0.4);
        }

        if is_editing {
            if let Some(ref edit) = self.editing {
                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(icon_with_stroke(Icon::Folder, r(15.), Stroke::W15).text_color(t.c.graphite))
                        .child(self.render_inline_folder_input(edit, t, cx)),
                );
            }
        } else {
            let toggle_id = folder.id.clone();
            let grab_item = DraggedItem {
                kind: DragKind::Folder,
                id: folder.id.clone(),
                label: folder.name.clone(),
                from: folder.parent_id.clone(),
            };
            let chev = if is_collapsed { Icon::ChevronRight } else { Icon::ChevronDown };
            let row_fg = if is_drop { t.c.ink } else { t.c.graphite };
            let open_btn = div()
                .id((id.clone(), "open"))
                .flex_1()
                .min_w_0()
                .h_full()
                .px(px(10.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .gap(px(10.))
                .cursor(if dragging { CursorStyle::ClosedHand } else { crate::cursors::hand() })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, _| {
                        this.just_dragged = false;
                        this.press = Some(PressState { item: grab_item.clone(), origin: e.position });
                    }),
                )
                .button_stop(t).on_click(cx.listener(move |this, _, _, cx| {
                    if this.just_dragged {
                        this.just_dragged = false;
                        return;
                    }
                    if !this.collapsed.remove(&toggle_id) {
                        this.collapsed.insert(toggle_id.clone());
                    }
                    cx.notify();
                }))
                .child(icon_with_stroke(chev, r(15.), Stroke::W15).text_color(row_fg))
                .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(folder.name.clone()));

            let more_tid = TestId::SidebarFolderMenu(folder.id.clone());
            let more_id = more_tid.element_id();
            let (more_hover, on_more_hover) = ui::hover(&more_id, window, cx);
            let more_op = transition_visual(
                (more_id.clone(), "op"),
                Visual::SHOWN.with_opacity(if !dragging && (hovered || menu_open) { 1.0 } else { 0.0 }),
                tokens::UI,
                window,
                cx,
            )
            .opacity;
            let more_fg = ui::color((more_id.clone(), "fg"), if more_hover { t.c.ink } else { t.c.faint }, tokens::UI_FAST, window, cx);
            let boxes_more = self.boxes.clone();
            let fid_more_box = folder.id.clone();
            let fid_more_click = folder.id.clone();

            let more_btn = div()
                .test_id(more_tid)
                .absolute()
                .right(px(4.))
                .top(px(4.))
                .size(px(24.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .opacity(more_op)
                .cursor(crate::cursors::hand())
                .on_hover(on_more_hover)
                .child(
                    canvas(
                        move |bounds, _, _| {
                            boxes_more.borrow_mut().folder_more.insert(fid_more_box.clone(), bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .child(icon_with_stroke(Icon::Ellipsis, r(15.), Stroke::W15).text_color(more_fg))
                .press_revealed(
                    t,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        let at = this
                            .boxes
                            .borrow()
                            .folder_more
                            .get(&fid_more_click)
                            .map(|b| point(b.left(), b.bottom() + px(4.)))
                            .unwrap_or_else(|| point(px(248.), px(300.)));
                        this.note_menu = None;
                        this.settings_open = false;
                        this.folder_menu = Some(FolderMenuState {
                            id: fid_more_click.clone(),
                            at,
                            confirm: false,
                            prev_focus: window.focused(cx),
                        });
                        cx.notify();
                    }),
                );

            row = row.child(open_btn);
            row = row.child(more_btn);
        }

        let mut container = div().flex().flex_col().gap(px(2.)).child(row);
        let child_folders = folders_by_parent.get(&folder.id).map(Vec::as_slice).unwrap_or(&[]);
        let child_notes = notes_by_folder.get(&folder.id).map(Vec::as_slice).unwrap_or(&[]);
        if !child_folders.is_empty() || !child_notes.is_empty() {
            let unfold_v = crate::motion::presence_local(
                SharedString::from(format!("folder-unfold-{}", folder.id)),
                !is_collapsed,
                Enter::Unfold { ms: 200 },
                window,
                cx,
            );
            if let Some(v) = unfold_v {
                let mut children_div = div().pl(px(14.)).flex().flex_col().gap(px(2.));
                for cf in child_folders {
                    children_div = children_div.child(self.render_folder_tree(cf, folders_by_parent, notes_by_folder, t, window, cx));
                }
                for cn in child_notes {
                    children_div = children_div.child(self.render_note_row(cn, t, window, cx));
                }
                container = container.child(children_div.visual(SharedString::from(format!("folder-vis-{}", folder.id)), v));
            }
        }
        container.into_any_element()
    }

    fn render_menu_button(
        &self,
        spec: MenuBtnSpec,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        t: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = spec.id;
        let (hovered, on_hover) = ui::hover(&id, window, cx);
        let bg = ui::color(
            (id.clone(), "bg"),
            if hovered { t.c.shelf } else { with_alpha(t.c.shelf, 0.0) },
            tokens::UI_FAST,
            window,
            cx,
        );
        let text_color = if spec.danger { t.c.text(TextColor::Red) } else { t.c.ink };
        let mut row = div()
            .id(id)
            .w_full()
            .min_h(r(32.))
            .px(r(10.))
            .py(r(6.))
            .rounded(r(7.))
            .bg(bg)
            .flex()
            .items_center()
            .gap(r(10.))
            .text_size(r(14.))
            .line_height(relative(1.3))
            .text_color(text_color)
            .cursor(crate::cursors::hand())
            .on_hover(on_hover)
            .press_item(
                t,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    on_click(this, window, cx);
                }),
            );
        if let Some(i) = spec.ic {
            row = row.child(icon_with_stroke(i, r(15.), Stroke::W15).text_color(t.c.graphite));
        }
        row = row.child(div().child(spec.label));
        if let Some(k) = spec.kbd {
            row = row.child(div().ml_auto().pl(r(16.)).text_size(r(12.)).text_color(t.c.faint).child(k));
        }
        row
    }

    fn render_note_menu(&self, t: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.note_menu.is_some();
        let menu_copy = self.note_menu.clone();
        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);
        let raw_at = menu_copy
            .as_ref()
            .map(|m| {
                self.boxes
                    .borrow()
                    .note_more
                    .get(&m.id)
                    .map(|b| point(b.left(), b.bottom() + px(4.)))
                    .unwrap_or(m.at)
            })
            .unwrap_or_default();
        let est_h = match menu_copy.as_ref().map(|m| m.view) {
            Some(NoteMenuView::Move) => (vh - 80.0).clamp(120.0, 280.0) + 12.0,
            _ => 124.0,
        };
        let at_x = f32::from(raw_at.x).clamp(12.0, (vw - 210.0).max(12.0));
        let at_y = f32::from(raw_at.y).clamp(12.0, (vh - est_h - 12.0).max(12.0));

        let content = if let Some(menu) = menu_copy {
            let note_id = menu.id.clone();
            let folders = Models::get(cx).library.read(cx).folders.clone();
            let mut body = div().w(r(190.)).flex().flex_col();
            match menu.view {
                NoteMenuView::Main => {
                    let rename_id = note_id.clone();
                    body = body
                        .child(self.render_menu_button(
                            MenuBtnSpec::plain("note-menu-rename", "Rename"),
                            move |this, _, cx| {
                                this.note_menu = None;
                                Models::cloned(cx).session.update(cx, |s, cx| s.rename_note(rename_id.clone(), cx));
                                cx.notify();
                            },
                            t,
                            window,
                            cx,
                        ))
                        .child(self.render_menu_button(
                            MenuBtnSpec::plain("note-menu-move", "Move to folder"),
                            |this, _, cx| {
                                if let Some(ref mut m) = this.note_menu {
                                    m.view = NoteMenuView::Move;
                                    cx.notify();
                                }
                            },
                            t,
                            window,
                            cx,
                        ))
                        .child(self.render_menu_button(
                            MenuBtnSpec::plain("note-menu-delete", "Delete"),
                            |this, _, cx| this.trigger_delete_from_note_menu(cx),
                            t,
                            window,
                            cx,
                        ));
                }
                NoteMenuView::Move => {
                    let list_max_h = (vh - 80.0).clamp(120.0, 280.0);
                    let mut move_list = div()
                        .id("note-menu-move-list")
                        .max_h(px(list_max_h))
                        .overflow_y_scroll()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .flex()
                        .flex_col();
                    let nid_none = note_id.clone();
                    move_list = move_list.child(self.render_menu_button(
                        MenuBtnSpec::plain("note-menu-move-none", "No folder"),
                        move |this, _, cx| {
                            this.note_menu = None;
                            Models::cloned(cx).session.update(cx, |s, cx| s.move_note(nid_none.clone(), None, cx));
                            cx.notify();
                        },
                        t,
                        window,
                        cx,
                    ));
                    for f in &folders {
                        let nid = note_id.clone();
                        let fid = f.id.clone();
                        move_list = move_list.child(self.render_menu_button(
                            MenuBtnSpec::plain(SharedString::from(format!("note-menu-move-{}", f.id)), f.name.clone()),
                            move |this, _, cx| {
                                this.note_menu = None;
                                Models::cloned(cx).session.update(cx, |s, cx| s.move_note(nid.clone(), Some(fid.clone()), cx));
                                cx.notify();
                            },
                            t,
                            window,
                            cx,
                        ));
                    }
                    if folders.is_empty() {
                        move_list = move_list.child(div().px(r(10.)).py(r(6.)).text_size(r(13.)).text_color(t.c.faint).child("Make a folder first."));
                    }
                    body = body.child(move_list);
                }
                NoteMenuView::Confirm => {
                    body = body
                        .child(div().px(r(10.)).py(r(6.)).text_size(r(13.)).text_color(t.c.faint).child("Delete this note for good?"))
                        .child(self.render_menu_button(
                            MenuBtnSpec::danger("note-menu-confirm-delete", "Delete"),
                            |this, _, cx| this.trigger_delete_from_note_menu(cx),
                            t,
                            window,
                            cx,
                        ))
                        .child(self.render_menu_button(
                            MenuBtnSpec::plain("note-menu-confirm-keep", "Keep it"),
                            |this, _, cx| {
                                this.note_menu = None;
                                cx.notify();
                            },
                            t,
                            window,
                            cx,
                        ));
                }
            }
            let (view_key, veil_v) = crate::motion::on_switch("note-menu", &format!("{:?}", menu.view), Enter::Veil { ms: 150 }, window, cx);
            body.visual(view_key, veil_v)
        } else {
            crate::motion::reset_switches("note-menu", window, cx);
            div().w(r(190.)).into_any_element()
        };

        let pop = ui::popover("sidebar-note-menu", open, ui::Origin::TopLeft, content, self.menu_close(cx), window, cx)?;
        Some(div().absolute().left(px(at_x)).top(px(at_y)).child(pop).into_any_element())
    }

    fn render_folder_menu(&self, t: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.folder_menu.is_some();
        let menu_copy = self.folder_menu.clone();
        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);
        let raw_at = menu_copy
            .as_ref()
            .map(|m| {
                self.boxes
                    .borrow()
                    .folder_more
                    .get(&m.id)
                    .map(|b| point(b.left(), b.bottom() + px(4.)))
                    .unwrap_or(m.at)
            })
            .unwrap_or_default();
        let at_x = f32::from(raw_at.x).clamp(12.0, (vw - 210.0).max(12.0));
        let at_y = f32::from(raw_at.y).clamp(12.0, (vh - 136.0).max(12.0));

        let content = if let Some(menu) = menu_copy {
            let fid = menu.id.clone();
            let mut body = div().w(r(190.)).flex().flex_col();
            if !menu.confirm {
                let rename_id = fid.clone();
                body = body
                    .child(self.render_menu_button(
                        MenuBtnSpec::plain("folder-menu-rename", "Rename"),
                        move |this, window, cx| {
                            let cur_name = Models::get(cx)
                                .library
                                .read(cx)
                                .folders
                                .iter()
                                .find(|f| f.id == rename_id)
                                .map(|f| f.name.clone())
                                .unwrap_or_default();
                            this.folder_menu = None;
                            this.start_editing(Some(rename_id.clone()), cur_name, window, cx);
                        },
                        t,
                        window,
                        cx,
                    ))
                    .child(self.render_menu_button(
                        MenuBtnSpec::plain("folder-menu-export", "Export folder…"),
                        move |this, _, cx| {
                            this.folder_menu = None;
                            Models::cloned(cx)
                                .session
                                .update(cx, |s, cx| s.export_all_markdown(Some(fid.clone()), cx));
                            cx.notify();
                        },
                        t,
                        window,
                        cx,
                    ))
                    .child(self.render_menu_button(
                        MenuBtnSpec::plain("folder-menu-delete", "Delete folder"),
                        |this, _, cx| {
                            if let Some(ref mut m) = this.folder_menu {
                                m.confirm = true;
                                cx.notify();
                            }
                        },
                        t,
                        window,
                        cx,
                    ));
            } else {
                let del_id = fid.clone();
                body = body
                    .child(div().px(r(10.)).py(r(6.)).text_size(r(13.)).text_color(t.c.faint).child("What's inside moves up a level."))
                    .child(self.render_menu_button(
                        MenuBtnSpec::danger("folder-menu-confirm-delete", "Delete folder"),
                        move |this, _, cx| {
                            this.folder_menu = None;
                            Models::cloned(cx).library.update(cx, |lib, cx| lib.delete_folder(del_id.clone(), cx));
                            cx.notify();
                        },
                        t,
                        window,
                        cx,
                    ))
                    .child(self.render_menu_button(
                        MenuBtnSpec::plain("folder-menu-confirm-keep", "Keep it"),
                        |this, _, cx| {
                            this.folder_menu = None;
                            cx.notify();
                        },
                        t,
                        window,
                        cx,
                    ));
            }
            let (view_key, veil_v) = crate::motion::on_switch("folder-menu", &menu.confirm.to_string(), Enter::Veil { ms: 150 }, window, cx);
            body.visual(view_key, veil_v)
        } else {
            crate::motion::reset_switches("folder-menu", window, cx);
            div().w(r(190.)).into_any_element()
        };

        let pop = ui::popover("sidebar-folder-menu", open, ui::Origin::TopLeft, content, self.menu_close(cx), window, cx)?;
        Some(div().absolute().left(px(at_x)).top(px(at_y)).child(pop).into_any_element())
    }

    fn render_settings_menu(&self, t: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !ui::rising_live("sidebar-settings-menu", self.settings_open, window, cx) {
            return None;
        }
        let km = Models::get(cx).keymap.read(cx);
        let k_copy = km.label_for(AppAction::CopyNote);
        let k_export = km.label_for(AppAction::ExportNote);
        let k_jmw = km.label_for(AppAction::JustMyWords);
        let k_cust = km.label_for(AppAction::OpenCustomize);
        let vh = f32::from(window.viewport_size().height);
        let list_max_h = (vh - 80.0).clamp(140.0, 380.0);

        let content = div()
            .id("sidebar-settings-list")
            .w(r(238.))
            .max_h(px(list_max_h))
            .overflow_y_scroll()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .child(self.render_menu_button(
                MenuBtnSpec::settings("settings-copy", "Copy this note", Icon::Copy, Some(k_copy)),
                |this, _, cx| {
                    this.settings_open = false;
                    Models::cloned(cx).session.update(cx, |s, cx| s.copy_note(cx));
                    cx.notify();
                },
                t,
                window,
                cx,
            ))
            .child(self.render_menu_button(
                MenuBtnSpec::settings("settings-export", "Export this note", Icon::Download, Some(k_export)),
                |this, _, cx| {
                    this.settings_open = false;
                    Models::cloned(cx)
                        .session
                        .update(cx, |s, cx| s.export_note(crate::state::ExportFormat::Markdown, cx));
                    cx.notify();
                },
                t,
                window,
                cx,
            ))
            .child(self.render_menu_button(
                MenuBtnSpec::settings("settings-import", "Import Markdown…", Icon::Upload, None),
                |this, _, cx| {
                    this.settings_open = false;
                    Models::cloned(cx).session.update(cx, |s, cx| s.import_markdown(None, cx));
                    cx.notify();
                },
                t,
                window,
                cx,
            ))
            .child(self.render_menu_button(
                MenuBtnSpec::settings("settings-export-all", "Export all notes…", Icon::FolderOutput, None),
                |this, _, cx| {
                    this.settings_open = false;
                    Models::cloned(cx).session.update(cx, |s, cx| s.export_all_markdown(None, cx));
                    cx.notify();
                },
                t,
                window,
                cx,
            ))
            .child(self.render_menu_button(
                MenuBtnSpec::settings("settings-jmw", "Just my words", Icon::EyeOff, Some(k_jmw)),
                |this, _, cx| {
                    this.settings_open = false;
                    Models::cloned(cx).session.update(cx, |s, cx| s.toggle_just_my_words(cx));
                    cx.notify();
                },
                t,
                window,
                cx,
            ))
            .child(ui::menu_separator(cx))
            .child(self.render_menu_button(
                MenuBtnSpec::settings("settings-customize", "Customize", Icon::Sliders, Some(k_cust)),
                |this, window, cx| {
                    this.settings_open = false;
                    Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Customize(CustomizePage::General)), window, cx));
                    cx.notify();
                },
                t,
                window,
                cx,
            ))
            .child(self.render_menu_button(
                MenuBtnSpec::settings("settings-providers", "Providers", Icon::KeyRound, None),
                |this, window, cx| {
                    this.settings_open = false;
                    Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Customize(CustomizePage::Providers)), window, cx));
                    cx.notify();
                },
                t,
                window,
                cx,
            ))
            .child(self.render_menu_button(
                MenuBtnSpec::settings("settings-minds", "Minds", Icon::Users, None),
                |this, window, cx| {
                    this.settings_open = false;
                    Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Customize(CustomizePage::Minds)), window, cx));
                    cx.notify();
                },
                t,
                window,
                cx,
            ));

        let pop = ui::popover("sidebar-settings-menu", self.settings_open, ui::Origin::BottomLeft, content, self.menu_close(cx), window, cx)?;
        // Anchored directly above the Settings row (12px bottom pad + 40px row + 6px gap = 58px).
        Some(div().absolute().left(px(12.)).bottom(px(58.)).child(pop).into_any_element())
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let models = Models::get(cx).clone();
        let vw = f32::from(window.viewport_size().width);
        let sidebar_w = 288.0f32.min(vw * 0.78);
        let sidebar_open = models.layers.read(cx).sidebar_open();

        let drawer_target = if sidebar_open { Visual::SHOWN } else { Visual::HIDDEN.with_offset(-24.0, 0.0) };
        let drawer_v = transition_visual("sidebar-drawer", drawer_target, tokens::DRAWER, window, cx);

        let mut layer = div().absolute().inset_0();

        // Transparent scrim beside the open sidebar.
        if sidebar_open {
            layer = layer.child(
                div()
                    .id("sidebar-scrim")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(sidebar_w))
                    .right_0()
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            if this.has_open_popover() {
                                this.close_popovers(window, cx);
                            } else {
                                Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(false, window, cx));
                            }
                        }),
                    ),
            );
        }

        // Drawer panel (only mounted while visible, matching CSS `visibility: hidden` after 380ms).
        if drawer_v.opacity <= 0.001 {
            self.seen.clear();
            self.leaving.clear();
        }
        if drawer_v.opacity > 0.001 {
            let now = cx.background_executor().now();
            self.track_departures(&models.library.read(cx).notes, now, t.reduced_motion);
            let (total_notes, shown_notes, root_folders, folders_by_parent, notes_by_folder) = {
                let lib = models.library.read(cx);
                let total_notes = lib.notes.len();
                let mut shown_notes = Vec::with_capacity(if self.show_all { lib.notes.len() } else { 10 });
                let mut notes_by_folder: HashMap<String, Vec<NoteMeta>> = HashMap::new();
                for n in &lib.notes {
                    match &n.folder_id {
                        None => {
                            if self.show_all || shown_notes.len() < 10 {
                                shown_notes.push(n.clone());
                            }
                        }
                        Some(fid) => {
                            notes_by_folder.entry(fid.clone()).or_default().push(n.clone());
                        }
                    }
                }
                let mut root_folders = Vec::new();
                let mut folders_by_parent: HashMap<String, Vec<Folder>> = HashMap::new();
                for f in &lib.folders {
                    match &f.parent_id {
                        None => root_folders.push(f.clone()),
                        Some(pid) => {
                            folders_by_parent.entry(pid.clone()).or_default().push(f.clone());
                        }
                    }
                }
                let shown_notes = self.with_leaving(None, shown_notes);
                for l in &self.leaving {
                    if let Some(fid) = &l.note.folder_id {
                        notes_by_folder.entry(fid.clone()).or_default();
                    }
                }
                let notes_by_folder: HashMap<String, Vec<NoteMeta>> = notes_by_folder.into_iter().map(|(fid, v)| (fid.clone(), self.with_leaving(Some(&fid), v))).collect();
                (total_notes, shown_notes, root_folders, folders_by_parent, notes_by_folder)
            };
            let find_kbd = SharedString::from(models.keymap.read(cx).label_for(AppAction::FindNote));
            let count_str = SharedString::from(total_notes.to_string());
            let drop_root = self.drag.as_ref().is_some_and(|d| d.over == Some(None));
            let boxes_list = self.boxes.clone();

            let top_actions = div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(self.render_action_row(
                    ActionRowSpec { test_id: TestId::SidebarFind, ic: Icon::Search, label: "Find or start a note", right: Some(find_kbd), height: 32.0, trailing_chevron: false },
                    |_, window, cx| {
                        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Palette), window, cx));
                    },
                    &t,
                    window,
                    cx,
                ))
                .child(self.render_action_row(
                    ActionRowSpec { test_id: TestId::SidebarNewNote, ic: Icon::Plus, label: "New note", right: None, height: 32.0, trailing_chevron: false },
                    |_, _, cx| {
                        Models::cloned(cx).session.update(cx, |s, cx| s.new_note(String::new(), cx));
                    },
                    &t,
                    window,
                    cx,
                ))
                .child(self.render_action_row(
                    ActionRowSpec { test_id: TestId::SidebarAllNotes, ic: Icon::Library, label: "All notes", right: Some(count_str), height: 32.0, trailing_chevron: false },
                    |this, _, cx| {
                        this.show_all = !this.show_all;
                        cx.notify();
                    },
                    &t,
                    window,
                    cx,
                ));

            let mut list_el = div()
                .id("sidebar-list")
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.list_scroll)
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .mt(px(27.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    canvas(
                        move |bounds, _, _| {
                            boxes_list.borrow_mut().list_root = Some(bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                );
            if drop_root {
                list_el = list_el.rounded(px(8.)).border_1().border_color(t.c.riddle_line);
            }
            for n in &shown_notes {
                list_el = list_el.child(self.render_note_row(n, &t, window, cx));
            }
            list_el = list_el.child(div().h(px(14.)).flex_none());
            for f in &root_folders {
                list_el = list_el.child(self.render_folder_tree(f, &folders_by_parent, &notes_by_folder, &t, window, cx));
            }

            if let Some(ref edit) = self.editing {
                if edit.id.is_none() {
                    list_el = list_el.child(
                        div()
                            .w_full()
                            .h(px(32.))
                            .px(px(10.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(icon_with_stroke(Icon::Folder, r(15.), Stroke::W15).text_color(t.c.graphite))
                            .child(self.render_inline_folder_input(edit, &t, cx)),
                    );
                } else {
                    list_el = list_el.child(self.render_action_row(
                        ActionRowSpec { test_id: TestId::SidebarNewFolder, ic: Icon::FolderPlus, label: "New folder", right: None, height: 32.0, trailing_chevron: false },
                        |this, window, cx| this.start_editing(None, String::new(), window, cx),
                        &t,
                        window,
                        cx,
                    ));
                }
            } else {
                list_el = list_el.child(self.render_action_row(
                    ActionRowSpec { test_id: TestId::SidebarNewFolder, ic: Icon::FolderPlus, label: "New folder", right: None, height: 32.0, trailing_chevron: false },
                    |this, window, cx| this.start_editing(None, String::new(), window, cx),
                    &t,
                    window,
                    cx,
                ));
            }

            let foot = div()
                .border_t_1()
                .border_color(t.c.rule)
                .pt(px(10.))
                .flex()
                .flex_col()
                .child(self.render_action_row(
                    ActionRowSpec { test_id: TestId::SidebarTrash, ic: Icon::Trash2, label: "Trash", right: None, height: 40.0, trailing_chevron: false },
                    |_, window, cx| {
                        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Trash), window, cx));
                    },
                    &t,
                    window,
                    cx,
                ))
                .child(self.render_action_row(
                    ActionRowSpec { test_id: TestId::SidebarSettings, ic: Icon::Settings, label: "Settings", right: None, height: 40.0, trailing_chevron: true },
                    |this, window, cx| {
                        let next = !this.settings_open;
                        this.open_settings_menu(next, window, cx);
                    },
                    &t,
                    window,
                    cx,
                ));

            let panel = div()
                .test_id(TestId::Sidebar)
                .absolute()
                .top_0()
                .bottom_0()
                .left(drawer_v.offset.x)
                .w(px(sidebar_w))
                .pt(px(79.))
                .px(px(12.))
                .pb(px(12.))
                .bg(t.c.paper)
                .opacity(drawer_v.opacity)
                .flex()
                .flex_col()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        if this.editing.is_some() {
                            this.commit_editing(cx);
                        }
                        if this.has_open_popover() {
                            this.close_popovers(window, cx);
                        }
                    }),
                )
                .child(top_actions)
                .child(list_el)
                .child(foot);

            layer = layer.child(panel);
        }

        // Transparent click-away cover when a popover is open.
        if self.has_open_popover() {
            layer = layer.child(
                div()
                    .id("sidebar-popover-dismiss")
                    .absolute()
                    .inset_0()
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.close_popovers(window, cx);
                        }),
                    ),
            );
        }

        if let Some(pop) = self.render_note_menu(&t, window, cx) {
            layer = layer.child(pop);
        }
        if let Some(pop) = self.render_folder_menu(&t, window, cx) {
            layer = layer.child(pop);
        }
        if let Some(pop) = self.render_settings_menu(&t, window, cx) {
            layer = layer.child(pop);
        }

        // Clear per-frame hitboxes after menus read the previous frame's bounds and before prepaint refills them.
        {
            let mut boxes = self.boxes.borrow_mut();
            boxes.folders.clear();
            boxes.note_more.clear();
            boxes.folder_more.clear();
        }

        // Floating drag ghost (+14, +10 from pointer).
        if let Some(ref d) = self.drag {
            let ic = match d.item.kind {
                DragKind::Folder => Icon::Folder,
                DragKind::Note => Icon::FileText,
            };
            let ghost = div()
                .absolute()
                .left(d.pos.x + px(14.))
                .top(d.pos.y + px(10.))
                .max_w(px(220.))
                .h(px(28.))
                .px(px(10.))
                .rounded(px(8.))
                .bg(t.c.paper)
                .shadow(ui::shadows(&t.shadow.drag_ghost))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(13.))
                .text_color(t.c.ink)
                .child(icon_with_stroke(ic, r(15.), Stroke::W15).text_color(t.c.graphite))
                .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(d.item.label.clone()));
            layer = layer.child(ghost);
        }

        layer
    }
}
