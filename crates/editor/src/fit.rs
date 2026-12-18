//! `replaceStep` and its `Fitter`: prosemirror-transform's algorithm for fitting a slice into a range of a doc when it
//! does not slot in as it is, by opening, closing, wrapping and dropping nodes. Everything that edits across blocks
//! (typing over a selection, deleting across depths, paste) goes through it.
use crate::content::ContentMatch;
use crate::node::{BlockKey, Fragment, Node};
use crate::pos::{Pos, ResolvedPos};
use crate::schema::{Kind, MarkSet, NodeType};
use crate::slice::{Need, Slice, StepError};
use crate::step::Step;

/// ProseMirror's `replaceStep`: the step that replaces `[from, to)` with `slice`, fitted to the doc; `None` when
/// nothing would change or the slice cannot be fitted. `Err` where ProseMirror throws.
pub fn replace_step(doc: &Node, from: Pos, to: Pos, slice: &Slice) -> Result<Option<Step>, StepError> {
    if from == to && slice.size() == 0 {
        return Ok(None);
    }
    let rf = doc.resolve(from).map_err(|e| StepError(e.to_string()))?;
    let rt = if from == to { rf.clone() } else { doc.resolve(to).map_err(|e| StepError(e.to_string()))? };
    if fits_trivially(&rf, &rt, slice) {
        return Ok(Some(Step::replace(from, to, slice.clone())));
    }
    Fitter::new(rf, rt, slice.clone())?.fit()
}

pub(crate) fn fits_trivially(from: &ResolvedPos, to: &ResolvedPos, slice: &Slice) -> bool {
    slice.open_start == 0
        && slice.open_end == 0
        && from.start(from.depth()) == to.start(to.depth())
        && from.parent().can_replace_all(from.index(from.depth()), to.index(to.depth()), &slice.content)
}

struct Front {
    ty: NodeType,
    m: ContentMatch,
}

struct Fittable {
    slice_depth: u32,
    frontier_depth: usize,
    parent: Option<Node>,
    inject: Option<Fragment>,
    wrap: Option<Vec<Kind>>,
}

struct CloseLevel {
    depth: usize,
    fit: Fragment,
    mv: ResolvedPos,
}

struct Fitter {
    frontier: Vec<Front>,
    placed: Fragment,
    from: ResolvedPos,
    to: ResolvedPos,
    unplaced: Slice,
}

fn content_at(fragment: &Fragment, depth: u32) -> Result<Fragment, StepError> {
    let mut f = fragment.clone();
    for _ in 0..depth {
        f = f.first_child().need("open slice has a first child")?.content().clone();
    }
    Ok(f)
}

fn drop_from_fragment(fragment: &Fragment, depth: u32, count: usize) -> Result<Fragment, StepError> {
    if depth == 0 {
        return Ok(fragment.cut_by_index(count, fragment.len()));
    }
    let first = fragment.first_child().need("open slice has a first child")?;
    Ok(fragment.replace_child(0, first.copy(drop_from_fragment(first.content(), depth - 1, count)?)))
}

fn add_to_fragment(fragment: &Fragment, depth: usize, content: &Fragment) -> Result<Fragment, StepError> {
    if depth == 0 {
        return Ok(fragment.append(content));
    }
    let last = fragment.last_child().need("frontier node is placed")?;
    Ok(fragment.replace_child(fragment.len() - 1, last.copy(add_to_fragment(last.content(), depth - 1, content)?)))
}

fn close_node_start(node: &Node, open_start: i64, open_end: i64) -> Result<Node, StepError> {
    if open_start <= 0 {
        return Ok(node.clone());
    }
    let mut frag = node.content().clone();
    if open_start > 1 {
        let first = frag.first_child().need("open node has a child")?;
        let inner = close_node_start(first, open_start - 1, if frag.len() == 1 { open_end - 1 } else { 0 })?;
        frag = frag.replace_child(0, inner);
    }
    let cm = node.ty().content_match();
    frag = cm.fill_before(&frag, false, 0).need("open start fills")?.append(&frag);
    if open_end <= 0 {
        let matched = cm.match_fragment(&frag, 0, frag.len()).need("filled content matches")?;
        frag = frag.append(&matched.fill_before(&Fragment::empty(), true, 0).need("end fills")?);
    }
    Ok(node.copy(frag))
}

fn invalid_marks(ty: &NodeType, fragment: &Fragment, start: usize) -> bool {
    (start..fragment.len()).any(|i| !ty.allows_mark_set(fragment.child(i).marks()))
}

