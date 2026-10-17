// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Mip chains: the size, tile mode and offset of every level of a GFX7 surface.
//!
//! The rules are AMD AddrLib's (Mesa `src/amd/addrlib`, MIT), restated for single-sample
//! thin surfaces on Liverpool's table:
//!
//! * level size: `Lib::ComputeMipLevel` / `SiLib::HwlComputeMipLevel` (`width = basePitch >>
//!   level`, height `>> level`), `ElemLib::AdjustSurfaceInfo` (pixels to elements, BCn level 0
//!   aligned to 4 first), `Lib::PostComputeMipLevel` (levels above 0, and level 0 of a
//!   `pow2Pad` surface, padded to powers of two in width, height and slices);
//! * 2D to 1D degrade: `EgBasedLib::ComputeSurfaceMipLevelTileMode` (smaller than one macro
//!   tile, or a bank/pipe interleave larger than the tile footprint), then
//!   `CiLib::HwlPostCheckTileIndex` (the first table slot with the 1D mode and the same micro
//!   order);
//! * padding: `EgBasedLib::ComputeSurfaceInfoLinear/MicroTiled/MacroTiled` with
//!   `SiLib::HwlGetPitchAlignmentLinear`, `HwlGetSizeAdjustmentLinear` and
//!   `HwlGetSizeAdjustmentMicroTiled`;
//! * level offsets: Mesa `ac_surface.c` `gfx6_compute_level` (each level starts at the
//!   running size aligned to that level's base alignment; all slices of a level are
//!   together).
//!
//! `tests/addrlib_mips.rs` checks every level of 1191 chains against AddrLib itself.

use opgpu_tiling::{ArrayMode, Layout, MicroTileMode, Surface, Tables, PIPE_INTERLEAVE_BYTES};

use crate::format::Element;

/// How the slices of a surface behave across levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shape {
    /// `n` array slices at every level (a plain 2D texture is `Array(1)`).
    Array(u32),
    /// `faces` cube faces (6 per cube) at every level.
    Cube(u32),
    /// A volume `depth` slices deep at level 0, halving per level.
    Volume(u32),
}

/// What a chain is computed from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChainInput {
    /// Tile-mode slot of level 0.
    pub tile_index: u8,
    /// The element.
    pub element: Element,
    /// Level 0 pitch in pixels (the T# `PITCH + 1`; AddrLib's `basePitch`).
    pub base_pitch: u32,
    /// Level 0 height in pixels (the T# `HEIGHT + 1`).
    pub height: u32,
    /// Slice behaviour.
    pub shape: Shape,
    /// Number of levels (`LAST_LEVEL + 1` for a T#).
    pub levels: u32,
    /// Level 0 is padded to powers of two too (T# `POW2_PAD`; AddrLib `flags.pow2Pad`, which
    /// Mesa sets for every mipmapped surface).
    pub pow2_pad: bool,
}

/// One level of a chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    /// Level number.
    pub level: u32,
    /// Tile-mode slot after any degrade.
    pub tile_index: u8,
    /// Padded pitch in elements.
    pub pitch: u32,
    /// Padded height in rows of elements.
    pub height: u32,
    /// Slices stored for this level (padded to a power of two above level 0).
    pub slices: u32,
    /// Base alignment of the level in bytes.
    pub base_align: u32,
    /// Bytes of the whole level (all slices).
    pub size: u64,
    /// Byte offset of the level from the surface base.
    pub offset: u64,
    /// The level's addressing.
    pub layout: Layout,
}

/// Why a chain cannot be computed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MipError {
    /// The tiling crate refuses a level.
    Tiling(u32, opgpu_tiling::Error),
    /// A degraded level needs a 1D slot with the same micro order and the table has none.
    NoDegradeSlot(u8),
    /// Only 1x1 and 4x4 (BCn) elements are modelled.
    UnsupportedBlock(Element),
    /// No levels.
    Empty,
}

fn np2(v: u32) -> u32 {
    v.max(1).next_power_of_two()
}

fn align(v: u32, a: u32) -> u32 {
    v.div_ceil(a) * a
}

/// A probe extent that is a multiple of every alignment the table can produce.
const PROBE: u32 = 1 << 14;

/// The 1D thin slot a degraded level uses: the first table entry with the 1D mode and the
/// same micro order (AddrLib `CiLib::HwlPostCheckTileIndex`), except that a 128-bit element
/// is always non-displayable (`CiLib::HwlSetupTileInfo`: "128 bpp tiling must be
/// non-displayable").
fn degrade_slot(tables: &Tables, tile_index: u8, bytes: u32) -> Option<u8> {
    let from = tables.tile_mode(tile_index)?;
    let order = match from.micro_tile_mode {
        MicroTileMode::Depth => MicroTileMode::Depth,
        _ if bytes == 16 => MicroTileMode::Thin,
        m => m,
    };
    (0..32u8).find(|&i| {
        tables.tile_mode_word(i).is_some_and(|w| w != 0)
            && tables.tile_mode(i).is_some_and(|t| {
                t.array_mode == ArrayMode::Tiled1dThin1 && t.micro_tile_mode == order
            })
    })
}

