// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//
// The register words in LIVERPOOL_TILE_MODE and LIVERPOOL_MACROTILE_MODE are the values the
// 8-pipe branch of cik_tiling_mode_table_init() in the Linux radeon driver (drivers/gpu/drm/
// radeon/cik.c) programs. That file carries this notice, kept here for the table:
//
//   Copyright 2012 Advanced Micro Devices, Inc.
//
//   Permission is hereby granted, free of charge, to any person obtaining a copy of this
//   software and associated documentation files (the "Software"), to deal in the Software
//   without restriction, including without limitation the rights to use, copy, modify, merge,
//   publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons
//   to whom the Software is furnished to do so, subject to the following conditions:
//
//   The above copyright notice and this permission notice shall be included in all copies or
//   substantial portions of the Software.
//
//   THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED,
//   INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR
//   PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE COPYRIGHT HOLDER(S) OR AUTHOR(S) BE
//   LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
//   OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
//   DEALINGS IN THE SOFTWARE.

//! Liverpool's tile-mode tables and their decoding.
//!
//! A GFX7 surface names a row of `GB_TILE_MODE0..31` by index (the T#'s `TILING_INDEX`,
//! `CB_COLOR*_ATTRIB.TILE_MODE_INDEX`, `DB_Z_INFO.TILE_MODE_INDEX`). The guest never programs
//! that table — the OS does, at GPU init — so its contents come from the driver that writes it
//! for CIK parts with 8 pipes: the PS4's `DB_DEPTH_INFO` capture reports `PIPE_CONFIG = 12`
//! (`ADDR_SURF_P8_32x32_16x16`), the configuration that branch programs (see
//! `docs/research/port-tiling.md` for the evidence chain and what is still an assumption).
//!
//! Field positions are those of `GB_TILE_MODE0` and `GB_MACROTILE_MODE0` in the same driver's
//! `cikd.h` and in Mesa's `src/amd/registers/gfx7.json`. The decoding follows AMD AddrLib's
//! `CiLib::ReadGbTileMode` / `ReadGbMacroTileCfg` (Mesa `src/amd/addrlib/src/r800/ciaddrlib.cpp`).

/// `GB_ADDR_CONFIG.ROW_SIZE` the tables are built for. The 8-pipe branch writes
/// `TILE_SPLIT(split_equal_to_row_size)` into slots 4 and 7, so the two depth slots that split
/// at the row size depend on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowSize {
    /// 2 KiB (`ADDR_SURF_TILE_SPLIT_2KB`): the default, see the review log.
    Kib2,
    /// 4 KiB (`ADDR_SURF_TILE_SPLIT_4KB`).
    Kib4,
}

impl RowSize {
    /// The row size in bytes (AddrLib's `m_rowSize`).
    pub fn bytes(self) -> u32 {
        match self {
            RowSize::Kib2 => 2048,
            RowSize::Kib4 => 4096,
        }
    }
}

/// `GB_TILE_MODE0..31`, 8-pipe branch, 2 KiB row size.
pub const LIVERPOOL_TILE_MODE: [u32; 32] = [
    0x0080_0310, // 0: 2D thin, depth order, P8_32x32_16x16, split 64 B
    0x0080_0b10, // 1: 2D thin, depth order, split 128 B
    0x0080_1310, // 2: 2D thin, depth order, split 256 B
    0x0080_1b10, // 3: 2D thin, depth order, split 512 B
    0x0080_2b10, // 4: 2D thin, depth order, split = row size (2 KiB)
    0x0080_0308, // 5: 1D thin, depth order
    0x0080_1318, // 6: PRT 2D thin, depth order, split 256 B
    0x0080_2b18, // 7: PRT 2D thin, depth order, split = row size
    0x0000_0304, // 8: linear aligned
    0x0000_0308, // 9: 1D thin, display order
    0x0200_0310, // 10: 2D thin, display order, sample split 2
    0x0200_0294, // 11: PRT thin, display order, P8_32x32_8x16, sample split 2
    0x0200_0318, // 12: PRT 2D thin, display order, sample split 2
    0x0040_0308, // 13: 1D thin, thin order
    0x0240_0310, // 14: 2D thin, thin order, sample split 2
    0,           // 15: not programmed
    0x0240_0294, // 16: PRT thin, thin order, P8_32x32_8x16, sample split 2
    0x0240_0318, // 17: PRT 2D thin, thin order, sample split 2
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,           // 18..=26: not programmed
    0x00c0_0308, // 27: 1D thin, rotated order
    0x02c0_0310, // 28: 2D thin, rotated order, sample split 2
    0x02c0_0294, // 29: PRT thin, rotated order, P8_32x32_8x16, sample split 2
    0x02c0_0318, // 30: PRT 2D thin, rotated order, sample split 2
    0,           // 31: not programmed
];

