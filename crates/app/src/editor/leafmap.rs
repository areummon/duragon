//! Rendered leaf bytes and document positions, both ways.
//!
//! A leaf is one textblock as the text layout sees it. Plain text counts the same UTF-8 bytes in both spaces, so a text
//! segment maps one to one. The two other kinds do not:
//!
//! - an **opaque** run (a note link, later a rendered formula) is one document position that the caret cannot enter and
//!   many leaf bytes;
//! - a **hidden** run (the source of a rendered formula) is many document positions and no leaf bytes.
use std::ops::Range;

use duragon_editor::{Assoc, Pos};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Seg {
    Text { pos: u32, byte: usize, len: usize },
    Opaque { pos: Range<u32>, bytes: Range<usize> },
    Hidden { pos: Range<u32>, byte: usize },
}

impl Seg {
    fn pos(&self) -> Range<u32> {
        match self {
            Seg::Text { pos, len, .. } => *pos..*pos + *len as u32,
            Seg::Opaque { pos, .. } | Seg::Hidden { pos, .. } => pos.clone(),
        }
    }

    fn bytes(&self) -> Range<usize> {
        match self {
            Seg::Text { byte, len, .. } => *byte..*byte + *len,
            Seg::Opaque { bytes, .. } => bytes.clone(),
            Seg::Hidden { byte, .. } => *byte..*byte,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeafMap {
    start: Pos,
    segs: std::sync::Arc<[Seg]>,
    pos_len: u32,
    byte_len: usize,
}

/// Appends segments in document order. The projection calls it as it walks a textblock's children.
pub struct LeafMapBuilder {
    start: Pos,
    segs: Vec<Seg>,
    pos: u32,
    byte: usize,
}

impl LeafMapBuilder {
    /// `start` is the position of the textblock's content start.
    pub fn new(start: Pos) -> Self {
        Self { start, segs: Vec::new(), pos: 0, byte: 0 }
    }

    pub fn byte(&self) -> usize {
        self.byte
    }

    /// `len` bytes of text, the same count in the document and in the leaf.
    pub fn text(&mut self, len: usize) {
        if len == 0 {
            return;
        }
        match self.segs.last_mut() {
            Some(Seg::Text { len: l, .. }) => *l += len,
            _ => self.segs.push(Seg::Text { pos: self.pos, byte: self.byte, len }),
        }
        self.pos += len as u32;
        self.byte += len;
    }

    /// One document position drawn as `bytes` leaf bytes the caret cannot enter.
    pub fn opaque(&mut self, doc_len: u32, bytes: usize) {
        self.segs.push(Seg::Opaque { pos: self.pos..self.pos + doc_len, bytes: self.byte..self.byte + bytes });
        self.pos += doc_len;
        self.byte += bytes;
    }

    /// `doc_len` document positions that take no room in the leaf.
    pub fn hidden(&mut self, doc_len: u32) {
        if doc_len == 0 {
            return;
        }
        self.segs.push(Seg::Hidden { pos: self.pos..self.pos + doc_len, byte: self.byte });
        self.pos += doc_len;
    }

    pub fn finish(self) -> LeafMap {
        LeafMap { start: self.start, segs: self.segs.into(), pos_len: self.pos, byte_len: self.byte }
    }
}

impl LeafMap {
    /// The same map for a textblock whose content starts `origin` positions later. A projected block is cached without
    /// its place in the document, so the view shifts it by where the block is now.
    pub fn shifted(&self, origin: Pos) -> LeafMap {
        LeafMap { start: Pos::new(self.start.get() + origin.get()), segs: self.segs.clone(), pos_len: self.pos_len, byte_len: self.byte_len }
    }

    /// Inserts a zero-document-width opaque atom (such as an inline `q-mark` widget) at `byte_at`,
    /// shifting all subsequent leaf byte offsets by `added_bytes` while preserving document positions.
    pub fn insert_opaque_zero(&self, byte_at: usize, added_bytes: usize) -> Self {
        let mut out = Vec::with_capacity(self.segs.len() + 2);
        let mut inserted = false;
        let mut shift = 0usize;
        for seg in self.segs.iter() {
            match seg {
                Seg::Text { pos, byte, len } => {
                    let b_end = *byte + *len;
                    if !inserted && byte_at >= *byte && byte_at <= b_end {
                        let left = byte_at - *byte;
                        let right = b_end - byte_at;
                        if left > 0 {
                            out.push(Seg::Text { pos: *pos, byte: *byte + shift, len: left });
                        }
                        let split_pos = *pos + left as u32;
                        out.push(Seg::Opaque {
                            pos: split_pos..split_pos,
                            bytes: (byte_at + shift)..(byte_at + shift + added_bytes),
                        });
                        shift += added_bytes;
                        inserted = true;
                        if right > 0 {
                            out.push(Seg::Text { pos: split_pos, byte: byte_at + shift, len: right });
                        }
                    } else {
                        out.push(Seg::Text { pos: *pos, byte: *byte + shift, len: *len });
                    }
                }
                Seg::Opaque { pos, bytes } => {
                    if !inserted && byte_at <= bytes.start {
                        out.push(Seg::Opaque {
                            pos: pos.start..pos.start,
                            bytes: (byte_at + shift)..(byte_at + shift + added_bytes),
                        });
                        shift += added_bytes;
                        inserted = true;
                    }
                    out.push(Seg::Opaque {
                        pos: pos.clone(),
                        bytes: (bytes.start + shift)..(bytes.end + shift),
                    });
                }
                Seg::Hidden { pos, byte } => {
                    if !inserted && byte_at <= *byte {
                        out.push(Seg::Opaque {
                            pos: pos.start..pos.start,
                            bytes: (byte_at + shift)..(byte_at + shift + added_bytes),
                        });
                        shift += added_bytes;
                        inserted = true;
                    }
                    out.push(Seg::Hidden { pos: pos.clone(), byte: *byte + shift });
                }
            }
        }
        if !inserted {
            let end_pos = self.pos_len;
            let end_byte = self.byte_len + shift;
            out.push(Seg::Opaque {
                pos: end_pos..end_pos,
                bytes: end_byte..(end_byte + added_bytes),
            });
            shift += added_bytes;
        }
        Self {
            start: self.start,
            segs: out.into(),
            pos_len: self.pos_len,
            byte_len: self.byte_len + shift,
        }
    }

    /// The position of the first character.
    pub fn start(&self) -> Pos {
        self.start
    }

    /// The position after the last character.
    pub fn end(&self) -> Pos {
        Pos::new(self.start.get() + self.pos_len)
    }

    /// The length of the leaf's text in bytes.
    pub fn byte_len(&self) -> usize {
        self.byte_len
    }

    /// Whether `p` lies in this textblock's content.
    pub fn contains(&self, p: Pos) -> bool {
        (self.start..=self.end()).contains(&p)
    }

    /// The leaf byte a caret at `p` sits at. A position inside hidden text is where the hidden run starts in the
    /// leaf. A position inside an opaque run cannot be a caret, but a range end can be one: it snaps to the run's near edge.
    pub fn to_byte(&self, p: Pos) -> usize {
        let at = p.get().saturating_sub(self.start.get()).min(self.pos_len);
        for seg in self.segs.iter() {
            let pos = seg.pos();
            if at < pos.start {
                break;
            }
            match seg {
                Seg::Text { byte, .. } if at <= pos.end => return byte + (at - pos.start) as usize,
                Seg::Opaque { bytes, .. } if pos.is_empty() && at == pos.start => return bytes.end,
                Seg::Opaque { bytes, .. } if at <= pos.start => return bytes.start,
                Seg::Opaque { bytes, .. } if at <= pos.end => return bytes.end,
                Seg::Hidden { byte, .. } if at <= pos.end => return *byte,
                _ => {}
            }
        }
        self.byte_len
    }

    /// The position for a caret at leaf `byte`. Where a byte stands for several positions (either side of a hidden run,
    /// inside an opaque run), `assoc` picks the earlier (`Before`) or later (`After`) one.
    pub fn to_pos(&self, byte: usize, assoc: Assoc) -> Pos {
        let byte = byte.min(self.byte_len);
        let mut found: Option<u32> = None;
        for seg in self.segs.iter() {
            let bytes = seg.bytes();
            if byte < bytes.start {
                break;
            }
            let pos = seg.pos();
            let here = match seg {
                Seg::Text { pos, .. } if byte <= bytes.end => Some(pos + (byte - bytes.start) as u32),
                Seg::Opaque { .. } if byte <= bytes.end => Some(match (byte == bytes.start, byte == bytes.end) {
                    (true, false) => pos.start,
                    (false, true) => pos.end,
                    _ if assoc == Assoc::After => pos.end,
                    _ => pos.start,
                }),
                Seg::Hidden { .. } if byte == bytes.start => Some(if assoc == Assoc::After { pos.end } else { pos.start }),
                _ => None,
            };
            if let Some(p) = here {
                match assoc {
                    Assoc::Before => return self.abs(p),
                    Assoc::After => found = Some(found.map_or(p, |f| f.max(p))),
                }
            }
        }
        self.abs(found.unwrap_or(self.pos_len))
    }

    /// The leaf byte range of the opaque run at document position `p`, if one starts there.
    pub fn opaque_at(&self, p: Pos) -> Option<Range<usize>> {
        let at = p.get().checked_sub(self.start.get())?;
        self.segs.iter().find_map(|s| match s {
            Seg::Opaque { pos, bytes } if pos.start == at => Some(bytes.clone()),
            _ => None,
        })
    }

    /// Each opaque run as its document position and leaf bytes, in order.
    pub fn opaques(&self) -> impl Iterator<Item = (Pos, Range<usize>)> + '_ {
        self.segs.iter().filter_map(|s| match s {
            Seg::Opaque { pos, bytes } => Some((Pos::new(self.start.get() + pos.start), bytes.clone())),
            _ => None,
        })
    }

    /// Whether `p` is a position a caret may take: not inside a hidden run.
    pub fn is_caret_position(&self, p: Pos) -> bool {
        let at = p.get().saturating_sub(self.start.get());
        !self.segs.iter().any(|s| matches!(s, Seg::Hidden { pos, .. } if pos.start < at && at < pos.end))
    }

    fn abs(&self, rel: u32) -> Pos {
        Pos::new(self.start.get() + rel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> LeafMap {
        // "ab", a note link drawn as 5 bytes, "c", 4 hidden positions, "de"
        let mut b = LeafMapBuilder::new(Pos::new(10));
        b.text(2);
        b.opaque(1, 5);
        b.text(1);
        b.hidden(4);
        b.text(2);
        b.finish()
    }

    #[test]
    fn text_maps_one_to_one() {
        let m = map();
        assert_eq!(m.to_byte(Pos::new(11)), 1);
        assert_eq!(m.to_pos(1, Assoc::Before), Pos::new(11));
    }

    #[test]
    fn an_opaque_run_is_one_position_and_many_bytes() {
        let m = map();
        assert_eq!(m.to_byte(Pos::new(12)), 2);
        assert_eq!(m.to_byte(Pos::new(13)), 7);
        assert_eq!(m.to_pos(2, Assoc::Before), Pos::new(12));
        assert_eq!(m.to_pos(7, Assoc::Before), Pos::new(13));
        assert_eq!(m.to_pos(4, Assoc::Before), Pos::new(12));
        assert_eq!(m.to_pos(4, Assoc::After), Pos::new(13));
        assert_eq!(m.opaque_at(Pos::new(12)), Some(2..7));
    }

    #[test]
    fn a_hidden_run_has_no_bytes() {
        let m = map();
        assert_eq!(m.to_byte(Pos::new(14)), 8);
        assert_eq!(m.to_byte(Pos::new(16)), 8);
        assert_eq!(m.to_byte(Pos::new(18)), 8);
        assert_eq!(m.to_pos(8, Assoc::Before), Pos::new(14));
        assert_eq!(m.to_pos(8, Assoc::After), Pos::new(18));
        assert!(m.is_caret_position(Pos::new(14)) && !m.is_caret_position(Pos::new(16)));
    }
}
