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
        Container::Image { .. } => LINE,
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
            // 14px top/bottom padding + 1.5px top/bottom border = 31px chrome.
            lines as f32 * (size * 0.95) * LINE_HEIGHT + 31.0
        }
        NodeType::HorizontalRule => 24.0,
        NodeType::Image { w, h, .. } => super::images::display_size(*w, *h, width).1,
        NodeType::Blockquote => block.children().iter().map(|c| estimate(c, (width - 48.0).max(1.0), size) + 12.0).sum::<f32>().max(line),
        NodeType::BulletList | NodeType::OrderedList { .. } => {
            block.children().iter().map(|i| i.children().iter().map(|c| estimate(c, width - size * 1.5, size)).sum::<f32>() + ITEM_GAP).sum::<f32>().max(line)
        }
        _ => 0.0,
    }
}

/// Estimated vertical offset (in pixels) of a byte position `local_offset` inside `block`
/// (measured from `block`'s content start, after its opening token). Used to place margin threads
/// anchored inside tall virtualized offscreen blocks (such as multi-line code blocks) near their
/// real line before that block enters the viewport.
pub fn estimate_pos_offset(block: &Node, local_offset: u32, width: f32, size: f32) -> f32 {
    let mut rem = local_offset as usize;
    match block.ty() {
        NodeType::CodeBlock { .. } => {
            let mut newlines = 0usize;
            for child in block.children() {
                if rem == 0 {
                    break;
                }
                if let Some(t) = child.text() {
                    let take = rem.min(t.len());
                    let mut end = take;
                    while end > 0 && !t.is_char_boundary(end) {
                        end -= 1;
                    }
                    newlines += t[..end].bytes().filter(|&b| b == b'\n').count();
                    rem = rem.saturating_sub(t.len());
                } else {
                    rem = rem.saturating_sub(child.size() as usize);
                }
            }
            15.5 + newlines as f32 * (size * 0.95) * LINE_HEIGHT
        }
        NodeType::Paragraph | NodeType::Heading(_) | NodeType::Title => {
            let text_size = match block.ty() {
                NodeType::Title => super::project::TITLE_SIZE,
                NodeType::Heading(l) => size * super::project::heading_metrics(l.get()).0,
                _ => size,
            };
            let line_h = match block.ty() {
                NodeType::Title => text_size * 1.2,
                _ => text_size * LINE_HEIGHT,
            };
            let per_line = (width / (text_size * 0.5)).max(1.0);
            let mut chars = 0usize;
            let mut hard_breaks = 0usize;
            for child in block.children() {
                if rem == 0 {
                    break;
                }
                if let Some(t) = child.text() {
                    let take = rem.min(t.len());
                    let mut end = take;
                    while end > 0 && !t.is_char_boundary(end) {
                        end -= 1;
                    }
                    chars += t[..end].chars().count();
                    rem = rem.saturating_sub(t.len());
                } else {
                    if matches!(child.ty(), NodeType::HardBreak) {
                        hard_breaks += 1;
                    }
                    rem = rem.saturating_sub(child.size() as usize);
                }
            }
            let wrapped_lines = (chars as f32 / per_line).floor() + hard_breaks as f32;
            wrapped_lines * line_h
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
    fn a_tall_image_is_estimated_at_its_capped_height() {
        let tall = Node::leaf(NodeType::Image { id: "a".into(), ext: "png".into(), alt: "".into(), w: 600, h: 2000 });
        assert_eq!(estimate(&tall, 800.0, 16.0), super::super::images::MAX_HEIGHT);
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
        let pic = Container::Image { id: "a".into(), ext: "png".into(), alt: "".into(), w: 10, h: 10, rel_pos: 0 };
        assert_eq!(gap(&para(), &pic, Ctx::Top), LINE);
        assert_eq!(gap(&pic, &para(), Ctx::Top), LINE);
        assert_eq!(gap(&para(), &para(), Ctx::Quote), 12.0);
        assert_eq!(gap(&para(), &para(), Ctx::Item), 0.0);
    }
}
