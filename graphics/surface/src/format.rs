// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! What one addressable element of a surface is: its size and the pixel block it covers.
//!
//! No host format is chosen here. The tables follow AMD AddrLib's element library
//! (`ElemLib::GetBitsPerPixel` / `AdjustSurfaceInfo`), which is what the surface layout
//! rules are written against; `tests/addrlib_mips.rs` checks every entry against AddrLib.

use opgpu_drawstate::regs::enums;

/// One addressable element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Element {
    /// Bytes per element.
    pub bytes: u32,
    /// Pixels the element covers in x (4 for BCn).
    pub block_w: u32,
    /// Pixels the element covers in y (4 for BCn).
    pub block_h: u32,
}

impl Element {
    const fn plain(bytes: u32) -> Self {
        Element {
            bytes,
            block_w: 1,
            block_h: 1,
        }
    }

    const fn bc(bytes: u32) -> Self {
        Element {
            bytes,
            block_w: 4,
            block_h: 4,
        }
    }

    /// Whether the element is a 4x4 block (AddrLib `IsBlockCompressed`).
    pub fn is_block(&self) -> bool {
        self.block_w > 1
    }
}

/// Why a format has no element this crate can address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormatError {
    /// `INVALID` or a reserved code.
    Invalid(u32),
    /// 96-bit `32_32_32`: AddrLib addresses it as three 32-bit elements per pixel with a
    /// special linear-only path.
    Bits96,
    /// FMASK formats (multisample metadata).
    Fmask(u32),
    /// 1-bit formats (8 pixels per byte).
    Bits1(u32),
    /// `32_AS_*` aliases.
    Alias(u32),
}

/// The element of a `SQ_IMG_RSRC_WORD1.DATA_FORMAT` (`IMG_DATA_FORMAT`) value.
pub fn image_element(data_format: u32) -> Result<Element, FormatError> {
    use enums::img_data_format as f;
    Ok(match data_format {
        f::IMG_DATA_FORMAT_8 | f::IMG_DATA_FORMAT_4_4 => Element::plain(1),
        f::IMG_DATA_FORMAT_16
        | f::IMG_DATA_FORMAT_8_8
        | f::IMG_DATA_FORMAT_5_6_5
        | f::IMG_DATA_FORMAT_1_5_5_5
        | f::IMG_DATA_FORMAT_5_5_5_1
        | f::IMG_DATA_FORMAT_4_4_4_4
        | f::IMG_DATA_FORMAT_6_5_5
        // AddrLib's PACKED_GBGR/BGRG: 16 bits per pixel.
        | f::IMG_DATA_FORMAT_GB_GR
        | f::IMG_DATA_FORMAT_BG_RG => Element::plain(2),
        f::IMG_DATA_FORMAT_32
        | f::IMG_DATA_FORMAT_16_16
        | f::IMG_DATA_FORMAT_10_11_11
        | f::IMG_DATA_FORMAT_11_11_10
        | f::IMG_DATA_FORMAT_10_10_10_2
        | f::IMG_DATA_FORMAT_2_10_10_10
        | f::IMG_DATA_FORMAT_8_8_8_8
        | f::IMG_DATA_FORMAT_8_24
        | f::IMG_DATA_FORMAT_24_8
        | f::IMG_DATA_FORMAT_5_9_9_9 => Element::plain(4),
        f::IMG_DATA_FORMAT_32_32 | f::IMG_DATA_FORMAT_16_16_16_16 | f::IMG_DATA_FORMAT_X24_8_32 => {
            Element::plain(8)
        }
        f::IMG_DATA_FORMAT_32_32_32_32 => Element::plain(16),
        f::IMG_DATA_FORMAT_BC1 | f::IMG_DATA_FORMAT_BC4 => Element::bc(8),
        f::IMG_DATA_FORMAT_BC2
        | f::IMG_DATA_FORMAT_BC3
        | f::IMG_DATA_FORMAT_BC5
        | f::IMG_DATA_FORMAT_BC6
        | f::IMG_DATA_FORMAT_BC7 => Element::bc(16),
        f::IMG_DATA_FORMAT_32_32_32 => return Err(FormatError::Bits96),
        f::IMG_DATA_FORMAT_1 | f::IMG_DATA_FORMAT_1_REVERSED => {
            return Err(FormatError::Bits1(data_format))
        }
        f::IMG_DATA_FORMAT_32_AS_8 | f::IMG_DATA_FORMAT_32_AS_8_8 | f::IMG_DATA_FORMAT_32_AS_32_32_32_32 => {
            return Err(FormatError::Alias(data_format))
        }
        v if (f::IMG_DATA_FORMAT_FMASK8_S2_F1..=f::IMG_DATA_FORMAT_FMASK64_S16_F8).contains(&v) => {
            return Err(FormatError::Fmask(v))
        }
        v => return Err(FormatError::Invalid(v)),
    })
}

