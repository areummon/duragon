//! Position mapping: prosemirror-transform's `StepMap`, `MapResult` and `Mapping`, with the same shapes (range
//! triples, inverted maps, mirrors) so history can rebase through them.
use std::sync::Arc;

use crate::pos::Pos;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Assoc {
    Before,
    After,
}

impl Assoc {
    fn sign(self) -> i32 {
        match self {
            Assoc::Before => -1,
            Assoc::After => 1,
        }
    }
}

const DEL_BEFORE: u8 = 1;
const DEL_AFTER: u8 = 2;
const DEL_ACROSS: u8 = 4;
const DEL_SIDE: u8 = 8;

/// The result of mapping a position: where it went and what was deleted around it. `recover` identifies a spot inside
/// replaced content so a mirrored map can bring it back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MapResult {
    pub pos: Pos,
    del_info: u8,
    recover: Option<u64>,
}

impl MapResult {
    /// The position's side (per its `Assoc`) was deleted.
    pub fn deleted(&self) -> bool {
        self.del_info & DEL_SIDE > 0
    }
    pub fn deleted_before(&self) -> bool {
        self.del_info & (DEL_BEFORE | DEL_ACROSS) > 0
    }
    pub fn deleted_after(&self) -> bool {
        self.del_info & (DEL_AFTER | DEL_ACROSS) > 0
    }
    pub fn deleted_across(&self) -> bool {
        self.del_info & DEL_ACROSS > 0
    }
}

fn make_recover(index: u64, offset: u64) -> u64 {
    index + offset * 65536
}
fn recover_index(v: u64) -> usize {
    (v & 0xffff) as usize
}
fn recover_offset(v: u64) -> u64 {
    (v - (v & 0xffff)) / 65536
}

/// Ranges `(start, old_size, new_size)`; for an inverted map the sizes swap roles and `start` counts in the doc the
/// inverse applies to.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct StepMap {
    ranges: Vec<(u32, u32, u32)>,
    inverted: bool,
}

impl StepMap {
    pub fn new(ranges: Vec<(u32, u32, u32)>) -> Self {
        Self { ranges, inverted: false }
    }
    pub fn empty() -> Self {
        Self::default()
    }
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }
    pub fn ranges(&self) -> &[(u32, u32, u32)] {
        &self.ranges
    }
    pub fn inverted(&self) -> bool {
        self.inverted
    }

    fn sizes(&self, r: (u32, u32, u32)) -> (i64, i64) {
        if self.inverted {
            (i64::from(r.2), i64::from(r.1))
        } else {
            (i64::from(r.1), i64::from(r.2))
        }
    }

    pub fn recover(&self, value: u64) -> u32 {
        let index = recover_index(value);
        let mut diff = 0i64;
        if !self.inverted {
            for r in &self.ranges[..index] {
                diff += i64::from(r.2) - i64::from(r.1);
            }
        }
        (i64::from(self.ranges[index].0) + diff + recover_offset(value) as i64) as u32
    }

    pub fn map_result(&self, pos: Pos, assoc: Assoc) -> MapResult {
        let p = i64::from(pos.get());
        let mut diff = 0i64;
        for (i, &r) in self.ranges.iter().enumerate() {
            let start = i64::from(r.0) - if self.inverted { diff } else { 0 };
            if start > p {
                break;
            }
            let (old_size, new_size) = self.sizes(r);
            let end = start + old_size;
            if p <= end {
                let side = if old_size == 0 {
                    assoc.sign()
                } else if p == start {
                    -1
                } else if p == end {
                    1
                } else {
                    assoc.sign()
                };
                let result = start + diff + if side < 0 { 0 } else { new_size };
                let hit = if assoc.sign() < 0 { start } else { end };
                let recover = (p != hit).then(|| make_recover(i as u64, (p - start) as u64));
                let mut del = 0;
                if old_size > 0 {
                    del |= if p == start {
                        DEL_AFTER
                    } else if p == end {
                        DEL_BEFORE
                    } else {
                        DEL_ACROSS
                    };
                    if if assoc.sign() < 0 { p != start } else { p != end } {
                        del |= DEL_SIDE;
                    }
                }
                return MapResult { pos: Pos::new(result as u32), del_info: del, recover };
            }
            diff += new_size - old_size;
        }
        MapResult { pos: Pos::new((p + diff) as u32), del_info: 0, recover: None }
    }

    pub fn map(&self, pos: Pos, assoc: Assoc) -> Pos {
        self.map_result(pos, assoc).pos
    }

    /// Calls `f(old_start, old_end, new_start, new_end)` for each changed range.
    pub fn for_each(&self, mut f: impl FnMut(u32, u32, u32, u32)) {
        let mut diff = 0i64;
        for &r in &self.ranges {
            let start = i64::from(r.0);
            let old_start = start - if self.inverted { diff } else { 0 };
            let new_start = start + if self.inverted { 0 } else { diff };
            let (old_size, new_size) = self.sizes(r);
            f(old_start as u32, (old_start + old_size) as u32, new_start as u32, (new_start + new_size) as u32);
            diff += new_size - old_size;
        }
    }

    pub fn invert(&self) -> StepMap {
        StepMap { ranges: self.ranges.clone(), inverted: !self.inverted }
    }

    /// A map that shifts everything at or after the start by `n`.
    pub fn offset(n: i64) -> StepMap {
        match n {
            0 => StepMap::empty(),
            n if n < 0 => StepMap::new(vec![(0, (-n) as u32, 0)]),
            n => StepMap::new(vec![(0, 0, n as u32)]),
        }
    }
}

