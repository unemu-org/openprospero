// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! GFX7 CMASK of a single-sample, tiled, single-slice colour target: one 4-bit element per
//! 8x8-pixel tile, spread over the pipes in 256-byte interleave chunks.
//!
//! READ: AMD AddrLib (Mesa `src/amd/addrlib`, MIT), the GFX7 path of
//! `AddrComputeCmaskAddrFromCoord` for a tiled, non-TC-compatible CMASK:
//! `Lib::ComputeCmaskAddrFromCoord` -> `SiLib::HwlComputeXmaskAddrFromCoord` (factor 2),
//! with `Lib::ComputeCmaskInfo` / `ComputeTileDataWidthAndHeight` (`CmaskCacheBits` 1024,
//! `CmaskElemBits` 4), `SiLib::TileCoordToMaskElementIndex` and `SiLib::ComputePipeFromCoord`
//! (`ADDR_TM_2D_TILED_THIN1`, no pipe swizzle). Mesa `ac_surface.c` `ac_compute_cmask`
//! gives the same cache-line shape (64x32 tiles for eight pipes) and the slice size and
//! `CMASK_SLICE.TILE_MAX` radeonsi programs.
//! <https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/addrlib/src/r800/siaddrlib.cpp>
//! <https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/addrlib/src/core/addrlib1.cpp>
//! <https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/common/ac_surface.c>
//!
//! Only the two eight-pipe configurations Liverpool programs are modelled; any other is
//! `None`, never guessed.

use opgpu_tiling::{PipeConfig, PIPE_INTERLEAVE_BYTES};

/// Pixels per CMASK element in each direction (AddrLib `MicroTileWidth/Height`).
pub const TILE: u32 = 8;

/// CMASK element value of a fast-cleared single-sample tile: it reads as
/// `CB_COLOR*_CLEAR_WORD0/1`. READ: Mesa `ac_descriptors.h` `CMASK_NOAA_COLOR_CLEAR_REG`.
pub const CLEARED: u8 = 0x0;
/// CMASK element value of a tile whose pixels are in memory. READ: Mesa `ac_descriptors.h`
/// `CMASK_NOAA_COLOR_EXPANDED`.
pub const EXPANDED: u8 = 0xf;

/// The CMASK of one slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cmask {
    pipe_config: PipeConfig,
    /// Padded pitch in pixels (a multiple of the cache-line width).
    pitch: u32,
    /// Padded height in pixels (a multiple of the cache-line height).
    height: u32,
}

impl Cmask {
    /// The CMASK of a target whose level 0 is `pitch` x `height` pixels (the padded values the
    /// CB is programmed with), or `None` for a pipe configuration this module does not model.
    pub fn new(pipe_config: PipeConfig, pitch: u32, height: u32) -> Option<Self> {
        // ComputeTileDataWidthAndHeight(4, 1024, 8 pipes): width 256 halves while it exceeds
        // height * 2 * pipes -> 64 x 4, i.e. a 512 x 256-pixel cache line (Mesa: cl 64x32).
        match pipe_config {
            PipeConfig::P8_32x32_8x16 | PipeConfig::P8_32x32_16x16 => {}
            PipeConfig::Other(_) => return None,
        }
        let (w, h) = Self::cache_line();
        Some(Self {
            pipe_config,
            pitch: pitch.checked_next_multiple_of(w)?,
            height: height.checked_next_multiple_of(h)?,
        })
    }

    /// Cache-line footprint in pixels: `(macroWidth, macroHeight)` of AddrLib.
    const fn cache_line() -> (u32, u32) {
        (512, 256)
    }

    const fn pipes() -> u32 {
        8
    }

    /// Bytes of the slice: one nibble per tile of the padded extent, aligned to
    /// [`Cmask::base_align`] (Mesa `cmask_slice_size`). Every address [`Cmask::nibble`]
    /// returns lies below this; with an odd number of cache lines the pipe interleave leaves
    /// the last chunk half used, so the alignment is part of the addressed range.
    pub fn bytes(&self) -> usize {
        let elements = u64::from(self.pitch) * u64::from(self.height) / 128;
        elements.next_multiple_of(u64::from(self.base_align())) as usize
    }

    /// Required alignment of the CMASK base: pipes * 256 B (`ComputeCmaskBaseAlign`,
    /// Mesa `cmask_alignment_log2`).
    pub fn base_align(&self) -> u32 {
        Self::pipes() * PIPE_INTERLEAVE_BYTES
    }

