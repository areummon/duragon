//! Pure decoration computation.
//!
//! Decorations are computed separately from `Node` so live widgets (inline answers, marks, thread cards)
//! can never enter the document tree or be serialized into note JSON.
use std::ops::Range;
use std::sync::Arc;

use crate::anchors::{AnchorKind, AnchorRequest, AnchorStatus, Anchors};
use crate::find::FindState;
use crate::pos::Pos;
use crate::state::EditorState;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum InlineStyle {
    Selection,
    FindMatch,
    FindCurrent,
    SelPin,
    ReadingTarget,
    Anchor {
        thread: Arc<str>,
        state: AnchorStatus,
        active: bool,
        kind: AnchorKind,
        fresh: bool,
    },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct InlineDeco {
    pub range: Range<Pos>,
    pub style: InlineStyle,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum WidgetKey {
    QMark(Arc<str>),
    ThreadCard(Arc<str>),
    InlineAnswer(Arc<str>),
}

impl WidgetKey {
    pub fn snap_name(&self) -> String {
        match self {
            Self::QMark(id) => format!("q-mark:{id}"),
            Self::ThreadCard(id) => format!("thread-card:{id}"),
            Self::InlineAnswer(id) => format!("inline-answer:{id}"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    Inline,
    AfterTopLevel(usize),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum WidgetKind {
    QMark(Arc<str>),
    ThreadCard(Arc<str>),
    InlineAnswer(Arc<str>),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Widget {
    pub key: WidgetKey,
    pub at: Pos,
    pub slot: Slot,
    pub kind: WidgetKind,
}

pub struct DecoInputs<'a> {
    pub state: &'a EditorState,
    pub find: &'a FindState,
    pub anchors: &'a Anchors,
    pub threads: &'a [AnchorRequest],
    pub open_thread: Option<&'a str>,
    pub hover_thread: Option<&'a str>,
    pub fresh_threads: &'a [Arc<str>],
    pub reading_targets: &'a [Range<Pos>],
    pub marks_mode: bool,
    pub just_my_words: bool,
    pub sel_pin: Option<Range<Pos>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decorations {
    pub inline: Vec<InlineDeco>,
    pub widgets: Vec<Widget>,
}

impl Decorations {
    pub fn compute(i: &DecoInputs<'_>) -> Self {
        let doc = &i.state.doc;
        let doc_size = doc.content_size();
        let sel_empty = i.state.selection.is_empty(doc);
        let inline_cap = i.find.matches.len()
            + usize::from(i.sel_pin.is_some() || !sel_empty)
            + if i.just_my_words { 0 } else { i.reading_targets.len() + i.threads.len() };
        let mut inline = Vec::with_capacity(inline_cap);
        let mut widgets = Vec::new();

        // Find matches.
        for (idx, m) in i.find.matches.iter().enumerate() {
            let style = if i.find.index == Some(idx) {
                InlineStyle::FindCurrent
            } else {
                InlineStyle::FindMatch
            };
            inline.push(InlineDeco { range: m.clone(), style });
        }

        // Selection or Ask selection pin.
        if let Some(pin) = &i.sel_pin {
            if pin.start < pin.end && pin.end.get() <= doc_size {
                inline.push(InlineDeco { range: pin.clone(), style: InlineStyle::SelPin });
            }
        } else if !sel_empty {
            inline.push(InlineDeco {
                range: i.state.selection.from(doc)..i.state.selection.to(doc),
                style: InlineStyle::Selection,
            });
        }

        // Just my words hides every AI decoration and widget.
        if i.just_my_words {
            return Self { inline, widgets };
        }

        // Reading-along active paragraph highlights.
        for r in i.reading_targets {
            if r.start < r.end && r.end.get() <= doc_size {
                inline.push(InlineDeco { range: r.clone(), style: InlineStyle::ReadingTarget });
            }
        }

        // Anchored threads and their widgets.
        for req in i.threads {
            let Some(r) = i.anchors.range(&req.thread) else {
                continue;
            };
            if r.start >= r.end || r.end.get() > doc_size {
                continue;
            }
            let active = i.open_thread == Some(req.thread.as_ref()) || i.hover_thread == Some(req.thread.as_ref());
            let fresh = i.fresh_threads.iter().any(|f| f == &req.thread);
            inline.push(InlineDeco {
                range: r.clone(),
                style: InlineStyle::Anchor {
                    thread: req.thread.clone(),
                    state: req.status,
                    active,
                    kind: req.kind,
                    fresh,
                },
            });

            let p = r.end.get().saturating_sub(1);
            let (top_idx, block_start) = doc.top_level_at(Pos::new(p));
            let block_end = if p > block_start.get() {
                Pos::new(block_start.get() + doc.child(top_idx).size())
            } else {
                r.end
            };

            if req.kind == AnchorKind::Reply {
                widgets.push(Widget {
                    key: WidgetKey::InlineAnswer(req.thread.clone()),
                    at: block_end,
                    slot: Slot::AfterTopLevel(top_idx),
                    kind: WidgetKind::InlineAnswer(req.thread.clone()),
                });
            } else if i.marks_mode {
                widgets.push(Widget {
                    key: WidgetKey::QMark(req.thread.clone()),
                    at: r.end,
                    slot: Slot::Inline,
                    kind: WidgetKind::QMark(req.thread.clone()),
                });
                if i.open_thread == Some(req.thread.as_ref()) {
                    widgets.push(Widget {
                        key: WidgetKey::ThreadCard(req.thread.clone()),
                        at: block_end,
                        slot: Slot::AfterTopLevel(top_idx),
                        kind: WidgetKind::ThreadCard(req.thread.clone()),
                    });
                }
            }
        }

        Self { inline, widgets }
    }
}
