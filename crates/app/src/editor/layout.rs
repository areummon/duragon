//! The note's vertical rhythm (spec 1.6 and 7.2), taken from `editor.css` with its cascade, not from its intent.
//!
//! Adjacent margins collapse to the larger one, and a few rules win by specificity in ways that look accidental: a list
//! or a quote has no margin above it at the top level, so it sits flush under the block before it, as the baseline shows.
use duragon_editor::{Node, NodeType};

use super::project::Container;

/// Where a run of sibling blocks sits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ctx {
    Top,
    Quote,
    Item,
}

/// Space a block wants above it when something comes before it. `.ProseMirror > * + *` gives 18, then element rules override.
pub fn margin_top(c: &Container, ctx: Ctx) -> f32 {
    use super::project::TextRole;
    match (c, ctx) {
        (Container::Rule, _) => 28.0,
        (Container::Text { role: TextRole::Heading(_), .. }, Ctx::Top) => 30.0,
        (Container::Text { role: TextRole::Title, .. }, _) => 10.0,
        (Container::Quote(_) | Container::List { .. }, Ctx::Top) => 0.0,
        (_, Ctx::Top) => 18.0,
        (Container::List { .. }, Ctx::Item) => 4.0,
        (_, Ctx::Item) => 0.0,
        (_, Ctx::Quote) => 12.0,
    }
}

pub fn margin_bottom(c: &Container) -> f32 {
    use super::project::TextRole;
    match c {
        Container::Rule | Container::Text { role: TextRole::Title, .. } => 28.0,
        _ => 0.0,
    }
}

pub fn gap(prev: &Container, next: &Container, ctx: Ctx) -> f32 {
    margin_bottom(prev).max(margin_top(next, ctx))
}

/// The space between list items.
pub const ITEM_GAP: f32 = 4.0;

/// How tall a block is likely to be before it has been laid out, for the scroll bar and for finding what is on screen.
/// Measured heights replace it as blocks are drawn.
pub fn estimate(block: &Node, width: f32, size: f32) -> f32 {
    let line = size * 1.8;
    let text_lines = |n: &Node, w: f32, size: f32| -> f32 {
        let chars: usize = n.children().iter().map(|c| c.text().map_or(1, |t| t.chars().count())).sum();
        let per_line = (w / (size * 0.5)).max(1.0);
        ((chars as f32 / per_line).ceil()).max(1.0)
    };
    match block.ty() {
        NodeType::Title => 39.0 * 1.15 * text_lines(block, width, 39.0),
        NodeType::Heading(l) => {
            let (em, _, _) = super::project::heading_metrics(l.get());
            size * em * 1.3 * text_lines(block, width, size * em)
        }
        NodeType::Paragraph => line * text_lines(block, width, size),
        NodeType::CodeBlock { .. } => {
            let lines = block.children().iter().filter_map(|c| c.text()).map(|t| t.lines().count().max(1)).sum::<usize>().max(1);
            lines as f32 * 13.5 * 1.6 + 32.0
        }
        NodeType::HorizontalRule => 1.0,
        NodeType::Blockquote => block.children().iter().map(|c| estimate(c, width - 20.0, size) + 12.0).sum::<f32>().max(line),
        NodeType::BulletList | NodeType::OrderedList { .. } => {
            block.children().iter().map(|i| i.children().iter().map(|c| estimate(c, width - size * 1.5, size)).sum::<f32>() + ITEM_GAP).sum::<f32>().max(line)
        }
        _ => 0.0,
    }
}
