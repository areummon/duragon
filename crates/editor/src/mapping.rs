//! Position mapping through steps, ProseMirror's `StepMap` and `Mapping`.
use crate::pos::Pos;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Assoc {
    Before,
    After,
}

/// Ranges `(start, old_size, new_size)` in old-document coordinates, ascending.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct StepMap(Vec<(u32, u32, u32)>);

impl StepMap {
    pub fn new(ranges: Vec<(u32, u32, u32)>) -> Self {
        Self(ranges)
    }
    pub fn empty() -> Self {
        Self::default()
    }
    pub fn ranges(&self) -> &[(u32, u32, u32)] {
        &self.0
    }
    /// The map and whether the position fell in or beside deleted content on the side `assoc` points away from.
    pub fn map_result(&self, pos: Pos, assoc: Assoc) -> (Pos, bool) {
        let p = pos.get();
        let mut diff: i64 = 0;
        for &(start, old, new) in &self.0 {
            if start > p {
                break;
            }
            let end = start + old;
            if p <= end {
                let before = if old == 0 {
                    assoc == Assoc::Before
                } else if p == start {
                    true
                } else if p == end {
                    false
                } else {
                    assoc == Assoc::Before
                };
                let result = start as i64 + diff + if before { 0 } else { new as i64 };
                let deleted = if assoc == Assoc::Before { p != start } else { p != end };
                return (Pos::new(result as u32), deleted);
            }
            diff += new as i64 - old as i64;
        }
        (Pos::new((p as i64 + diff) as u32), false)
    }
    pub fn map(&self, pos: Pos, assoc: Assoc) -> Pos {
        self.map_result(pos, assoc).0
    }
    /// The map that undoes this one.
    pub fn invert(&self) -> StepMap {
        let mut diff: i64 = 0;
        StepMap(
            self.0
                .iter()
                .map(|&(s, o, n)| {
                    let r = ((s as i64 + diff) as u32, n, o);
                    diff += n as i64 - o as i64;
                    r
                })
                .collect(),
        )
    }
}

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Mapping(Vec<StepMap>);

impl Mapping {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn push(&mut self, m: StepMap) {
        self.0.push(m);
    }
    pub fn maps(&self) -> &[StepMap] {
        &self.0
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn map(&self, pos: Pos, assoc: Assoc) -> Pos {
        self.0.iter().fold(pos, |p, m| m.map(p, assoc))
    }
    /// The mapped position and whether the content around it was deleted.
    pub fn map_deleted(&self, pos: Pos) -> (Pos, bool) {
        self.map_result(pos, Assoc::After)
    }
    pub fn map_result(&self, pos: Pos, assoc: Assoc) -> (Pos, bool) {
        let mut deleted = false;
        let mut p = pos;
        for m in &self.0 {
            let (np, d) = m.map_result(p, assoc);
            deleted |= d;
            p = np;
        }
        (p, deleted)
    }
}
