//! Where the frame's leaves are. `EditorElement` writes it while it prepaints, and everything that needs pixels reads it
//! in the same frame: painting, hit-testing, caret placement, IME bounds. Only leaves that were prepainted are here.
use std::collections::HashMap;
use std::ops::Range;

use duragon_editor::{Assoc, BlockKey, Pos};
use gpui_kit::base::text::editor_host::{Caret, LeafGeometry};
use gpui_kit::{point, px, size, Bounds, Pixels, Point};

use super::leafmap::LeafMap;
use super::tracked::TrackedGeometry;

/// One leaf's geometry, from gpui-base for paragraph and code text and from our own text for the tracked kind.
#[derive(Clone)]
pub enum LeafGeo {
    Host(LeafGeometry),
    Tracked(TrackedGeometry),
}

impl LeafGeo {
    pub fn bounds(&self) -> Bounds<Pixels> {
        match self {
            LeafGeo::Host(g) => g.bounds(),
            LeafGeo::Tracked(g) => g.bounds(),
        }
    }

    /// The leaf's length in bytes, atoms included.
    pub fn len(&self) -> usize {
        match self {
            LeafGeo::Host(g) => g.len(),
            LeafGeo::Tracked(g) => g.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn line_height(&self) -> Pixels {
        match self {
            LeafGeo::Host(g) => g.line_height(),
            LeafGeo::Tracked(g) => g.line_height(),
        }
    }

    pub fn caret_height(&self) -> Pixels {
        match self {
            LeafGeo::Host(g) => g.caret_height(),
            LeafGeo::Tracked(g) => g.caret_height(),
        }
    }

    /// The top of the line box a caret at leaf byte `index` sits on. The caret box starts `caret_pad` lower.
    pub fn position_for_index(&self, index: usize) -> Point<Pixels> {
        match self {
            LeafGeo::Host(g) => g.position_for_index(index),
            LeafGeo::Tracked(g) => g.position_for_index(index),
        }
    }

    /// The byte index of the caret position nearest `at`.
    pub fn index_for_position(&self, at: Point<Pixels>) -> usize {
        match self {
            LeafGeo::Host(g) => g.index_for_position(at),
            LeafGeo::Tracked(g) => g.index_for_position(at),
        }
    }

    /// One rectangle per visual line that `range` touches, each the height of a caret.
    pub fn line_rects(&self, text: &str, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        match self {
            LeafGeo::Tracked(g) => g.line_rects(range),
            LeafGeo::Host(g) => {
                // Walk the range one character at a time. A character that ends a visual line has its right edge at
                // the upstream caret, which `position_for_index` would put on the next line.
                let height = g.caret_height();
                let mut rects: Vec<Bounds<Pixels>> = Vec::new();
                let end = range.end.min(g.len());
                let mut at = range.start.min(end);
                while at < end {
                    let next = (at + text[at..].chars().next().map_or(1, char::len_utf8)).min(end);
                    let left = g.position_for_caret(Caret::new(at));
                    let right = g.position_for_caret(Caret::upstream(next));
                    if (right.y - left.y).abs() < px(1.) {
                        match rects.last_mut() {
                            Some(last) if (last.origin.y - left.y).abs() < px(1.) && (last.right() - left.x).abs() < px(0.75) => {
                                last.size.width = right.x - last.origin.x;
                            }
                            _ => rects.push(Bounds::new(point(left.x, left.y), size((right.x - left.x).max(px(0.)), height))),
                        }
                    }
                    at = next;
                }
                let pad = self.caret_pad();
                for r in &mut rects {
                    r.origin.y += pad;
                }
                rects
            }
        }
    }

    /// The gap between a line box's top and its caret box: the leading, split above and below.
    pub fn caret_pad(&self) -> Pixels {
        (self.line_height() - self.caret_height()) / 2.
    }
}

/// A leaf in a frame, with the map from its bytes to the document.
pub struct FrameLeaf {
    pub geo: LeafGeo,
    pub map: LeafMap,
    pub block: BlockKey,
    pub text: std::sync::Arc<str>,
}

#[derive(Default)]
pub struct FrameGeometry {
    pub leaves: HashMap<u64, FrameLeaf>,
    /// The bounds of each rendered top-level block.
    pub blocks: Vec<(BlockKey, Bounds<Pixels>)>,
}

impl FrameGeometry {
    pub fn leaf_at_pos(&self, p: Pos) -> Option<&FrameLeaf> {
        self.leaves.values().find(|l| l.map.contains(p))
    }

    /// The document position nearest a window point, over the leaves that were laid out.
    pub fn pos_at(&self, at: Point<Pixels>) -> Option<Pos> {
        let dist = |b: Bounds<Pixels>| {
            let dy = if at.y < b.top() { b.top() - at.y } else if at.y > b.bottom() { at.y - b.bottom() } else { px(0.) };
            let dx = if at.x < b.left() { b.left() - at.x } else if at.x > b.right() { at.x - b.right() } else { px(0.) };
            (dy, dx)
        };
        let leaf = self.leaves.values().min_by(|a, b| dist(a.geo.bounds()).partial_cmp(&dist(b.geo.bounds())).unwrap_or(std::cmp::Ordering::Equal))?;
        Some(leaf.map.to_pos(leaf.geo.index_for_position(at), Assoc::Before))
    }

    /// The caret rectangle at a position, if its leaf is on screen.
    pub fn caret(&self, p: Pos) -> Option<Bounds<Pixels>> {
        let leaf = self.leaf_at_pos(p)?;
        let top = leaf.geo.position_for_index(leaf.map.to_byte(p));
        Some(Bounds::new(point(top.x, top.y + leaf.geo.caret_pad()), size(px(1.), leaf.geo.caret_height())))
    }

    /// The rectangles of a document range, one per visual line, across the leaves that are on screen.
    pub fn line_rects(&self, r: Range<Pos>) -> Vec<Bounds<Pixels>> {
        let mut leaves: Vec<&FrameLeaf> = self.leaves.values().filter(|l| l.map.start() < r.end && l.map.end() > r.start).collect();
        leaves.sort_by_key(|l| l.map.start());
        leaves.into_iter().flat_map(|l| l.geo.line_rects(&l.text, l.map.to_byte(r.start.max(l.map.start()))..l.map.to_byte(r.end.min(l.map.end())))).collect()
    }
}
