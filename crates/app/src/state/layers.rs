//! The single owner of which surfaces are open and in what order (design 3.3, spec 4.1 & 8.2).
//!
//! Modals, the sidebar, chat, tell card, find bar and thread folds all open and close through `Layers`.
//! Escape pops the newest layer. The focus that layer displaced is remembered here; `Workspace` hands it back
//! only if closing left focus nowhere usable (`escape.ts` `giveBack`).
use std::time::{Duration, Instant};

use gpui_kit::{Context, EventEmitter, FocusHandle, Window};

const FOCUS_DEBT_TTL: Duration = Duration::from_secs(1);

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Layer {
    Modal(Modal),
    Sidebar(SidebarMode),
    Chat,
    TellCard,
    FindBar,
    ThreadFold(String),
}

impl Layer {
    /// Stable name for `AppSnapshot.layers`.
    pub fn snap_name(&self) -> String {
        match self {
            Layer::Modal(m) => format!("modal:{}", m.snap_name()),
            Layer::Sidebar(SidebarMode::Pinned) => "sidebar:pinned".into(),
            Layer::Sidebar(SidebarMode::Peek) => "sidebar:peek".into(),
            Layer::Chat => "chat".into(),
            Layer::TellCard => "tell-card".into(),
            Layer::FindBar => "find-bar".into(),
            Layer::ThreadFold(id) => format!("thread-fold:{id}"),
        }
    }