/// Compute every level of a chain.
pub fn chain(tables: &Tables, input: &ChainInput) -> Result<Vec<Level>, MipError> {
    if input.levels == 0 {
        return Err(MipError::Empty);
    }
    let e = input.element;
    if !((e.block_w == 1 && e.block_h == 1) || (e.block_w == 4 && e.block_h == 4)) {
        return Err(MipError::UnsupportedBlock(e));
    }
    let bytes = e.bytes;
    let mut out = Vec::with_capacity(input.levels as usize);
    let mut total = 0u64;
    for l in 0..input.levels {
        let (mut w_px, mut h_px) = if l == 0 {
            (input.base_pitch.max(1), input.height.max(1))
        } else {
            ((input.base_pitch >> l).max(1), (input.height >> l).max(1))
        };
        if e.is_block() && l == 0 {
            w_px = align(w_px, 4);
            h_px = align(h_px, 4);
        }
        let mut w = w_px.div_ceil(e.block_w);
        let mut h = h_px.div_ceil(e.block_h);
        let mut slices = match input.shape {
            Shape::Array(n) | Shape::Cube(n) => n.max(1),
            Shape::Volume(d) => (d >> l).max(1),
        };
        if l > 0 || input.pow2_pad {
            w = np2(w);
            h = np2(h);
            slices = np2(slices);
        }

        let mut slot = input.tile_index;
        let probe = |slot: u8| {
            Layout::new(
                tables,
                Surface {
                    tile_index: slot,
                    element_bytes: bytes,
                    pitch: PROBE,
                    height: PROBE,
                },
            )
            .map_err(|err| MipError::Tiling(l, err))
        };
        let mut p = probe(slot)?;
        if let (true, Some(g)) = (l > 0, p.macro_geometry()) {
            let per_tile = (64 * bytes).min(g.tile_split_bytes);
            let t1 = per_tile * g.pipes * g.banks.bank_width * g.banks.macro_aspect;
            let t2 = per_tile * g.banks.bank_width * g.banks.bank_height;
            if w < p.pitch_align()
                || h < p.height_align()
                || PIPE_INTERLEAVE_BYTES > t1
                || PIPE_INTERLEAVE_BYTES > t2
            {
                slot = degrade_slot(tables, slot, bytes).ok_or(MipError::NoDegradeSlot(slot))?;
                p = probe(slot)?;
            }
        }

        let mode = p.tile_mode().array_mode;
        let (pitch, height, base_align) = match mode {
            ArrayMode::LinearAligned => {
                let pa = (64 / bytes).max(8);
                let mut pitch = align(w, pa);
                let slice_align = u64::from((PIPE_INTERLEAVE_BYTES / bytes).max(64));
                while (u64::from(pitch) * u64::from(h)) % slice_align != 0 {
                    pitch += pa;
                }
                (pitch, h, PIPE_INTERLEAVE_BYTES)
            }
            ArrayMode::LinearGeneral => (w, h, bytes),
            ArrayMode::Tiled1dThin1 => {
                let mut pitch = align(w, 8);
                let height = align(h, 8);
                while (u64::from(pitch) * u64::from(height) * u64::from(bytes))
                    % u64::from(PIPE_INTERLEAVE_BYTES)
                    != 0
                {
                    pitch += 8;
                }
                (pitch, height, PIPE_INTERLEAVE_BYTES)
            }
            _ => (
                align(w, p.pitch_align()),
                align(h, p.height_align()),
                p.base_align(),
            ),
        };
        let layout = Layout::new(
            tables,
            Surface {
                tile_index: slot,
                element_bytes: bytes,
                pitch,
                height,
            },
        )
        .map_err(|err| MipError::Tiling(l, err))?;
        let size = layout.slice_bytes() * u64::from(slices);
        let offset = total.div_ceil(u64::from(base_align)) * u64::from(base_align);
        total = offset + size;
        out.push(Level {
            level: l,
            tile_index: slot,
            pitch,
            height,
            slices,
            base_align,
            size,
            offset,
            layout,
        });
    }
    Ok(out)
}

/// Bytes from the base to the end of the last level.
pub fn chain_bytes(levels: &[Level]) -> u64 {
    levels.last().map_or(0, |l| l.offset + l.size)
}