/// A sequence of maps, optionally with mirrored pairs (a map and the map that undid it), over the window
/// `[from, to)`. Cloning and slicing share the maps; appending copies them first.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Mapping {
    maps: Arc<Vec<StepMap>>,
    mirror: Arc<Vec<usize>>,
    from: usize,
    to: usize,
}

impl Mapping {
    pub fn new() -> Self {
        Self::default()
    }
    /// Every map, whatever the window.
    pub fn maps(&self) -> &[StepMap] {
        &self.maps
    }
    /// Number of maps in the window.
    pub fn len(&self) -> usize {
        self.to - self.from
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// The window `[from, to)` of this mapping (indices are absolute, as ProseMirror's `slice`).
    pub fn slice(&self, from: usize, to: usize) -> Mapping {
        Mapping { maps: self.maps.clone(), mirror: self.mirror.clone(), from, to }
    }
    pub fn slice_from(&self, from: usize) -> Mapping {
        self.slice(from, self.maps.len())
    }
    pub fn append_map(&mut self, map: StepMap, mirrors: Option<usize>) {
        Arc::make_mut(&mut self.maps).push(map);
        self.to = self.maps.len();
        if let Some(m) = mirrors {
            let n = self.maps.len() - 1;
            let mirror = Arc::make_mut(&mut self.mirror);
            mirror.push(n);
            mirror.push(m);
        }
    }
    pub fn get_mirror(&self, n: usize) -> Option<usize> {
        let i = self.mirror.iter().position(|&m| m == n)?;
        Some(self.mirror[if i % 2 == 1 { i - 1 } else { i + 1 }])
    }

    pub fn map(&self, pos: Pos, assoc: Assoc) -> Pos {
        self.map_result(pos, assoc).pos
    }

    pub fn map_result(&self, pos: Pos, assoc: Assoc) -> MapResult {
        let mut del_info = 0;
        let mut pos = pos;
        let mut i = self.from;
        while i < self.to {
            let result = self.maps[i].map_result(pos, assoc);
            if let Some(rec) = result.recover {
                if let Some(corr) = self.get_mirror(i).filter(|&c| c > i && c < self.to) {
                    pos = Pos::new(self.maps[corr].recover(rec));
                    i = corr + 1;
                    continue;
                }
            }
            del_info |= result.del_info;
            pos = result.pos;
            i += 1;
        }
        MapResult { pos, del_info, recover: None }
    }
}