fn content_after_fits(to: &ResolvedPos, depth: u32, ty: &NodeType, m: &ContentMatch, open: bool) -> Option<Fragment> {
    let node = to.node(depth);
    let index = if open { to.index_after(depth) } else { to.index(depth) };
    if index == node.child_count() && !ty.compatible_content(node.ty()) {
        return None;
    }
    let fit = m.fill_before(node.content(), true, index)?;
    (!invalid_marks(ty, node.content(), index)).then_some(fit)
}

fn max_open(frag: &Fragment, side: i32) -> u32 {
    let mut count = 0;
    let mut frag = frag.clone();
    loop {
        let ch = if side < 0 { frag.first_child() } else { frag.last_child() };
        match ch {
            Some(c) if !c.ty().is_atom() => {
                count += 1;
                let next = c.content().clone();
                frag = next;
            }
            _ => return count,
        }
    }
}

fn node_of(ty: &NodeType, content: Fragment) -> Node {
    Node::with_fragment(ty.clone(), content, MarkSet::new(), BlockKey::fresh())
}

impl Fitter {
    fn new(from: ResolvedPos, to: ResolvedPos, unplaced: Slice) -> Result<Self, StepError> {
        let frontier = (0..=from.depth())
            .map(|i| {
                let node = from.node(i);
                Ok(Front { ty: node.ty().clone(), m: node.content_match_at(from.index_after(i)).need("content match of a frontier node")? })
            })
            .collect::<Result<_, StepError>>()?;
        let mut placed = Fragment::empty();
        for i in (1..=from.depth()).rev() {
            placed = Fragment::from_node(from.node(i).copy(placed));
        }
        Ok(Self { frontier, placed, from, to, unplaced })
    }

    fn depth(&self) -> usize {
        self.frontier.len() - 1
    }

    fn fit(mut self) -> Result<Option<Step>, StepError> {
        while self.unplaced.size() > 0 {
            match self.find_fittable()? {
                Some(fit) => self.place_nodes(fit)?,
                None => {
                    if !self.open_more() {
                        self.drop_node()?;
                    }
                }
            }
        }
        let move_inline = self.must_move_inline();
        let placed_size = i64::from(self.placed.size()) - self.depth() as i64 - i64::from(self.from.depth());
        let to = match move_inline {
            Some(m) => self.from.doc().resolve(Pos::new(m)).map_err(|e| StepError(e.to_string()))?,
            None => self.to.clone(),
        };
        let Some(to) = self.close(&to)? else { return Ok(None) };
        let mut content = self.placed.clone();
        let (mut open_start, mut open_end) = (self.from.depth(), to.depth());
        while open_start > 0 && open_end > 0 && content.len() == 1 {
            content = content.first_child().need("one child")?.content().clone();
            open_start -= 1;
            open_end -= 1;
        }
        let slice = Slice::new(content, open_start, open_end);
        if let Some(m) = move_inline {
            return Ok(Some(Step::ReplaceAround {
                from: self.from.pos,
                to: Pos::new(m),
                gap_from: self.to.pos,
                gap_to: Pos::new(self.to.end(self.to.depth())),
                slice,
                insert: placed_size.max(0) as u32,
                structure: false,
            }));
        }
        if slice.size() > 0 || self.from.pos != self.to.pos {
            return Ok(Some(Step::replace(self.from.pos, to.pos, slice)));
        }
        Ok(None)
    }