/// `GB_MACROTILE_MODE0..15`, 8-pipe branch. Rows 0-7 are the normal ones, 8-15 the PRT ones.
pub const LIVERPOOL_MACROTILE_MODE: [u32; 16] = [
    0xe8, // 0: bank width 1, bank height 4, aspect 4, 16 banks
    0xd4, // 1: 1, 2, 2, 16
    0xd0, // 2: 1, 1, 2, 16
    0xd0, // 3: 1, 1, 2, 16
    0x80, // 4: 1, 1, 1, 8
    0x40, // 5: 1, 1, 1, 4
    0x00, // 6: 1, 1, 1, 2
    0,    // 7: not programmed
    0xec, // 8: 1, 8, 4, 16
    0xe8, // 9: 1, 4, 4, 16
    0xd4, // 10: 1, 2, 2, 16
    0xd0, // 11: 1, 1, 2, 16
    0x80, // 12: 1, 1, 1, 8
    0x40, // 13: 1, 1, 1, 4
    0x00, // 14: 1, 1, 1, 2
    0,    // 15: not programmed
];

/// `GB_TILE_MODE*.ARRAY_MODE` (bits 5:2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArrayMode {
    /// 0, `ARRAY_LINEAR_GENERAL`.
    LinearGeneral,
    /// 1, `ARRAY_LINEAR_ALIGNED`.
    LinearAligned,
    /// 2, `ARRAY_1D_TILED_THIN1`.
    Tiled1dThin1,
    /// 4, `ARRAY_2D_TILED_THIN1`.
    Tiled2dThin1,
    /// 5, `ARRAY_PRT_TILED_THIN1`.
    PrtTiledThin1,
    /// 6, `ARRAY_PRT_2D_TILED_THIN1`.
    PrtTiled2dThin1,
    /// Any other encoding (thick and 3D modes); none appears in the Liverpool table.
    Other(u8),
}

/// `GB_TILE_MODE*.MICRO_TILE_MODE_NEW` (bits 24:22): the element order inside an 8x8 micro tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MicroTileMode {
    /// 0, `ADDR_SURF_DISPLAY_MICRO_TILING` (AddrLib `ADDR_DISPLAYABLE`).
    Display,
    /// 1, `ADDR_SURF_THIN_MICRO_TILING` (AddrLib `ADDR_NON_DISPLAYABLE`).
    Thin,
    /// 2, `ADDR_SURF_DEPTH_MICRO_TILING` (AddrLib `ADDR_DEPTH_SAMPLE_ORDER`).
    Depth,
    /// 3, `ADDR_SURF_ROTATED_MICRO_TILING` (AddrLib `ADDR_ROTATED`).
    Rotated,
    /// Reserved encodings.
    Other(u8),
}

/// `GB_TILE_MODE*.PIPE_CONFIG` (bits 10:6). Only the two 8-pipe configurations Liverpool's
/// table uses are named.
#[allow(non_camel_case_types)] // the hardware enumerant names
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PipeConfig {
    /// 10, `ADDR_SURF_P8_32x32_8x16` (the PRT slots 11, 16 and 29).
    P8_32x32_8x16,
    /// 12, `ADDR_SURF_P8_32x32_16x16` (every other programmed slot; the console's `DB_DEPTH_INFO`).
    P8_32x32_16x16,
    /// Any other value.
    Other(u8),
}

impl PipeConfig {
    /// Pipes the configuration spreads a surface over (`SiLib::GetPipePerSurf`), or `None` for a
    /// configuration this crate does not model.
    pub fn num_pipes(self) -> Option<u32> {
        match self {
            PipeConfig::P8_32x32_8x16 | PipeConfig::P8_32x32_16x16 => Some(8),
            PipeConfig::Other(_) => None,
        }
    }
}

/// One decoded `GB_TILE_MODE` word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileMode {
    /// `ARRAY_MODE`.
    pub array_mode: ArrayMode,
    /// `MICRO_TILE_MODE_NEW`.
    pub micro_tile_mode: MicroTileMode,
    /// `PIPE_CONFIG`.
    pub pipe_config: PipeConfig,
    /// For a depth-order slot, `TILE_SPLIT` in bytes (`64 << field`); for any other slot the
    /// `SAMPLE_SPLIT` factor (`1 << field`). AddrLib keeps both in `tileSplitBytes` the same way.
    pub tile_split: u32,
}