    /// `CB_COLOR*_CMASK_SLICE.TILE_MAX` values a driver may program for this slice:
    /// legacy Mesa `ac_compute_cmask` (cache-line-padded extent), corrected Mesa
    /// (base-aligned slice bytes / 128 - 1), and AddrLib `ComputeCmaskInfo` (height padded
    /// further until the slice is base-aligned). All describe the same single-slice addresses.
    /// Mesa correction: <https://github.com/chaotic-cx/mesa-mirror/commit/4c54a5d55830acde132026f1de8bb681e1e25daa>.
    pub fn tile_max(&self) -> [u32; 3] {
        let blocks = |h: u32| (u64::from(self.pitch) * u64::from(h) / (128 * 128)) as u32;
        let legacy_mesa = blocks(self.height).saturating_sub(1);
        let mesa = (self.bytes() / 128).saturating_sub(1) as u32;
        let mut height = self.height;
        let align = u64::from(self.base_align());
        while (u64::from(self.pitch) * u64::from(height) / 128) % align != 0 {
            height += Self::cache_line().1;
        }
        [legacy_mesa, mesa, blocks(height).saturating_sub(1)]
    }

    /// Padded pitch and height in pixels.
    pub fn extent(&self) -> (u32, u32) {
        (self.pitch, self.height)
    }

    /// Byte offset and bit shift (0 or 4) of the element for the tile holding pixel `(x, y)`
    /// of slice 0. `x` and `y` must lie inside [`Cmask::extent`].
    pub fn nibble(&self, x: u32, y: u32) -> (usize, u32) {
        debug_assert!(x < self.pitch && y < self.height);
        let bit = |v: u32, n: u32| (v >> n) & 1;
        let (tx, ty) = (x / TILE, y / TILE);
        let (tx0, tx1, tx2) = (bit(tx, 0), bit(tx, 1), bit(tx, 2));
        let (ty0, ty1, ty2) = (bit(ty, 0), bit(ty, 1), bit(ty, 2));
        // TileCoordToMaskElementIndex: macroShift 1 and two index bits for both configs.
        // ComputePipeFromCoord with x3..x5 = tx bits 0..2, y3..y5 = ty bits 0..2.
        let (elem_idx, pipe) = match self.pipe_config {
            PipeConfig::P8_32x32_8x16 => (
                tx1 << 1 | (tx1 ^ ty1),
                (tx1 ^ ty0 ^ tx2) | (tx0 ^ ty1) << 1 | (tx2 ^ ty2) << 2,
            ),
            _ => (
                tx1 << 1 | (tx1 ^ ty0),
                (tx0 ^ ty0 ^ tx1) | (tx1 ^ ty1) << 1 | (tx2 ^ ty2) << 2,
            ),
        };
        let (mw, mh) = Self::cache_line();
        let pitch_in_cl = u64::from(self.pitch / mw);
        let macro_number = u64::from(x / mw) + u64::from(y / mh) * pitch_in_cl;
        // 256 elements of 4 bits per pipe and cache line (tileNumPerPipe).
        let macro_offset = macro_number * 256 * 4;
        let micro_x = (x % mw) / TILE / 4;
        let micro_y = (y % mh) / TILE / 4;
        let micro_number = u64::from(micro_x + micro_y * (mw / TILE / 4)) << 1;
        // elemIdxBits (2) != microShift (1): the low two bits become the element index.
        let micro_number = (micro_number >> 2 << 2) + u64::from(elem_idx);
        let total = micro_number * 4 + macro_offset;
        let chunk = u64::from(PIPE_INTERLEAVE_BYTES) * 8;
        let bits = total % chunk
            + u64::from(pipe) * chunk
            + total / chunk * chunk * u64::from(Self::pipes());
        ((bits / 8) as usize, (bits % 8) as u32)
    }

