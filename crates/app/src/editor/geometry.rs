//! Where the frame's leaves are. `EditorElement` writes it while it prepaints, and everything that needs pixels reads it
//! in the same frame: painting, hit-testing, caret placement, IME bounds. Only leaves that were prepainted are here.
use std::collections::HashMap;
use std::ops::Range;

use duragon_editor::{Assoc, BlockKey, Pos};
use gpui_kit::base::text::editor_host::{Caret, LeafGeometry};
use gpui_kit::{point, px, size, Bounds, Pixels, Point, WrappedLineLayout};

use super::leafmap::LeafMap;

/// One leaf's geometry from gpui-base's `editor_host`.
#[derive(Clone)]
pub struct LeafGeo(pub LeafGeometry);

impl LeafGeo {
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.0.bounds()
    }

    /// The leaf's length in bytes, atoms included.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn line_height(&self) -> Pixels {
        self.0.line_height()
    }

    pub fn caret_height(&self) -> Pixels {
        self.0.caret_height()
    }

    /// The top of the line box a caret at leaf byte `index` sits on. The caret box starts `caret_pad` lower.
    /// Uses downstream affinity (`Caret::new`) so soft-wrap boundaries land at the start of the wrapped row.
    pub fn position_for_index(&self, index: usize) -> Point<Pixels> {
        self.0.position_for_caret(Caret::new(index))
    }

    /// The byte index of the caret position nearest `at`.
    pub fn index_for_position(&self, at: Point<Pixels>) -> usize {
        self.0.index_for_position(at)
    }

    /// One rectangle per visual line that `range` touches, each the height of a caret.
    pub fn line_rects(&self, text: &str, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let g = &self.0;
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

/// Same-frame anchor position for `MarginLayer` (`src/lib/state/threads.svelte.ts:Geometry`, spec 7.11).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchorGeometry {
    pub top: Pixels,
    pub start_x: Pixels,
    pub start_y: Pixels,
    pub end_x: Pixels,
    pub end_y: Pixels,
}

#[derive(Default)]
pub struct FrameGeometry {
    pub leaves: HashMap<u64, FrameLeaf>,
    /// The bounds of each rendered top-level block.
    pub blocks: Vec<(BlockKey, Bounds<Pixels>)>,
    /// Window origin of `EditorElement` when `leaves` was populated, so callers can convert
    /// window coordinates to editor-local coordinates even when `NoteEditor` is cached across scrolls.
    pub origin: Option<Point<Pixels>>,
}

impl FrameGeometry {
    pub fn leaf_at_pos(&self, p: Pos) -> Option<&FrameLeaf> {
        self.leaves.values().find(|l| l.map.contains(p))
    }

    /// The document position nearest a window point, over the leaves that were laid out.
    /// Uses `WrappedLineLayout::row_for_y` to clamp `y` to the center of the hit row so
    /// `gpui-base`'s `editor_host.rs:775` division rounding cannot slip rows.
    pub fn pos_at(&self, at: Point<Pixels>) -> Option<Pos> {
        let dist = |b: Bounds<Pixels>| {
            let dy = if at.y < b.top() { b.top() - at.y } else if at.y > b.bottom() { at.y - b.bottom() } else { px(0.) };
            let dx = if at.x < b.left() { b.left() - at.x } else if at.x > b.right() { at.x - b.right() } else { px(0.) };
            (dy, dx)
        };
        let leaf = self.leaves.values().min_by(|a, b| dist(a.geo.bounds()).partial_cmp(&dist(b.geo.bounds())).unwrap_or(std::cmp::Ordering::Equal))?;
        Some(self.pos_in_leaf(leaf, at))
    }

    fn pos_in_leaf(&self, leaf: &FrameLeaf, at: Point<Pixels>) -> Pos {
        let bounds = leaf.geo.bounds();
        let lh = leaf.geo.line_height();
        let total_rows = WrappedLineLayout::row_for_y((bounds.size.height - px(0.5)).max(px(0.)), lh) + 1;
        let clamped_y = (at.y - bounds.top()).clamp(px(0.), (bounds.size.height - px(0.5)).max(px(0.)));
        let row = WrappedLineLayout::row_for_y(clamped_y, lh).min(total_rows.saturating_sub(1));
        let probe = point(at.x, bounds.top() + lh * (row as f32 + 0.5));
        let byte = leaf.geo.index_for_position(probe);
        leaf.map.to_pos(byte, Assoc::Before)
    }