    /// Whether two layers occupy the same slot (e.g., `Sidebar(Peek)` and `Sidebar(Pinned)`).
    fn same_slot(&self, other: &Self) -> bool {
        match (self, other) {
            (Layer::Modal(a), Layer::Modal(b)) => a.same_slot(b),
            (Layer::Sidebar(_), Layer::Sidebar(_)) => true,
            (Layer::Chat, Layer::Chat) => true,
            (Layer::TellCard, Layer::TellCard) => true,
            (Layer::FindBar, Layer::FindBar) => true,
            (Layer::ThreadFold(a), Layer::ThreadFold(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Modal {
    Palette,
    Trash,
    History,
    Customize(CustomizePage),
    Mind(MindTarget),
    ThreadFull(String),
    Drawing(String),
}

impl Modal {
    pub fn snap_name(&self) -> String {
        match self {
            Modal::Palette => "palette".into(),
            Modal::Trash => "trash".into(),
            Modal::History => "history".into(),
            Modal::Customize(p) => format!("customize:{}", p.as_str()),
            Modal::Mind(_) => "mind".into(),
            Modal::ThreadFull(id) => format!("thread:{id}"),
            Modal::Drawing(id) => format!("drawing:{id}"),
        }
    }

    fn same_slot(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CustomizePage {
    #[default]
    General,
    Appearance,
    Providers,
    Keyboard,
    Minds,
    About,
    Voice,
    Help,
}

impl CustomizePage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Providers => "providers",
            Self::Keyboard => "keyboard",
            Self::Minds => "minds",
            Self::About => "about",
            Self::Voice => "voice",
            Self::Help => "help",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum MindTarget {
    Edit(String),
    New { assign: bool },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SidebarMode {
    Pinned,
    Peek,
}

impl SidebarMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::Peek => "peek",
        }
    }
}

#[derive(Clone, Debug)]
pub enum LayersEvent {
    Opened(Layer),
    Closed(Layer),
}

#[derive(Default)]
pub struct Layers {
    /// Oldest first, newest last. Each entry keeps the focus handle active when it opened.
    stack: Vec<(Layer, Option<FocusHandle>)>,
    /// What had focus when the newest closed layer opened, owed to the workspace if focus ends up lost soon after.
    pending_focus: Option<(Instant, Option<FocusHandle>)>,
}

impl EventEmitter<LayersEvent> for Layers {}

impl Layers {
    /// The focus a recent close owes back: `Some(handle)` is where it was, `Some(None)` that it had no record.
    /// Empty once the close is older than an exit animation, so a later unrelated blur is left alone.
    pub fn take_pending_focus(&mut self) -> Option<Option<FocusHandle>> {
        let (closed_at, handle) = self.pending_focus.take()?;
        (closed_at.elapsed() < FOCUS_DEBT_TTL).then_some(handle)
    }

    /// Seeds the sidebar as pinned at startup (before a window exists).
    pub(super) fn seed_sidebar_pinned(&mut self, cx: &mut Context<Self>) {
        if self.sidebar().is_none() {
            self.stack.push((Layer::Sidebar(SidebarMode::Pinned), None));
            cx.notify();
        }
    }

    /// Opens `layer`. Idempotent: if an equivalent slot is already open, refreshes its payload in place
    /// (e.g. changing Customize page or promoting Peek to Pinned). Records current focus for handing back on close.
    pub fn open(&mut self, layer: Layer, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((existing, _)) = self.stack.iter_mut().find(|(l, _)| l.same_slot(&layer)) {
            if *existing != layer {
                *existing = layer.clone();
                cx.emit(LayersEvent::Opened(layer));
                cx.notify();
            }
            return;
        }
        let saved = window.focused(cx);
        self.stack.push((layer.clone(), saved));
        cx.emit(LayersEvent::Opened(layer));
        cx.notify();
    }

    /// Closes every layer matching `pred`, newest first, remembering the focus of the newest closed entry.
    pub fn close(&mut self, pred: impl Fn(&Layer) -> bool, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut closed = Vec::new();
        let mut restore: Option<FocusHandle> = None;
        let mut i = self.stack.len();
        while i > 0 {
            i -= 1;
            if pred(&self.stack[i].0) {
                let (layer, saved) = self.stack.remove(i);
                if restore.is_none() {
                    restore = saved;
                }
                closed.push(layer);
            }
        }
        if closed.is_empty() {
            return false;
        }
        for layer in closed {
            cx.emit(LayersEvent::Closed(layer));
        }
        self.pending_focus = Some((Instant::now(), restore));
        cx.notify();
        true
    }

    /// Removes every layer matching `pred` without touching focus, for state changes that happen with no
    /// window in hand (a thread resolving, a note switch). Returns whether anything closed.
    pub fn drop_where(&mut self, pred: impl Fn(&Layer) -> bool, cx: &mut Context<Self>) -> bool {
        let mut closed = Vec::new();
        self.stack.retain(|(layer, _)| {
            let hit = pred(layer);
            if hit {
                closed.push(layer.clone());
            }
            !hit
        });
        if closed.is_empty() {
            return false;
        }
        for layer in closed.into_iter().rev() {
            cx.emit(LayersEvent::Closed(layer));
        }
        cx.notify();
        true
    }

    /// Spec 8.1 dispatch rule: a modal toggle does nothing while another modal is on top,
    /// except closing its own modal. Returns whether the toggle acted.
    pub fn toggle_modal(&mut self, modal: Modal, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(top) = self.top_modal() {
            if top.same_slot(&modal) {
                return self.close(|l| matches!(l, Layer::Modal(m) if m.same_slot(&modal)), window, cx);
            }
            return false;
        }
        self.open(Layer::Modal(modal), window, cx);
        true
    }

    /// Pops the newest layer. Returns `true` if a layer was closed.
    pub fn close_top(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((layer, saved)) = self.stack.pop() else {
            return false;
        };
        cx.emit(LayersEvent::Closed(layer));
        self.pending_focus = Some((Instant::now(), saved));
        cx.notify();
        true
    }

    /// The newest open modal, if any.
    pub fn top_modal(&self) -> Option<&Modal> {
        self.stack.iter().rev().find_map(|(l, _)| match l {
            Layer::Modal(m) => Some(m),
            _ => None,
        })
    }

    pub fn is_open(&self, layer: &Layer) -> bool {
        self.stack.iter().any(|(l, _)| l == layer)
    }

    pub fn has(&self, pred: impl Fn(&Layer) -> bool) -> bool {
        self.stack.iter().any(|(l, _)| pred(l))
    }

    pub fn sidebar(&self) -> Option<SidebarMode> {
        self.stack.iter().rev().find_map(|(l, _)| match l {
            Layer::Sidebar(mode) => Some(*mode),
            _ => None,
        })
    }

    pub fn sidebar_open(&self) -> bool {
        self.sidebar().is_some()
    }

    pub fn chat_open(&self) -> bool {
        self.is_open(&Layer::Chat)
    }

    /// Whether an overlay hides the vim mode pill (spec 4.1: sidebar or any modal).
    pub fn overlay_open(&self) -> bool {
        self.stack.iter().any(|(l, _)| matches!(l, Layer::Sidebar(_) | Layer::Modal(_)))
    }

    pub fn stack(&self) -> impl Iterator<Item = &Layer> {
        self.stack.iter().map(|(l, _)| l)
    }

    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }
}
