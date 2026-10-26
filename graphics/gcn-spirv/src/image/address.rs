// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Specialize an AddrLib-checked Layout, rather than maintain another tile table.
//! A macro tile has a power-of-two footprint. The macro row is ordinary arithmetic;
//! within it the thin single-slice address is an XOR permutation of coordinate bits
//! (including bank/pipe XORs from higher coordinates). Basis vectors are evaluated
//! by Layout itself. Tests compare this decomposition with Layout at every texel.

use crate::spv::Spv;
use opgpu_tiling::{ArrayMode, Layout};
use rspirv::spirv::{Op, Word};

#[derive(Debug)]
pub(super) struct Plan {
    pitch: u32,
    width: u32,
    height: u32,
    bytes: u64,
    x: [u64; 14],
    y: [u64; 14],
}

impl Plan {
    pub fn new(l: Layout) -> Self {
        let surf = l.surface();
        let (width, height) = match l.tile_mode().array_mode {
            ArrayMode::LinearGeneral | ArrayMode::LinearAligned => (1, 1),
            ArrayMode::Tiled1dThin1 => (8, 8),
            _ => (l.pitch_align(), l.height_align()),
        };
        let bytes = u64::from(width) * u64::from(height) * u64::from(surf.element_bytes);
        let pitch = surf.pitch / width;
        let base = |x: u32, y: u32| {
            (u64::from(y / height) * u64::from(pitch) + u64::from(x / width)) * bytes
        };
        Self {
            pitch,
            width,
            height,
            bytes,
            x: std::array::from_fn(|b| l.offset(1 << b, 0, 0) ^ base(1 << b, 0)),
            y: std::array::from_fn(|b| l.offset(0, 1 << b, 0) ^ base(0, 1 << b)),
        }
    }

    pub fn emit(&self, s: &mut Spv, x: Word, y: Word) -> Result<Word, rspirv::dr::Error> {
        let t = s.u64();
        let x64 = s.op1(Op::UConvert, t, x)?;
        let y64 = s.op1(Op::UConvert, t, y)?;
        let (sx, sy) = (
            s.u32c(self.width.trailing_zeros()),
            s.u32c(self.height.trailing_zeros()),
        );
        let col = s.shr(t, x64, sx)?;
        let row = s.shr(t, y64, sy)?;
        let p = s.u64c(u64::from(self.pitch));
        let row = s.op2(Op::IMul, t, row, p)?;
        let index = s.add(t, row, col)?;
        let bytes = s.u64c(self.bytes);
        let mut off = s.op2(Op::IMul, t, index, bytes)?;
        for (v, deltas) in [(x64, self.x), (y64, self.y)] {
            for (b, d) in deltas.into_iter().enumerate().filter(|(_, d)| *d != 0) {
                let bit = s.u64c(1 << b);
                let bit = s.and(t, v, bit)?;
                let set = s.nz64(bit)?;
                let (d, z) = (s.u64c(d), s.u64c(0));
                let val = s.select(t, set, d, z)?;
                off = s.xor(t, off, val)?;
            }
        }
        Ok(off)
    }

    #[cfg(test)]
    fn offset(&self, x: u32, y: u32) -> u64 {
        let mut off = (u64::from(y / self.height) * u64::from(self.pitch)
            + u64::from(x / self.width))
            * self.bytes;
        for b in 0..14 {
            if x >> b & 1 != 0 {
                off ^= self.x[b];
            }
            if y >> b & 1 != 0 {
                off ^= self.y[b];
            }
        }
        off
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opgpu_tiling::{RowSize, Surface, Tables};

    #[test]
    fn basis_is_the_checked_layout_including_non_power_of_two_macro_rows() {
        let tables = Tables::liverpool(RowSize::Kib2);
        let mut checked = 0;
        for tile_index in [0, 1, 2, 3, 4, 5, 8, 9, 10, 13, 14, 27, 28] {
            for element_bytes in [1, 2, 4, 8, 16] {
                let Ok(base) = Layout::new(
                    &tables,
                    Surface {
                        tile_index,
                        element_bytes,
                        pitch: 1024,
                        height: 1024,
                    },
                ) else {
                    continue;
                };
                if base
                    .macro_geometry()
                    .is_some_and(|g| g.tile_split_bytes < 64 * element_bytes)
                {
                    continue; // Explicit Resource admission error: split micro tiles.
                }
                for cols in [1, 3, 5] {
                    let l = Layout::new(
                        &tables,
                        Surface {
                            pitch: base.pitch_align() * cols,
                            height: base.height_align() * 3,
                            ..base.surface()
                        },
                    )
                    .unwrap();
                    let p = Plan::new(l);
                    for y in 0..l.surface().height {
                        for x in 0..l.surface().pitch {
                            assert_eq!(p.offset(x, y), l.offset(x, y, 0), "{l:?}: {x},{y}");
                            checked += 1;
                        }
                    }
                    // High bits exercise bank/pipe XOR beyond the first macro row.
                    for y in [127, 1023, 8191, 16383] {
                        for x in [127, 1023, 8191, 16383] {
                            assert_eq!(p.offset(x, y), l.offset(x, y, 0));
                        }
                    }
                }
            }
        }
        assert!(checked > 100_000);
    }
}
