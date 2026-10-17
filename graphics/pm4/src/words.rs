// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! A view of little-endian dwords over a byte slice.
//!
//! The command buffer arrives as bytes copied (or mapped) from guest memory, with no
//! promise about host alignment, so packet bodies are kept as bytes and read one dword
//! at a time instead of being cast to `&[u32]`.

use core::fmt;

/// A run of little-endian dwords borrowed from a command buffer.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Words<'a> {
    bytes: &'a [u8],
}

impl<'a> Words<'a> {
    /// View `bytes` as dwords. Returns `None` when the length is not a multiple of four.
    pub fn new(bytes: &'a [u8]) -> Option<Self> {
        bytes.len().is_multiple_of(4).then_some(Self { bytes })
    }

    /// The empty run.
    pub const EMPTY: Words<'static> = Words { bytes: &[] };

    /// Number of dwords.
    pub fn len(&self) -> usize {
        self.bytes.len() / 4
    }

    /// Whether the run holds no dwords.
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Dword `i`, or `None` past the end.
    pub fn get(&self, i: usize) -> Option<u32> {
        let b = self
            .bytes
            .get(i.checked_mul(4)?..i.checked_mul(4)?.checked_add(4)?)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Dword `i`, or zero past the end. Only for callers that checked [`Words::len`].
    pub(crate) fn at(&self, i: usize) -> u32 {
        self.get(i).unwrap_or(0)
    }

    /// The dwords from `from` to the end (empty when `from` is past the end).
    pub fn skip(&self, from: usize) -> Words<'a> {
        let start = from.saturating_mul(4).min(self.bytes.len());
        Words {
            bytes: &self.bytes[start..],
        }
    }

    /// The first `n` dwords (all of them when `n` is past the end).
    pub fn take(&self, n: usize) -> Words<'a> {
        let end = n.saturating_mul(4).min(self.bytes.len());
        Words {
            bytes: &self.bytes[..end],
        }
    }

    /// The underlying bytes.
    pub fn as_bytes(&self) -> &'a [u8] {
        self.bytes
    }

    /// Iterate the dwords in order.
    pub fn iter(&self) -> impl Iterator<Item = u32> + 'a {
        self.bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
    }

    /// Copy the dwords out.
    pub fn to_vec(&self) -> Vec<u32> {
        self.iter().collect()
    }
}

impl fmt::Debug for Words<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.iter().map(|w| format!("{w:#010x}")))
            .finish()
    }
}

/// Encode dwords as the little-endian bytes the walker reads. For tests and callers that
/// build command buffers on the host.
pub fn to_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_little_endian_and_bounds() {
        let b = to_bytes(&[0x1122_3344, 0xAABB_CCDD]);
        let w = Words::new(&b).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!(w.get(0), Some(0x1122_3344));
        assert_eq!(w.get(1), Some(0xAABB_CCDD));
        assert_eq!(w.get(2), None);
        assert_eq!(w.get(usize::MAX), None);
        assert_eq!(w.skip(1).to_vec(), vec![0xAABB_CCDD]);
        assert!(w.skip(5).is_empty());
        assert_eq!(w.take(1).to_vec(), vec![0x1122_3344]);
        assert!(Words::new(&b[..3]).is_none());
    }

    #[test]
    fn unaligned_host_bytes_are_fine() {
        let mut b = vec![0u8];
        b.extend(to_bytes(&[0xDEAD_BEEF]));
        let w = Words::new(&b[1..]).unwrap();
        assert_eq!(w.get(0), Some(0xDEAD_BEEF));
    }
}