/// The element of a `CB_COLOR<n>_INFO.FORMAT` (`ColorFormat`) value.
pub fn color_element(format: u32) -> Result<Element, FormatError> {
    use enums::color_format as c;
    Ok(Element::plain(match format {
        c::COLOR_8 => 1,
        c::COLOR_16
        | c::COLOR_8_8
        | c::COLOR_5_6_5
        | c::COLOR_1_5_5_5
        | c::COLOR_5_5_5_1
        | c::COLOR_4_4_4_4 => 2,
        c::COLOR_32
        | c::COLOR_16_16
        | c::COLOR_10_11_11
        | c::COLOR_11_11_10
        | c::COLOR_10_10_10_2
        | c::COLOR_2_10_10_10
        | c::COLOR_8_8_8_8
        | c::COLOR_8_24
        | c::COLOR_24_8 => 4,
        c::COLOR_32_32 | c::COLOR_16_16_16_16 | c::COLOR_X24_8_32_FLOAT => 8,
        c::COLOR_32_32_32_32 => 16,
        v => return Err(FormatError::Invalid(v)),
    }))
}

/// Bytes per element of a `DB_Z_INFO.FORMAT` (`ZFormat`) value: `Z_16` 2, `Z_24` and
/// `Z_32_FLOAT` 4 (Z_24 is stored in 32 bits, AddrLib bpp 32).
pub fn depth_element(z_format: u32) -> Result<Element, FormatError> {
    use enums::zformat as z;
    Ok(Element::plain(match z_format {
        z::Z_16 => 2,
        z::Z_24 | z::Z_32_FLOAT => 4,
        v => return Err(FormatError::Invalid(v)),
    }))
}

/// Bytes per element of a `DB_STENCIL_INFO.FORMAT` value: `STENCIL_8` is one byte.
pub fn stencil_element(format: u32) -> Result<Element, FormatError> {
    match format {
        enums::stencil_format::STENCIL_8 => Ok(Element::plain(1)),
        v => Err(FormatError::Invalid(v)),
    }
}

/// A format as the hardware states it: the data format, the number format and the
/// element they make. Names come from gfx7.json.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Format {
    /// Which enum `data_format` belongs to.
    pub kind: FormatKind,
    /// `IMG_DATA_FORMAT`, `ColorFormat`, `ZFormat` or `StencilFormat` value.
    pub data_format: u32,
    /// `IMG_NUM_FORMAT` (T#) or `SurfaceNumber` (CB); 0 for depth and stencil.
    pub num_format: u32,
    /// The addressable element.
    pub element: Element,
}

/// Which register the format came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormatKind {
    /// T# `DATA_FORMAT` / `NUM_FORMAT`.
    Image,
    /// `CB_COLOR<n>_INFO` `FORMAT` / `NUMBER_TYPE`.
    Color,
    /// `DB_Z_INFO.FORMAT`.
    Depth,
    /// `DB_STENCIL_INFO.FORMAT`.
    Stencil,
}

impl Format {
    /// The gfx7.json name of the data format.
    pub fn data_format_name(&self) -> Option<&'static str> {
        let table = match self.kind {
            FormatKind::Image => enums::img_data_format::ALL,
            FormatKind::Color => enums::color_format::ALL,
            FormatKind::Depth => enums::zformat::ALL,
            FormatKind::Stencil => enums::stencil_format::ALL,
        };
        table
            .iter()
            .find(|&&(_, v)| v == self.data_format)
            .map(|&(n, _)| n)
    }

    /// The gfx7.json name of the number format.
    pub fn num_format_name(&self) -> Option<&'static str> {
        let table = match self.kind {
            FormatKind::Image => enums::img_num_format::ALL,
            FormatKind::Color => enums::surface_number::ALL,
            _ => return None,
        };
        table
            .iter()
            .find(|&&(_, v)| v == self.num_format)
            .map(|&(n, _)| n)
    }
}