    fn find_fittable(&self) -> Result<Option<Fittable>, StepError> {
        let mut start_depth = self.unplaced.open_start;
        {
            let (mut cur, mut open_end) = (self.unplaced.content.clone(), self.unplaced.open_end);
            let mut d = 0;
            while d < start_depth {
                let node = cur.first_child().need("open slice has a first child")?.clone();
                if cur.len() > 1 {
                    open_end = 0;
                }
                if node.ty().is_isolating() && open_end <= d {
                    start_depth = d;
                    break;
                }
                cur = node.content().clone();
                d += 1;
            }
        }
        for pass in 1..=2 {
            let mut slice_depth = i64::from(if pass == 1 { start_depth } else { self.unplaced.open_start });
            while slice_depth >= 0 {
                let sd = slice_depth as u32;
                let (fragment, parent) = if sd > 0 {
                    let p = content_at(&self.unplaced.content, sd - 1)?.first_child().need("open parent")?.clone();
                    (p.content().clone(), Some(p))
                } else {
                    (self.unplaced.content.clone(), None)
                };
                let first = fragment.first_child().cloned();
                for frontier_depth in (0..=self.depth()).rev() {
                    let Front { ty, m } = &self.frontier[frontier_depth];
                    let mut inject = None;
                    if pass == 1 {
                        let ok = match &first {
                            Some(f) => {
                                m.match_type(f.ty()).is_some() || {
                                    inject = m.fill_before(&Fragment::from_node(f.clone()), false, 0);
                                    inject.is_some()
                                }
                            }
                            None => parent.as_ref().is_some_and(|p| ty.compatible_content(p.ty())),
                        };
                        if ok {
                            return Ok(Some(Fittable { slice_depth: sd, frontier_depth, parent, inject, wrap: None }));
                        }
                    } else if let Some(f) = &first {
                        if let Some(wrap) = m.find_wrapping(f.ty().kind()) {
                            return Ok(Some(Fittable { slice_depth: sd, frontier_depth, parent, inject: None, wrap: Some(wrap) }));
                        }
                    }
                    if parent.as_ref().is_some_and(|p| m.match_type(p.ty()).is_some()) {
                        break;
                    }
                }
                slice_depth -= 1;
            }
        }
        Ok(None)
    }

    fn open_more(&mut self) -> bool {
        let Slice { content, open_start, open_end } = self.unplaced.clone();
        if max_open(&content, -1) <= open_start {
            return false;
        }
        let mut open_end = open_end;
        if self.unplaced.size() > 1 && max_open(&content, 1) > open_end {
            open_end += 1;
        }
        self.unplaced = Slice::new(content, open_start + 1, open_end);
        true
    }

    fn drop_node(&mut self) -> Result<(), StepError> {
        let Slice { content, open_start, open_end } = self.unplaced.clone();
        let inner = content_at(&content, open_start)?;
        if inner.len() <= 1 && open_start > 0 {
            let open_at_end = i64::from(content.size()) - i64::from(open_start) <= i64::from(open_start) + i64::from(inner.size());
            self.unplaced = Slice::new(drop_from_fragment(&content, open_start - 1, 1)?, open_start - 1, if open_at_end { open_start - 1 } else { open_end });
        } else {
            self.unplaced = Slice::new(drop_from_fragment(&content, open_start, 1)?, open_start, open_end);
        }
        Ok(())
    }

    fn place_nodes(&mut self, fit: Fittable) -> Result<(), StepError> {
        let Fittable { slice_depth, frontier_depth, parent, inject, wrap } = fit;
        while self.depth() > frontier_depth {
            self.close_frontier_node()?;
        }
        if let Some(w) = wrap {
            for k in w {
                self.open_frontier_node(k.default_type().need("wrapper kinds are creatable")?, None)?;
            }
        }
        let slice = self.unplaced.clone();
        let fragment = parent.as_ref().map_or_else(|| slice.content.clone(), |p| p.content().clone());
        let open_start = i64::from(slice.open_start) - i64::from(slice_depth);
        let mut taken = 0usize;
        let mut add: Vec<Node> = Vec::new();
        let (mut m, ty) = (self.frontier[frontier_depth].m, self.frontier[frontier_depth].ty.clone());
        if let Some(inj) = &inject {
            add.extend(inj.iter().cloned());
            m = m.match_fragment(inj, 0, inj.len()).need("injected content matches")?;
        }
        let mut open_end_count = i64::from(fragment.size()) + i64::from(slice_depth) - (i64::from(slice.content.size()) - i64::from(slice.open_end));
        while taken < fragment.len() {
            let next = fragment.child(taken);
            let Some(matches) = m.match_type(next.ty()) else { break };
            taken += 1;
            if taken > 1 || open_start == 0 || next.content_size() > 0 {
                m = matches;
                let marked = next.with_marks(ty.allowed_marks(next.marks()));
                add.push(close_node_start(&marked, if taken == 1 { open_start } else { 0 }, if taken == fragment.len() { open_end_count } else { -1 })?);
            }
        }
        let to_end = taken == fragment.len();
        if !to_end {
            open_end_count = -1;
        }
        let add = Fragment::from_vec(add);
        self.placed = add_to_fragment(&self.placed, frontier_depth, &add)?;
        self.frontier[frontier_depth].m = m;
        if to_end && open_end_count < 0 {
            if let Some(p) = &parent {
                if p.ty().kind() == self.frontier[self.depth()].ty.kind() && self.frontier.len() > 1 {
                    self.close_frontier_node()?;
                }
            }
        }
        let mut cur = add.last_child().cloned();
        let mut i = 0;
        while let Some(c) = cur.filter(|_| i < open_end_count) {
            self.frontier.push(Front { ty: c.ty().clone(), m: c.content_match_at(c.child_count()).need("content match of an opened node")? });
            cur = c.last_child().cloned();
            i += 1;
        }
        self.unplaced = if !to_end {
            Slice::new(drop_from_fragment(&slice.content, slice_depth, taken)?, slice_depth, slice.open_end)
        } else if slice_depth == 0 {
            Slice::empty()
        } else {
            Slice::new(
                drop_from_fragment(&slice.content, slice_depth - 1, 1)?,
                slice_depth - 1,
                if open_end_count < 0 { slice.open_end } else { slice_depth - 1 },
            )
        };
        Ok(())
    }

