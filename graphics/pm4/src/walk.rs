// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Walk a command buffer packet by packet.
//!
//! The caller hands over the buffer's bytes and the GPU VA they were read from. Nothing
//! here assumes the bytes live at that VA in host memory; the VA is only used to label
//! each item (chapter 09, S11: guest addresses go through the MAP table, never through
//! an identity mapping). Every read is bounds-checked: a command buffer is guest data.

use crate::header::{Header, PacketType};
use crate::packet::{decode_type3, Op};
use crate::words::Words;

/// One step of the walk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item<'a> {
    /// A Type-3 packet. `INDIRECT_BUFFER` shows up here as [`Op::Jump`] and is not followed.
    Type3 {
        /// GPU VA of the header.
        va: u64,
        /// The header.
        header: Header,
        /// The decoded body.
        op: Op<'a>,
    },
    /// A Type-0 register write run.
    Type0 {
        /// GPU VA of the header.
        va: u64,
        /// The header ([`Header::type0_base`] is the first register).
        header: Header,
        /// Values for consecutive registers.
        values: Words<'a>,
    },
    /// A Type-2 filler dword.
    Type2 {
        /// GPU VA of the dword.
        va: u64,
        /// The dword (bits \[29:0\] are padding).
        header: Header,
    },
    /// `PKT3_NOP_PAD`: a header-only NOP.
    NopPad {
        /// GPU VA of the dword.
        va: u64,
    },
    /// A Type-1 dword. The type is reserved, so no driver emits it; the walk reports it
    /// and moves on by one dword.
    Type1 {
        /// GPU VA of the dword.
        va: u64,
        /// The dword.
        header: Header,
    },
    /// A Type-0/3 header whose body runs past the end of the buffer. Ends the walk.
    Truncated {
        /// GPU VA of the header.
        va: u64,
        /// The header.
        header: Header,
        /// Body dwords the header asks for.
        need: usize,
        /// Body dwords left in the buffer.
        have: usize,
    },
    /// One to three bytes after the last whole dword. Ends the walk.
    TrailingBytes {
        /// GPU VA of the first such byte.
        va: u64,
        /// How many bytes.
        len: usize,
    },
}

impl Item<'_> {
    /// GPU VA of the item.
    pub fn va(&self) -> u64 {
        match *self {
            Item::Type3 { va, .. }
            | Item::Type0 { va, .. }
            | Item::Type2 { va, .. }
            | Item::NopPad { va }
            | Item::Type1 { va, .. }
            | Item::Truncated { va, .. }
            | Item::TrailingBytes { va, .. } => va,
        }
    }

    /// The jump, when the item is an `INDIRECT_BUFFER`/`INDIRECT_BUFFER_CONST`.
    pub fn jump(&self) -> Option<&crate::packet::Jump> {
        match self {
            Item::Type3 {
                op: Op::Jump(j), ..
            } => Some(j),
            _ => None,
        }
    }

    /// Whether the walk stops after this item.
    pub fn is_terminal(&self) -> bool {
        matches!(self, Item::Truncated { .. } | Item::TrailingBytes { .. })
    }
}

/// An iterator over the items of one command buffer.
#[derive(Debug, Clone)]
pub struct Walker<'a> {
    bytes: &'a [u8],
    base_va: u64,
    pos: usize,
    done: bool,
}

impl<'a> Walker<'a> {
    /// Walk `bytes`, which were read from GPU VA `base_va`.
    pub fn new(bytes: &'a [u8], base_va: u64) -> Self {
        Self::at(bytes, base_va, 0)
    }

    /// Walk `bytes` from dword `start_dw`.
    pub fn at(bytes: &'a [u8], base_va: u64, start_dw: usize) -> Self {
        Self {
            bytes,
            base_va,
            pos: start_dw.saturating_mul(4).min(bytes.len()),
            done: false,
        }
    }

    /// Byte offset of the next item.
    pub fn offset(&self) -> usize {
        self.pos
    }

    fn va_of(&self, pos: usize) -> u64 {
        self.base_va.wrapping_add(pos as u64)
    }

    fn word(&self, pos: usize) -> u32 {
        let b = &self.bytes[pos..pos + 4];
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }
}

impl<'a> Iterator for Walker<'a> {
    type Item = Item<'a>;

    fn next(&mut self) -> Option<Item<'a>> {
        if self.done || self.pos >= self.bytes.len() {
            return None;
        }
        let va = self.va_of(self.pos);
        let left = self.bytes.len() - self.pos;
        if left < 4 {
            self.done = true;
            return Some(Item::TrailingBytes { va, len: left });
        }
        let header = Header(self.word(self.pos));
        let body_start = self.pos + 4;
        match header.packet_type() {
            PacketType::Type1 => {
                self.pos = body_start;
                Some(Item::Type1 { va, header })
            }
            PacketType::Type2 => {
                self.pos = body_start;
                Some(Item::Type2 { va, header })
            }
            PacketType::Type3 if header.is_nop_pad() => {
                self.pos = body_start;
                Some(Item::NopPad { va })
            }
            ty => {
                let need = header.body_len();
                let have = (self.bytes.len() - body_start) / 4;
                if need > have {
                    self.done = true;
                    return Some(Item::Truncated {
                        va,
                        header,
                        need,
                        have,
                    });
                }
                let end = body_start + need * 4;
                let body = Words::new(&self.bytes[body_start..end]).unwrap_or_default();
                self.pos = end;
                Some(if ty == PacketType::Type3 {
                    Item::Type3 {
                        va,
                        header,
                        op: decode_type3(header, body),
                    }
                } else {
                    Item::Type0 {
                        va,
                        header,
                        values: body,
                    }
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header::{pkt0, pkt3, PKT2_NOP_PAD, PKT3_NOP_PAD};
    use crate::opcode as op;
    use crate::words::to_bytes;

    #[test]
    fn labels_items_with_the_given_va() {
        let b = to_bytes(&[pkt3(op::NOP, 0, false), 0xAA, PKT2_NOP_PAD, PKT3_NOP_PAD]);
        let items: Vec<_> = Walker::new(&b, 0x7_0000_1000).collect();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].va(), 0x7_0000_1000);
        assert_eq!(items[1].va(), 0x7_0000_1008);
        assert_eq!(items[2], Item::NopPad { va: 0x7_0000_100C });
    }

    #[test]
    fn trailing_bytes_end_the_walk() {
        let mut b = to_bytes(&[PKT2_NOP_PAD]);
        b.extend([1, 2]);
        let items: Vec<_> = Walker::new(&b, 0).collect();
        assert_eq!(items[1], Item::TrailingBytes { va: 4, len: 2 });
        assert!(items[1].is_terminal());
    }

    #[test]
    fn type0_body() {
        let b = to_bytes(&[pkt0(0xA0B4, 1), 5, 6]);
        let items: Vec<_> = Walker::new(&b, 0).collect();
        let Item::Type0 { header, values, .. } = items[0] else {
            panic!()
        };
        assert_eq!(header.type0_base(), 0xA0B4);
        assert_eq!(values.to_vec(), vec![5, 6]);
    }

    #[test]
    fn start_offset() {
        let b = to_bytes(&[PKT2_NOP_PAD, pkt3(op::CLEAR_STATE, 0, false), 0]);
        let mut w = Walker::at(&b, 0x100, 1);
        assert!(matches!(w.next(), Some(Item::Type3 { va: 0x104, .. })));
        assert_eq!(w.offset(), 12);
        assert_eq!(w.next(), None);
    }
}