impl TileMode {
    /// Decode a `GB_TILE_MODE` register word.
    pub fn decode(word: u32) -> TileMode {
        let field = |shift: u32, bits: u32| (word >> shift) & ((1 << bits) - 1);
        let array_mode = match field(2, 4) {
            0 => ArrayMode::LinearGeneral,
            1 => ArrayMode::LinearAligned,
            2 => ArrayMode::Tiled1dThin1,
            4 => ArrayMode::Tiled2dThin1,
            5 => ArrayMode::PrtTiledThin1,
            6 => ArrayMode::PrtTiled2dThin1,
            v => ArrayMode::Other(v as u8),
        };
        let micro_tile_mode = match field(22, 3) {
            0 => MicroTileMode::Display,
            1 => MicroTileMode::Thin,
            2 => MicroTileMode::Depth,
            3 => MicroTileMode::Rotated,
            v => MicroTileMode::Other(v as u8),
        };
        let pipe_config = match field(6, 5) {
            10 => PipeConfig::P8_32x32_8x16,
            12 => PipeConfig::P8_32x32_16x16,
            v => PipeConfig::Other(v as u8),
        };
        let tile_split = if micro_tile_mode == MicroTileMode::Depth {
            64 << field(11, 3)
        } else {
            1 << field(25, 2)
        };
        TileMode {
            array_mode,
            micro_tile_mode,
            pipe_config,
            tile_split,
        }
    }
}

/// One decoded `GB_MACROTILE_MODE` word (AddrLib's `ADDR_TILEINFO` bank fields).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MacroTileMode {
    /// `BANK_WIDTH`: micro tiles per bank horizontally.
    pub bank_width: u32,
    /// `BANK_HEIGHT`: micro tiles per bank vertically.
    pub bank_height: u32,
    /// `MACRO_TILE_ASPECT`.
    pub macro_aspect: u32,
    /// `NUM_BANKS`.
    pub banks: u32,
}

impl MacroTileMode {
    /// Decode a `GB_MACROTILE_MODE` register word.
    pub fn decode(word: u32) -> MacroTileMode {
        let field = |shift: u32| (word >> shift) & 3;
        MacroTileMode {
            bank_width: 1 << field(0),
            bank_height: 1 << field(2),
            macro_aspect: 1 << field(4),
            banks: 2 << field(6),
        }
    }
}

/// Liverpool's tile tables for one row size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tables {
    row_size: RowSize,
    macro_rows: &'static [u32],
}

impl Tables {
    /// The tables Liverpool runs with, for `row_size` (see [`RowSize`]).
    pub fn liverpool(row_size: RowSize) -> Tables {
        Tables {
            row_size,
            macro_rows: &LIVERPOOL_MACROTILE_MODE,
        }
    }

    /// Liverpool's slots with only the given macro rows, so tests can reach a missing row.
    #[cfg(test)]
    pub(crate) fn with_macro_rows(row_size: RowSize, macro_rows: &'static [u32]) -> Tables {
        Tables {
            row_size,
            macro_rows,
        }
    }

    /// The row size the tables were built for.
    pub fn row_size(&self) -> RowSize {
        self.row_size
    }

    /// The `GB_TILE_MODE` word of slot `index`, or `None` past slot 31.
    pub fn tile_mode_word(&self, index: u8) -> Option<u32> {
        let w = *LIVERPOOL_TILE_MODE.get(usize::from(index))?;
        // Slots 4 and 7 split at the row size: TILE_SPLIT field 5 (2 KiB) or 6 (4 KiB).
        Some(match (index, self.row_size) {
            (4 | 7, RowSize::Kib4) => (w & !(7 << 11)) | (6 << 11),
            _ => w,
        })
    }

    /// Slot `index` decoded, or `None` past slot 31.
    pub fn tile_mode(&self, index: u8) -> Option<TileMode> {
        self.tile_mode_word(index).map(TileMode::decode)
    }

    /// Macro row `index` decoded, or `None` past the last row (15).
    pub fn macro_tile_mode(&self, index: usize) -> Option<MacroTileMode> {
        self.macro_rows
            .get(index)
            .map(|&w| MacroTileMode::decode(w))
    }
}