    /// Where the text after `to` must move to when the replacement ends in a textblock that cannot take it as is, or
    /// `None`.
    fn must_move_inline(&self) -> Option<u32> {
        if !self.to.parent().is_textblock() {
            return None;
        }
        let top = &self.frontier[self.depth()];
        if !top.ty.is_textblock() || content_after_fits(&self.to, self.to.depth(), &top.ty, &top.m, false).is_none() {
            return None;
        }
        if self.to.depth() as usize == self.depth() && self.find_close_level(&self.to).is_some_and(|l| l.depth == self.depth()) {
            return None;
        }
        let mut depth = self.to.depth();
        let mut after = self.to.after(depth);
        while depth > 1 {
            depth -= 1;
            if after != self.to.end(depth) {
                break;
            }
            after += 1;
        }
        Some(after)
    }

    fn find_close_level(&self, to: &ResolvedPos) -> Option<CloseLevel> {
        let mut i = self.depth().min(to.depth() as usize) as i64;
        'scan: while i >= 0 {
            let iu = i as usize;
            let Front { ty, m } = &self.frontier[iu];
            let drop_inner = (iu as u32) < to.depth() && i64::from(to.end(iu as u32 + 1)) == i64::from(to.pos.get()) + (i64::from(to.depth()) - (i64::from(iu as u32) + 1));
            let fit = content_after_fits(to, iu as u32, ty, m, drop_inner);
            i -= 1;
            let Some(fit) = fit else { continue };
            for d in (0..iu).rev() {
                let Front { ty, m } = &self.frontier[d];
                match content_after_fits(to, d as u32, ty, m, true) {
                    Some(matches) if matches.is_empty() => {}
                    _ => continue 'scan,
                }
            }
            let mv = if drop_inner { to.doc().resolve(Pos::new(to.after(iu as u32 + 1))).ok()? } else { to.clone() };
            return Some(CloseLevel { depth: iu, fit, mv });
        }
        None
    }

    fn close(&mut self, to: &ResolvedPos) -> Result<Option<ResolvedPos>, StepError> {
        let Some(close) = self.find_close_level(to) else { return Ok(None) };
        while self.depth() > close.depth {
            self.close_frontier_node()?;
        }
        if !close.fit.is_empty() {
            self.placed = add_to_fragment(&self.placed, close.depth, &close.fit)?;
        }
        let to = close.mv;
        for d in close.depth as u32 + 1..=to.depth() {
            let node = to.node(d);
            let Some(add) = node.ty().content_match().fill_before(node.content(), true, to.index(d)) else { return Ok(None) };
            self.open_frontier_node(node.ty().clone(), Some(add))?;
        }
        Ok(Some(to))
    }

    fn open_frontier_node(&mut self, ty: NodeType, content: Option<Fragment>) -> Result<(), StepError> {
        let d = self.depth();
        let top = &mut self.frontier[d];
        if let Some(next) = top.m.match_type(&ty) {
            top.m = next;
        }
        self.placed = add_to_fragment(&self.placed, d, &Fragment::from_node(node_of(&ty, content.unwrap_or_default())))?;
        self.frontier.push(Front { m: ty.content_match(), ty });
        Ok(())
    }

    fn close_frontier_node(&mut self) -> Result<(), StepError> {
        let open = self.frontier.pop().need("frontier has a node")?;
        let add = open.m.fill_before(&Fragment::empty(), true, 0).need("an open node can be closed")?;
        if !add.is_empty() {
            self.placed = add_to_fragment(&self.placed, self.frontier.len(), &add)?;
        }
        Ok(())
    }
}

