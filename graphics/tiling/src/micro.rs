// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The element order inside one 8x8 micro tile.
//!
//! This is AMD AddrLib's `Lib::ComputePixelIndexWithinMicroTile` (Mesa
//! `src/amd/addrlib/src/core/addrlib1.cpp`) for thin (single-slice) micro tiles: the six address
//! bits of an element inside its micro tile are a fixed permutation of the low three bits of
//! `x` and `y`, chosen by the micro tile order and, for the display and rotated orders, by the
//! element size.

use crate::table::MicroTileMode;

/// Side of a micro tile, in elements (`MicroTileWidth` / `MicroTileHeight` in AddrLib).
pub const MICRO_TILE_DIM: u32 = 8;
/// Elements in one micro tile (`MicroTilePixels`).
pub const MICRO_TILE_ELEMENTS: u32 = MICRO_TILE_DIM * MICRO_TILE_DIM;

/// An input bit of the permutation: bit `n` of `x` or of `y`.
#[derive(Clone, Copy)]
enum B {
    X(u32),
    Y(u32),
}
use B::{X, Y};

/// Bits 0..6 of the element index, lowest first, per order and element size.
fn order(mode: MicroTileMode, element_bytes: u32) -> Option<[B; 6]> {
    Some(match mode {
        // ADDR_NON_DISPLAYABLE and ADDR_DEPTH_SAMPLE_ORDER share one order, for every size.
        MicroTileMode::Thin | MicroTileMode::Depth => [X(0), Y(0), X(1), Y(1), X(2), Y(2)],
        MicroTileMode::Display => match element_bytes {
            1 => [X(0), X(1), X(2), Y(1), Y(0), Y(2)],
            2 => [X(0), X(1), X(2), Y(0), Y(1), Y(2)],
            4 => [X(0), X(1), Y(0), X(2), Y(1), Y(2)],
            8 => [X(0), Y(0), X(1), X(2), Y(1), Y(2)],
            16 => [Y(0), X(0), X(1), X(2), Y(1), Y(2)],
            _ => return None,
        },
        MicroTileMode::Rotated => match element_bytes {
            1 => [Y(0), Y(1), Y(2), X(1), X(0), X(2)],
            2 => [Y(0), Y(1), Y(2), X(0), X(1), X(2)],
            4 => [Y(0), Y(1), X(0), Y(2), X(1), X(2)],
            8 => [Y(0), X(0), Y(1), X(1), X(2), Y(2)],
            // AddrLib asserts for a 128-bit rotated element: there is no such order.
            _ => return None,
        },
        MicroTileMode::Other(_) => return None,
    })
}

/// Index (0..64) of element `(x, y)` inside its micro tile, or `None` for an order and element
/// size the hardware has no order for. Only the low three bits of `x` and `y` matter.
pub fn element_index(mode: MicroTileMode, element_bytes: u32, x: u32, y: u32) -> Option<u32> {
    let bits = order(mode, element_bytes)?;
    Some(bits.iter().enumerate().fold(0, |acc, (i, b)| {
        let v = match *b {
            X(n) => (x >> n) & 1,
            Y(n) => (y >> n) & 1,
        };
        acc | (v << i)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_order_is_a_bijection_over_the_tile() {
        for mode in [
            MicroTileMode::Thin,
            MicroTileMode::Depth,
            MicroTileMode::Display,
            MicroTileMode::Rotated,
        ] {
            for bytes in [1, 2, 4, 8, 16] {
                let Some(_) = element_index(mode, bytes, 0, 0) else {
                    continue;
                };
                let mut seen = [false; 64];
                for y in 0..8 {
                    for x in 0..8 {
                        let i = element_index(mode, bytes, x, y).unwrap() as usize;
                        assert!(!seen[i], "{mode:?} {bytes} B: index {i} twice");
                        seen[i] = true;
                    }
                }
            }
        }
    }

    #[test]
    fn thin_order_interleaves_x_and_y() {
        // The unemups4 known answers for the non-displayable order, kept.
        let t = |x, y| element_index(MicroTileMode::Thin, 4, x, y).unwrap();
        assert_eq!(t(0, 0), 0);
        assert_eq!(t(1, 0), 0b000001);
        assert_eq!(t(0, 1), 0b000010);
        assert_eq!(t(2, 0), 0b000100);
        assert_eq!(t(7, 7), 0b111111);
    }

    #[test]
    fn display_order_at_32bpp_keeps_two_x_bits_together() {
        // ADDR_DISPLAYABLE, 32 bpp: x0, x1, y0, x2, y1, y2.
        let d = |x, y| element_index(MicroTileMode::Display, 4, x, y).unwrap();
        assert_eq!(d(1, 0), 1);
        assert_eq!(d(2, 0), 2);
        assert_eq!(d(0, 1), 4);
        assert_eq!(d(4, 0), 8);
        assert_eq!(d(0, 2), 16);
        assert_eq!(d(0, 4), 32);
    }

    #[test]
    fn no_order_for_rotated_128bit() {
        assert_eq!(element_index(MicroTileMode::Rotated, 16, 0, 0), None);
        assert_eq!(element_index(MicroTileMode::Display, 3, 0, 0), None);
    }
}