    /// The element for the tile holding pixel `(x, y)` in `bytes` (the slice).
    pub fn get(&self, bytes: &[u8], x: u32, y: u32) -> u8 {
        let (at, shift) = self.nibble(x, y);
        (bytes[at] >> shift) & 0xf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Known answers from a line-by-line transliteration of the AddrLib functions named in the
    // module documentation (GFX7 tiled CMASK, 256-byte pipe interleave), run over the Mesa
    // copy in mesa-ps4. Columns: x, y, byte, bit.
    const P16X16_1920X1088: [(u32, u32, usize, u32); 16] = [
        (0, 0, 0, 0),
        (8, 0, 256, 0),
        (16, 0, 769, 4),
        (24, 0, 513, 4),
        (32, 0, 1024, 0),
        (0, 8, 256, 4),
        (8, 8, 0, 4),
        (0, 16, 512, 0),
        (56, 24, 1281, 0),
        (64, 0, 2, 0),
        (504, 248, 383, 0),
        (512, 0, 128, 0),
        (0, 256, 4096, 0),
        (1912, 1080, 18843, 0),
        (1000, 600, 9902, 4),
        (136, 72, 36, 4),
    ];
    const P8X16_1920X1088: [(u32, u32, usize, u32); 16] = [
        (0, 0, 0, 0),
        (8, 0, 512, 0),
        (16, 0, 257, 4),
        (24, 0, 769, 4),
        (32, 0, 1280, 0),
        (0, 8, 256, 0),
        (8, 8, 768, 0),
        (0, 16, 512, 4),
        (56, 24, 1281, 0),
        (64, 0, 2, 0),
        (504, 248, 383, 0),
        (512, 0, 128, 0),
        (0, 256, 4096, 0),
        (1912, 1080, 18843, 0),
        (1000, 600, 9390, 4),
        (136, 72, 804, 0),
    ];

    #[test]
    fn addresses_match_addrlib() {
        for (config, vectors) in [
            (PipeConfig::P8_32x32_16x16, &P16X16_1920X1088),
            (PipeConfig::P8_32x32_8x16, &P8X16_1920X1088),
        ] {
            let c = Cmask::new(config, 1920, 1088).unwrap();
            assert_eq!(c.extent(), (2048, 1280));
            for &(x, y, byte, bit) in vectors {
                assert_eq!(c.nibble(x, y), (byte, bit), "{config:?} ({x},{y})");
                // Any pixel of the same tile names the same element.
                assert_eq!(c.nibble(x + 7, y + 7), (byte, bit));
            }
        }
        // 1280x720: the cache-line row offset follows the padded pitch (1536 px).
        let c = Cmask::new(PipeConfig::P8_32x32_16x16, 1280, 720).unwrap();
        assert_eq!(c.nibble(0, 256), (2176, 0));
        assert_eq!(c.nibble(1000, 600), (7854, 4));
    }

    #[test]
    fn sizes_and_tile_max_match_mesa_and_addrlib() {
        let c = Cmask::new(PipeConfig::P8_32x32_16x16, 1920, 1088).unwrap();
        assert_eq!(
            (c.bytes(), c.tile_max(), c.base_align()),
            (20480, [159, 159, 159], 2048)
        );
        // 64x64 -> 512x256: legacy Mesa uses 1024 B (TILE_MAX 7); corrected Mesa uses
        // the aligned 2048 B slice (15). AddrLib pads the height to 512 (also 15).
        let c = Cmask::new(PipeConfig::P8_32x32_16x16, 64, 64).unwrap();
        assert_eq!((c.bytes(), c.tile_max()), (2048, [7, 15, 15]));
        // 1280x720 -> 1536x768: 9216 B aligned to 10240; legacy Mesa 71, corrected
        // Mesa 79, AddrLib (height 1024) 95.
        let c = Cmask::new(PipeConfig::P8_32x32_16x16, 1280, 720).unwrap();
        assert_eq!((c.bytes(), c.tile_max()), (10240, [71, 79, 95]));
        assert!(Cmask::new(PipeConfig::Other(0), 64, 64).is_none());
    }

    #[test]
    fn aligned_slice_tile_max_is_accepted_for_different_extents() {
        for config in [PipeConfig::P8_32x32_16x16, PipeConfig::P8_32x32_8x16] {
            for (pitch, height, bytes, expected) in [
                (512, 768, 4096, [23, 31, 31]),
                (1536, 256, 4096, [23, 31, 47]),
                (2560, 256, 6144, [39, 47, 79]),
                (1280, 720, 10240, [71, 79, 95]),
            ] {
                let c = Cmask::new(config, pitch, height).unwrap();
                assert_eq!(c.bytes(), bytes, "{config:?} {pitch}x{height}");
                assert_eq!(
                    c.tile_max().as_slice(),
                    expected,
                    "{config:?} {pitch}x{height}"
                );
            }
        }
    }

    #[test]
    fn every_tile_of_the_padded_slice_has_its_own_element() {
        for config in [PipeConfig::P8_32x32_16x16, PipeConfig::P8_32x32_8x16] {
            let c = Cmask::new(config, 1280, 720).unwrap();
            let (w, h) = c.extent();
            let mut seen = vec![0u8; c.bytes()];
            for y in (0..h).step_by(8) {
                for x in (0..w).step_by(8) {
                    let (at, shift) = c.nibble(x, y);
                    assert_eq!(seen[at] >> shift & 0xf, 0, "{config:?} ({x},{y})");
                    seen[at] |= 0xf << shift;
                }
            }
            // Nine cache lines: eight pipes x 128 B of the last 2 KiB chunk stay unused.
            let used: u32 = seen.iter().map(|b| b.count_ones()).sum();
            assert_eq!(used / 4, (w / 8) * (h / 8));
            assert!(seen[..8192].iter().all(|&b| b == 0xff));
        }
    }
}