    /// Moves one visual line up (`dir < 0`) or down (`dir > 0`) from `pos`, preserving `goal_x`.
    /// Uses `WrappedLineLayout::row_for_y` for wrapped-line row indexing.
    pub fn move_vertical(&self, pos: Pos, dir: i32, goal_x: Option<Pixels>) -> Option<(Pos, Pixels)> {
        let leaf = self.leaf_at_pos(pos)?;
        let caret_top = leaf.geo.position_for_index(leaf.map.to_byte(pos));
        let x = goal_x.unwrap_or(caret_top.x);
        let bounds = leaf.geo.bounds();
        let lh = leaf.geo.line_height();
        let row = WrappedLineLayout::row_for_y((caret_top.y - bounds.top()).max(px(0.)), lh);
        let total_rows = WrappedLineLayout::row_for_y((bounds.size.height - px(0.5)).max(px(0.)), lh) + 1;

        if dir < 0 {
            if row > 0 {
                let probe = point(x, bounds.top() + lh * ((row - 1) as f32 + 0.5));
                return Some((self.pos_in_leaf(leaf, probe), x));
            }
            let mut leaves: Vec<&FrameLeaf> = self.leaves.values().collect();
            leaves.sort_by_key(|l| l.map.start());
            let idx = leaves.iter().position(|l| l.map.start() == leaf.map.start())?;
            if idx == 0 {
                return None;
            }
            let prev = leaves[idx - 1];
            let pb = prev.geo.bounds();
            let plh = prev.geo.line_height();
            let probe = point(x, (pb.bottom() - plh * 0.5).max(pb.top()));
            return Some((self.pos_in_leaf(prev, probe), x));
        }

        if row + 1 < total_rows {
            let probe = point(x, bounds.top() + lh * ((row + 1) as f32 + 0.5));
            return Some((self.pos_in_leaf(leaf, probe), x));
        }
        let mut leaves: Vec<&FrameLeaf> = self.leaves.values().collect();
        leaves.sort_by_key(|l| l.map.start());
        let idx = leaves.iter().position(|l| l.map.start() == leaf.map.start())?;
        let next = leaves.get(idx + 1)?;
        let nb = next.geo.bounds();
        let nlh = next.geo.line_height();
        let probe = point(x, nb.top() + nlh * 0.5);
        Some((self.pos_in_leaf(next, probe), x))
    }

    /// Start (`end = false`) or end (`end = true`) of the visual row containing `pos`.
    pub fn visual_line_edge(&self, pos: Pos, end: bool) -> Option<Pos> {
        let leaf = self.leaf_at_pos(pos)?;
        let caret_top = leaf.geo.position_for_index(leaf.map.to_byte(pos));
        let bounds = leaf.geo.bounds();
        let lh = leaf.geo.line_height();
        let row = WrappedLineLayout::row_for_y((caret_top.y - bounds.top()).max(px(0.)), lh);
        let y = bounds.top() + lh * (row as f32 + 0.5);
        let x = if end { bounds.right() + px(1000.) } else { bounds.left() - px(1000.) };
        Some(self.pos_in_leaf(leaf, point(x, y)))
    }

    /// The caret rectangle at a position, if its leaf is on screen.
    pub fn caret(&self, p: Pos) -> Option<Bounds<Pixels>> {
        let leaf = self.leaf_at_pos(p)?;
        let top = leaf.geo.position_for_index(leaf.map.to_byte(p));
        Some(Bounds::new(
            point(top.x.round(), (top.y + leaf.geo.caret_pad()).round()),
            size(px(2.0), leaf.geo.caret_height().round()),
        ))
    }

    /// The rectangles of a document range, one per visual line, across the leaves that are on screen.
    pub fn line_rects(&self, r: Range<Pos>) -> Vec<Bounds<Pixels>> {
        let mut leaves: Vec<&FrameLeaf> = self.leaves.values().filter(|l| l.map.start() < r.end && l.map.end() > r.start).collect();
        leaves.sort_by_key(|l| l.map.start());
        leaves.into_iter().flat_map(|l| l.geo.line_rects(&l.text, l.map.to_byte(r.start.max(l.map.start()))..l.map.to_byte(r.end.min(l.map.end())))).collect()
    }

    /// Same-frame anchor geometry (`top`, `start_x`, `start_y`, `end_x`, `end_y`) for P8's `MarginLayer`.
    pub fn anchor_geometry(&self, range: Range<Pos>) -> Option<AnchorGeometry> {
        let lines = self.line_rects(range);
        let first = lines.first()?;
        let last = lines.last()?;
        let end_x = lines.iter().map(Bounds::right).fold(first.right(), Pixels::max);
        Some(AnchorGeometry {
            top: first.top(),
            start_x: first.left(),
            start_y: first.center().y,
            end_x,
            end_y: last.center().y,
        })
    }

    /// Same-frame bounds for a rendered top-level block, for P8's `MarginLayer`.
    pub fn block_bounds(&self, key: BlockKey) -> Option<Bounds<Pixels>> {
        self.blocks.iter().find(|(k, _)| *k == key).map(|(_, b)| *b)
    }
}

impl duragon_editor::vim::VisualLines for FrameGeometry {
    fn up(&self, pos: Pos, goal_x: Option<f32>) -> Option<(Pos, f32)> {
        self.move_vertical(pos, -1, goal_x.map(px)).map(|(p, x)| (p, f32::from(x)))
    }

    fn down(&self, pos: Pos, goal_x: Option<f32>) -> Option<(Pos, f32)> {
        self.move_vertical(pos, 1, goal_x.map(px)).map(|(p, x)| (p, f32::from(x)))
    }

    fn line_start(&self, pos: Pos) -> Pos {
        self.visual_line_edge(pos, false).unwrap_or(pos)
    }

    fn line_end(&self, pos: Pos) -> Pos {
        self.visual_line_edge(pos, true).unwrap_or(pos)
    }
}
