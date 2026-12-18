//! The editing operations of prosemirror-transform and prosemirror-state's `Transaction` on a `Transaction`:
//! `replaceRange`, `deleteRange`, mark steps, `split`, `join`, `setNodeMarkup`, and the selection-aware replace
//! family (`deleteSelection`, `insertText`, `replaceSelectionWith`).
use crate::fit::fits_trivially;
use crate::mapping::Assoc;
use crate::node::{BlockKey, Fragment, Node};
use crate::pos::{Pos, ResolvedPos};
use crate::schema::{Kind, Mark, MarkSet, NodeType};
use crate::slice::{err, Need, Slice, StepError};
use crate::state::{self, Selection};
use crate::step::{push_mark_step, Step};
use crate::structure::insert_point;
use crate::tx::Transaction;

type R<'a> = Result<&'a mut Transaction, StepError>;

/// Which marks `remove_mark` takes off.
pub enum MarkMatch<'a> {
    /// This exact mark only.
    Exact(&'a Mark),
    /// Every mark of this mark's type.
    Type(&'a Mark),
}

fn covered_depths(from: &ResolvedPos, to: &ResolvedPos) -> Vec<u32> {
    let mut result = Vec::new();
    let mut d = from.depth().min(to.depth()) as i64;
    while d >= 0 {
        let du = d as u32;
        let start = i64::from(from.start(du));
        if start < i64::from(from.pos.get()) - (i64::from(from.depth()) - d)
            || i64::from(to.end(du)) > i64::from(to.pos.get()) + (i64::from(to.depth()) - d)
            || from.node(du).ty().is_isolating()
            || to.node(du).ty().is_isolating()
        {
            break;
        }
        if start == i64::from(to.start(du))
            || (du == from.depth()
                && du == to.depth()
                && from.parent().ty().inline_content()
                && to.parent().ty().inline_content()
                && du > 0
                && i64::from(to.start(du - 1)) == start - 1)
        {
            result.push(du);
        }
        d -= 1;
    }
    result
}

fn close_fragment(fragment: &Fragment, depth: u32, old_open: u32, new_open: u32, parent: Option<&Node>) -> Result<Fragment, StepError> {
    let mut fragment = fragment.clone();
    if depth < old_open {
        let first = fragment.first_child().need("open slice has a first child")?.clone();
        let inner = close_fragment(first.content(), depth + 1, old_open, new_open, Some(&first))?;
        fragment = fragment.replace_child(0, first.copy(inner));
    }
    if depth > new_open {
        let m = parent.need("closing needs a parent")?.ty().content_match();
        let start = m.fill_before(&fragment, false, 0).need("start fills")?.append(&fragment);
        let matched = m.match_fragment(&start, 0, start.len()).need("filled start matches")?;
        fragment = start.append(&matched.fill_before(&Fragment::empty(), true, 0).need("end fills")?);
    }
    Ok(fragment)
}

/// `\r\n`, `\n` or `\r` runs in `s` as (byte index, byte length).
fn newlines(s: &str) -> Vec<(usize, usize)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\r' if b.get(i + 1) == Some(&b'\n') => {
                out.push((i, 2));
                i += 2;
            }
            b'\r' | b'\n' => {
                out.push((i, 1));
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

impl Transaction {
    /// `Transform.replaceRange`: replaces a range with a slice, choosing the depth the slice fits best.
    pub fn replace_range(&mut self, from: Pos, to: Pos, slice: Slice) -> R<'_> {
        if slice.size() == 0 {
            return self.delete_range(from, to);
        }
        let (mut from, mut to) = (from, to);
        let rf = self.doc().resolve(from).map_err(|e| StepError(e.to_string()))?;
        let rt = if from == to { rf.clone() } else { self.doc().resolve(to).map_err(|e| StepError(e.to_string()))? };
        if fits_trivially(&rf, &rt, &slice) {
            return self.step(Step::replace(from, to, slice));
        }
        let mut target_depths: Vec<i64> = covered_depths(&rf, &rt).into_iter().map(i64::from).collect();
        if target_depths.last() == Some(&0) {
            target_depths.pop();
        }
        let mut preferred_target = -(i64::from(rf.depth()) + 1);
        target_depths.insert(0, preferred_target);
        let mut pos = i64::from(rf.pos.get()) - 1;
        for d in (1..=rf.depth()).rev() {
            let ty = rf.node(d).ty();
            if ty.is_defining() || ty.is_isolating() {
                break;
            }
            if target_depths.contains(&i64::from(d)) {
                preferred_target = i64::from(d);
            } else if i64::from(rf.before(d)) == pos {
                target_depths.insert(1, -i64::from(d));
            }
            pos -= 1;
        }
        let preferred_target_index = target_depths.iter().position(|&t| t == preferred_target).unwrap_or(0);

        let mut left_nodes: Vec<Node> = Vec::new();
        let mut preferred_depth = slice.open_start;
        {
            let mut content = slice.content.clone();
            let mut i = 0;
            loop {
                let node = content.first_child().need("open slice has a first child")?.clone();
                left_nodes.push(node.clone());
                if i == slice.open_start {
                    break;
                }
                content = node.content().clone();
                i += 1;
            }
        }
        for d in (0..preferred_depth).rev() {
            let left = &left_nodes[d as usize];
            let def = left.ty().is_defining();
            if def && !left.same_markup(rf.node((preferred_target.unsigned_abs() - 1) as u32)) {
                preferred_depth = d;
            } else if def || !left.ty().is_textblock() {
                break;
            }
        }
        for j in (0..=slice.open_start).rev() {
            let open_depth = (j + preferred_depth + 1) % (slice.open_start + 1);
            let Some(insert) = left_nodes.get(open_depth as usize) else { continue };
            for i in 0..target_depths.len() {
                let mut target_depth = target_depths[(i + preferred_target_index) % target_depths.len()];
                let mut expand = true;
                if target_depth < 0 {
                    expand = false;
                    target_depth = -target_depth;
                }
                let td = target_depth as u32;
                let parent = rf.node(td - 1);
                let index = rf.index(td - 1);
                if parent.can_replace_with(index, index, insert.ty(), Some(insert.marks())) {
                    let content = close_fragment(&slice.content, 0, slice.open_start, open_depth, None)?;
                    return self.replace(
                        Pos::new(rf.before(td)),
                        if expand { Pos::new(rt.after(td)) } else { to },
                        Slice::new(content, open_depth, slice.open_end),
                    );
                }
            }
        }
        let start_steps = self.steps().len();
        for i in (0..target_depths.len()).rev() {
            self.replace(from, to, slice.clone())?;
            if self.steps().len() > start_steps {
                break;
            }
            let depth = target_depths[i];
            if depth < 0 {
                continue;
            }
            from = Pos::new(rf.before(depth as u32));
            to = Pos::new(rt.after(depth as u32));
        }
        Ok(self)
    }

    /// `Transform.replaceRangeWith`.
    pub fn replace_range_with(&mut self, from: Pos, to: Pos, node: Node) -> R<'_> {
        let (mut from, mut to) = (from, to);
        if !node.is_inline() && from == to && self.doc().resolve(from).map_err(|e| StepError(e.to_string()))?.parent().content_size() > 0 {
            if let Some(point) = insert_point(self.doc(), from, node.ty()) {
                from = point;
                to = point;
            }
        }
        let slice = if node.is_text() && node.text().is_none_or(str::is_empty) {
            Slice::empty()
        } else {
            Slice::from_fragment(Fragment::from_node(node))
        };
        self.replace_range(from, to, slice)
    }

    /// `Transform.deleteRange`: deletes a range, widening it to whole nodes where that keeps the doc valid.
    pub fn delete_range(&mut self, from: Pos, to: Pos) -> R<'_> {
        let (mut from, mut to) = (from, to);
        let doc = self.doc().clone();
        let mut rf = doc.resolve(from).map_err(|e| StepError(e.to_string()))?;
        let mut rt = if from == to { rf.clone() } else { doc.resolve(to).map_err(|e| StepError(e.to_string()))? };
        if rf.parent().is_textblock() && rt.parent().is_textblock() && rf.start(rf.depth()) != rt.start(rt.depth()) && rf.parent_offset == 0 && rt.parent_offset == 0 {
            let shared = rf.shared_depth(to);
            let isolated = (shared + 1..=rf.depth()).any(|d| rf.node(d).ty().is_isolating()) || (shared + 1..=rt.depth()).any(|d| rt.node(d).ty().is_isolating());
            if !isolated {
                let mut d = rf.depth();
                while d > 0 && from.get() == rf.start(d) {
                    from = Pos::new(rf.before(d));
                    d -= 1;
                }
                let mut d = rt.depth();
                while d > 0 && to.get() == rt.start(d) {
                    to = Pos::new(rt.before(d));
                    d -= 1;
                }
                rf = doc.resolve(from).map_err(|e| StepError(e.to_string()))?;
                rt = doc.resolve(to).map_err(|e| StepError(e.to_string()))?;
            }
        }
        let covered = covered_depths(&rf, &rt);
        for (i, &depth) in covered.iter().enumerate() {
            let last = i == covered.len() - 1;
            if (last && depth == 0) || rf.node(depth).ty().content_match().valid_end() {
                return self.delete(Pos::new(rf.start(depth)), Pos::new(rt.end(depth)));
            }
            if depth > 0 && (last || rf.node(depth - 1).can_delete(rf.index(depth - 1), rt.index_after(depth - 1))) {
                return self.delete(Pos::new(rf.before(depth)), Pos::new(rt.after(depth)));
            }
        }
        let mut d = 1;
        while d <= rf.depth() && d <= rt.depth() {
            if i64::from(from.get()) - i64::from(rf.start(d)) == i64::from(rf.depth() - d)
                && to.get() > rf.end(d)
                && i64::from(rt.end(d)) - i64::from(to.get()) != i64::from(rt.depth() - d)
                && rf.start(d - 1) == rt.start(d - 1)
                && rf.node(d - 1).can_delete(rf.index(d - 1), rt.index(d - 1))
            {
                return self.delete(Pos::new(rf.before(d)), to);
            }
            d += 1;
        }
        self.delete(from, to)
    }

    /// `Transform.addMark`: one step per run of inline nodes that lack the mark.
    pub fn add_mark(&mut self, from: Pos, to: Pos, mark: &Mark) -> R<'_> {
        let mut added: Vec<Step> = Vec::new();
        self.doc().clone().nodes_between(from.get(), to.get(), &mut |node, pos, parent, _| {
            if !node.is_inline() {
                return true;
            }
            if !node.marks().contains(mark) && parent.is_some_and(|p| p.ty().allows_marks()) {
                let (start, end) = (from.get().max(pos), to.get().min(pos + node.size()));
                push_mark_step(true, Pos::new(start), Pos::new(end), mark, &mut added);
            }
            true
        });
        for s in added {
            self.step(s)?;
        }
        Ok(self)
    }

    /// `Transform.removeMark`.
    pub fn remove_mark(&mut self, from: Pos, to: Pos, which: MarkMatch<'_>) -> R<'_> {
        struct Matched {
            style: Mark,
            from: u32,
            to: u32,
            step: usize,
        }
        let mut matched: Vec<Matched> = Vec::new();
        let mut step = 0;
        self.doc().clone().nodes_between(from.get(), to.get(), &mut |node, pos, _, _| {
            if !node.is_inline() || !node.ty().is_atom() {
                return true;
            }
            step += 1;
            let to_remove: Vec<Mark> = match &which {
                MarkMatch::Type(t) => node.marks().iter().filter(|m| m.same_type(t)).cloned().collect(),
                MarkMatch::Exact(m) => node.marks().contains(m).then(|| (*m).clone()).into_iter().collect(),
            };
            if !to_remove.is_empty() {
                let end = (pos + node.size()).min(to.get());
                for style in to_remove {
                    match matched.iter_mut().rev().find(|m| m.step + 1 == step && m.style == style) {
                        Some(found) => {
                            found.to = end;
                            found.step = step;
                        }
                        None => matched.push(Matched { style, from: pos.max(from.get()), to: end, step }),
                    }
                }
            }
            true
        });
        for m in matched {
            self.step(Step::RemoveMark { from: Pos::new(m.from), to: Pos::new(m.to), mark: m.style })?;
        }
        Ok(self)
    }

    /// `Transform.clearIncompatible`: strips from the node at `pos` whatever `parent_type` (matching from `m`)
    /// cannot hold.
    pub fn clear_incompatible(&mut self, pos: Pos, parent_type: &NodeType, m: Option<crate::content::ContentMatch>, clear_newlines: bool) -> R<'_> {
        let node = self.doc().node_at(pos).ok_or_else(|| StepError("no node at position".into()))?;
        let mut m = m.unwrap_or_else(|| parent_type.content_match());
        let mut repl: Vec<Step> = Vec::new();
        let mut cur = pos.get() + 1;
        for child in node.children() {
            let end = cur + child.size();
            match m.match_type(child.ty()) {
                None => repl.push(Step::replace(Pos::new(cur), Pos::new(end), Slice::empty())),
                Some(allowed) => {
                    m = allowed;
                    for mark in child.marks().iter() {
                        if !parent_type.allows_marks() {
                            self.step(Step::RemoveMark { from: Pos::new(cur), to: Pos::new(end), mark: mark.clone() })?;
                        }
                    }
                    if clear_newlines && child.is_text() && !parent_type.is_code() {
                        for (i, len) in newlines(child.text().unwrap_or("")) {
                            let space = Node::new_text(" ", parent_type.allowed_marks(child.marks()));
                            repl.push(Step::replace(Pos::new(cur + i as u32), Pos::new(cur + (i + len) as u32), Slice::from_nodes(vec![space])));
                        }
                    }
                }
            }
            cur = end;
        }
        if !m.valid_end() {
            let fill = m.fill_before(&Fragment::empty(), true, 0).ok_or_else(|| StepError("cannot close node".into()))?;
            self.replace(Pos::new(cur), Pos::new(cur), Slice::from_fragment(fill))?;
        }
        for s in repl.into_iter().rev() {
            self.step(s)?;
        }
        Ok(self)
    }

    /// `Transform.split`: cuts `depth` levels at `pos`; `types_after` retypes the new nodes (innermost last).
    pub fn split(&mut self, pos: Pos, depth: u32, types_after: Option<&[Option<NodeType>]>) -> R<'_> {
        let r = self.doc().resolve(pos).map_err(|e| StepError(e.to_string()))?;
        let (mut before, mut after) = (Fragment::empty(), Fragment::empty());
        let (mut d, e) = (r.depth(), r.depth() - depth);
        let mut i = depth as usize;
        while d > e {
            i -= 1;
            let node = r.node(d);
            before = Fragment::from_node(node.copy(before));
            let type_after = types_after.and_then(|t| t.get(i)).and_then(Option::as_ref);
            after = Fragment::from_node(match type_after {
                Some(t) => Node::with_fragment(t.clone(), after, MarkSet::new(), BlockKey::fresh()),
                None => node.copy_fresh(after),
            });
            d -= 1;
        }
        self.step(Step::Replace { from: pos, to: pos, slice: Slice::new(before.append(&after), depth, depth), structure: true })
    }

    /// `Transform.join`: removes `depth` boundaries around `pos`, merging the nodes on either side.
    pub fn join(&mut self, pos: Pos, depth: u32) -> R<'_> {
        let before = self.doc().resolve(Pos::new(pos.get() - depth)).map_err(|e| StepError(e.to_string()))?;
        let before_type = before.parent().ty().clone();
        let convert = if before_type.inline_content() { newline_conversion(&before_type) } else { None };
        let map_from = self.steps().len();
        if convert == Some(false) {
            let after = self.doc().resolve(Pos::new(pos.get() + depth)).map_err(|e| StepError(e.to_string()))?;
            let (node, at) = (after.parent().clone(), after.before(after.depth()));
            self.replace_linebreaks(&node, Pos::new(at), map_from)?;
        }
        if before_type.inline_content() {
            // The doc may have changed by the line above; positions after it are still the ones asked for.
            let at = Pos::new(pos.get() + depth - 1);
            let m = before.parent().content_match_at(before.index(before.depth())).need("content match before the cut")?;
            self.clear_incompatible(at, &before_type, Some(m), convert.is_none())?;
        }
        let start = self.mapping().map_from(map_from, Pos::new(pos.get() - depth), Assoc::After);
        let end = self.mapping().map_from(map_from, Pos::new(pos.get() + depth), Assoc::Before);
        self.step(Step::Replace { from: start, to: end, slice: Slice::empty(), structure: true })?;
        if convert == Some(true) {
            let full = self.doc().resolve(start).map_err(|e| StepError(e.to_string()))?;
            let (node, at) = (full.parent().clone(), full.before(full.depth()));
            let from = self.steps().len();
            self.replace_newlines(&node, Pos::new(at), from)?;
        }
        Ok(self)
    }

    pub(crate) fn replace_newlines(&mut self, node: &Node, pos: Pos, map_from: usize) -> R<'_> {
        let mut offset = 0;
        for child in node.children() {
            if let Some(t) = child.text() {
                for (i, _) in newlines(t) {
                    let start = self.mapping().map_from(map_from, Pos::new(pos.get() + 1 + offset + i as u32), Assoc::After);
                    self.replace_with(start, Pos::new(start.get() + 1), vec![Node::leaf(NodeType::HardBreak)])?;
                }
            }
            offset += child.size();
        }
        Ok(self)
    }

    pub(crate) fn replace_linebreaks(&mut self, node: &Node, pos: Pos, map_from: usize) -> R<'_> {
        let mut offset = 0;
        for child in node.children() {
            if child.ty().kind() == Kind::HardBreak {
                let start = self.mapping().map_from(map_from, Pos::new(pos.get() + 1 + offset), Assoc::After);
                self.replace_with(start, Pos::new(start.get() + 1), vec![Node::new_text("\n", MarkSet::new())])?;
            }
            offset += child.size();
        }
        Ok(self)
    }

    /// `Transform.setNodeMarkup`: changes a node's type or attrs, keeping its content and (unless given) marks.
    pub fn set_node_markup(&mut self, pos: Pos, ty: Option<NodeType>, marks: Option<MarkSet>) -> R<'_> {
        let node = self.doc().node_at(pos).ok_or_else(|| StepError("No node at given position".into()))?;
        let ty = ty.unwrap_or_else(|| node.ty().clone());
        let marks = marks.unwrap_or_else(|| node.marks().clone());
        let new = Node::with_fragment(ty.clone(), Fragment::empty(), marks, node.key());
        let end = Pos::new(pos.get() + node.size());
        if node.is_leaf() {
            return self.replace_with(pos, end, vec![new]);
        }
        if !ty.valid_content(node.content()) {
            return err(format!("Invalid content for node type {}", ty.name()));
        }
        self.step(Step::ReplaceAround {
            from: pos,
            to: end,
            gap_from: Pos::new(pos.get() + 1),
            gap_to: Pos::new(end.get() - 1),
            slice: Slice::from_nodes(vec![new]),
            insert: 1,
            structure: true,
        })
    }

    // ----- selection-aware replace (prosemirror-state) -----

    /// `Transaction.deleteSelection`.
    pub fn delete_selection(&mut self) -> R<'_> {
        self.selection_replace(Slice::empty(), true)
    }

    /// `Selection.replace` for the current selection, and for text the stored-marks rule of `TextSelection.replace`.
    pub fn replace_selection(&mut self, content: Slice) -> R<'_> {
        self.selection_replace(content, false)
    }

    fn selection_replace(&mut self, content: Slice, empty_given: bool) -> R<'_> {
        let sel = self.selection();
        let doc = self.doc().clone();
        if matches!(sel, Selection::All) && empty_given {
            let size = Pos::new(doc.content_size());
            self.delete(Pos::new(0), size)?;
            let at = state::at_start(self.doc());
            if at != self.selection() {
                self.set_selection(at);
            }
            return Ok(self);
        }
        let (from, to) = (sel.from(&doc), sel.to(&doc));
        let marks = match sel {
            Selection::Text { .. } if empty_given => doc.resolve(from).ok().and_then(|f| f.marks_across()),
            _ => None,
        };
        let mut last_node = content.content.last_child().cloned();
        let mut last_parent: Option<Node> = None;
        for _ in 0..content.open_end {
            last_parent = last_node.clone();
            last_node = last_node.and_then(|n| n.last_child().cloned());
        }
        let map_from = self.steps().len();
        self.replace_range(from, to, content)?;
        let bias = if last_node.as_ref().map_or_else(|| last_parent.as_ref().is_some_and(|p| p.is_textblock()), |n| n.is_inline()) { -1 } else { 1 };
        self.selection_to_insertion_end(map_from, bias);
        if let Some(m) = marks {
            self.ensure_marks(&m);
        }
        Ok(self)
    }

    /// `Selection.replaceWith` for the current selection.
    pub fn replace_selection_range_with(&mut self, node: Node) -> R<'_> {
        let sel = self.selection();
        let doc = self.doc().clone();
        let (from, to) = (sel.from(&doc), sel.to(&doc));
        let map_from = self.steps().len();
        let inline = node.is_inline();
        self.replace_range_with(from, to, node)?;
        self.selection_to_insertion_end(map_from, if inline { -1 } else { 1 });
        Ok(self)
    }

    fn selection_to_insertion_end(&mut self, start_len: usize, bias: i32) {
        let Some(last) = self.steps().len().checked_sub(1) else { return };
        if last < start_len || !matches!(self.steps()[last], Step::Replace { .. } | Step::ReplaceAround { .. }) {
            return;
        }
        let mut end = None;
        self.mapping().maps()[last].for_each(|_, _, _, new_to| {
            end.get_or_insert(new_to);
        });
        if let Some(end) = end {
            let sel = state::near_at(self.doc(), Pos::new(end), bias);
            self.set_selection(sel);
        }
    }

    /// `Transaction.replaceSelectionWith`.
    pub fn replace_selection_with(&mut self, node: Node, inherit_marks: bool) -> R<'_> {
        let sel = self.selection();
        let doc = self.doc().clone();
        let mut node = node;
        if inherit_marks {
            let marks = self.stored_marks().unwrap_or_else(|| {
                let from = doc.resolve(sel.from(&doc)).ok();
                if sel.is_empty(&doc) {
                    from.map(|r| r.marks()).unwrap_or_default()
                } else {
                    from.and_then(|f| f.marks_across()).unwrap_or_default()
                }
            });
            node = node.with_marks(marks);
        }
        self.replace_selection_range_with(node)
    }

    /// `Transaction.insertText`: text at the selection, or over `range`, with the marks around it.
    pub fn insert_text(&mut self, text: &str, range: Option<(Pos, Pos)>) -> R<'_> {
        match range {
            None => {
                if text.is_empty() {
                    return self.delete_selection();
                }
                self.replace_selection_with(Node::new_text(text, MarkSet::new()), true)
            }
            Some((from, to)) => {
                if text.is_empty() {
                    return self.delete_range(from, to);
                }
                let marks = match self.stored_marks() {
                    Some(m) => m,
                    None => {
                        let rf = self.doc().resolve(from).map_err(|e| StepError(e.to_string()))?;
                        if to == from {
                            rf.marks()
                        } else {
                            rf.marks_across().unwrap_or_default()
                        }
                    }
                };
                self.replace_range_with(from, to, Node::new_text(text, marks))?;
                let sel = self.selection();
                let doc = self.doc().clone();
                if !sel.is_empty(&doc) && sel.to(&doc).get() == from.get() + text.len() as u32 {
                    let near = state::near_at(&doc, sel.to(&doc), 1);
                    self.set_selection(near);
                }
                Ok(self)
            }
        }
    }
}

/// Whether text moving into `ty` converts newlines to hard breaks (`Some(true)`), hard breaks to newlines
/// (`Some(false)`), or neither: ProseMirror's `linebreakReplacement` rule.
pub(crate) fn newline_conversion(ty: &NodeType) -> Option<bool> {
    let pre = ty.is_code();
    let supports_break = ty.content_match().match_kind(Kind::HardBreak).is_some();
    match (pre, supports_break) {
        (true, false) => Some(false),
        (false, true) => Some(true),
        _ => None,
    }
}
