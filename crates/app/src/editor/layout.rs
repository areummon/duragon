//! The note's vertical rhythm, following greene.sh's baseline grid and book-style paragraphs.
//!
//! Adjacent margins collapse to the larger one, except consecutive top-level paragraphs which sit
//! flush (`gap == 0.0`) with a first-line indent instead of a vertical gap.
use duragon_editor::{Node, NodeType};

use super::project::Container;

/// Base line height ratio (`1.45` -> `27.55px` at `19px`).
pub const LINE_HEIGHT: f32 = 1.45;

/// Baseline unit in pixels at default 19px text size.
const LINE: f32 = 26.0;

/// Vertical gap between consecutive top-level paragraphs.
const PARA_GAP: f32 = 14.0;

/// Where a run of sibling blocks sits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ctx {
    Top,
    Quote,
    Item,
}

/// Space a block wants above it when something comes before it.
pub fn margin_top(c: &Container, ctx: Ctx) -> f32 {
    use super::project::TextRole;
    match (c, ctx) {
        (Container::Text { role: TextRole::Title, .. }, _) => 0.0,
        (Container::Rule, _) => LINE * 1.5,
        (Container::Text { role: TextRole::Heading(1 | 2), .. }, Ctx::Top) => LINE * 2.0,
        (Container::Text { role: TextRole::Heading(_), .. }, Ctx::Top) => LINE,
        (_, Ctx::Top) => LINE,
        (Container::List { .. }, Ctx::Item) => 4.0,
        (_, Ctx::Item) => 0.0,
        (_, Ctx::Quote) => 12.0,
    }
}

pub fn margin_bottom(c: &Container) -> f32 {
    use super::project::TextRole;
    match c {
        Container::Text { role: TextRole::Title, .. } => 36.0,
        Container::Text { role: TextRole::Heading(_), .. } => LINE,
        Container::Rule => LINE * 1.5,
        Container::Code { .. } | Container::Quote(_) | Container::List { .. } => LINE,
        _ => 0.0,
    }
}

pub fn gap(prev: &Container, next: &Container, ctx: Ctx) -> f32 {
    use super::project::TextRole;
    if ctx == Ctx::Top
        && matches!(prev, Container::Text { role: TextRole::Paragraph, .. })
        && matches!(next, Container::Text { role: TextRole::Paragraph, .. })
    {
        return PARA_GAP;
    }
    margin_bottom(prev).max(margin_top(next, ctx))
}

/// The space between list items.
pub const ITEM_GAP: f32 = 4.0;

/// How tall a block is likely to be before it has been laid out, for the scroll bar and for finding what is on screen.
/// Measured heights replace it as blocks are drawn.
pub fn estimate(block: &Node, width: f32, size: f32) -> f32 {
    let line = size * LINE_HEIGHT;
    let text_lines = |n: &Node, w: f32, size: f32| -> f32 {
        let chars: usize = n.children().iter().map(|c| c.text().map_or(1, |t| t.chars().count())).sum();
        let per_line = (w / (size * 0.5)).max(1.0);
        ((chars as f32 / per_line).ceil()).max(1.0)
    };
    match block.ty() {
        NodeType::Title => super::project::TITLE_SIZE * 1.2 * text_lines(block, width, super::project::TITLE_SIZE),
        NodeType::Heading(l) => {
            let (em, _, _) = super::project::heading_metrics(l.get());
            let base = size * em * LINE_HEIGHT * text_lines(block, width, size * em);
            if l.get() == 1 { base + 2.0 * line } else { base }
        }
        NodeType::Paragraph => line * text_lines(block, width, size),
        NodeType::CodeBlock { .. } => {
            let lines = block.children().iter().filter_map(|c| c.text()).map(|t| t.lines().count().max(1)).sum::<usize>().max(1);
            lines as f32 * (size * 0.95) * LINE_HEIGHT + 28.0
        }
        NodeType::HorizontalRule => 24.0,
        NodeType::Blockquote => block.children().iter().map(|c| estimate(c, (width - 48.0).max(1.0), size) + 12.0).sum::<f32>().max(line),
        NodeType::BulletList | NodeType::OrderedList { .. } => {
            block.children().iter().map(|i| i.children().iter().map(|c| estimate(c, width - size * 1.5, size)).sum::<f32>() + ITEM_GAP).sum::<f32>().max(line)
        }
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::project::TextRole;

    fn para() -> Container {
        Container::Text { leaf: 0, role: TextRole::Paragraph }
    }

    fn heading(level: u8) -> Container {
        Container::Text { leaf: 0, role: TextRole::Heading(level) }
    }

    #[test]
    fn consecutive_paragraphs_use_para_gap_while_other_blocks_use_baseline_grid() {
        let title = Container::Text { leaf: 0, role: TextRole::Title };
        assert_eq!(gap(&para(), &para(), Ctx::Top), PARA_GAP);
        assert_eq!(gap(&title, &para(), Ctx::Top), 36.0);
        assert_eq!(gap(&heading(1), &para(), Ctx::Top), LINE);
        assert_eq!(gap(&para(), &heading(1), Ctx::Top), LINE * 2.0);
        assert_eq!(gap(&para(), &heading(2), Ctx::Top), LINE * 2.0);
        assert_eq!(gap(&para(), &heading(3), Ctx::Top), LINE);
        assert_eq!(gap(&para(), &Container::Rule, Ctx::Top), LINE * 1.5);
        assert_eq!(gap(&Container::Rule, &para(), Ctx::Top), LINE * 1.5);
        assert_eq!(gap(&para(), &para(), Ctx::Quote), 12.0);
        assert_eq!(gap(&para(), &para(), Ctx::Item), 0.0);
    }
}
