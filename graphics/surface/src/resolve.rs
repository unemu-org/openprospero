// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Colour targets, depth/stencil targets and T# image descriptors resolved to surfaces.

use opgpu_drawstate::descriptor::ImageRsrc;
use opgpu_drawstate::regs::{enums, fields as f};
use opgpu_drawstate::state::{ColorTarget, DepthTarget};
use opgpu_tiling::{ArrayMode, Tables};

use crate::format::{
    color_element, depth_element, image_element, stencil_element, Format, FormatError, FormatKind,
};
use crate::mip::{chain, chain_bytes, ChainInput, Level, MipError, Shape};

/// A resolved surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// What the surface is.
    pub source: Source,
    /// GPU VA of level 0, slice 0. For a colour target, slice 0 is the view's first slice
    /// (`CB_COLOR*_VIEW.SLICE_START`): see [`color_target`].
    pub base: u64,
    /// Bytes from `base` the whole surface (every level and slice) spans.
    pub bytes: u64,
    /// The format.
    pub format: Format,
    /// Every level from 0 to the last one the descriptor names, with its layout.
    pub levels: Vec<Level>,
    /// Levels the view uses (`BASE_LEVEL..=LAST_LEVEL` for a T#; 0 for targets).
    pub view_levels: (u32, u32),
    /// Slices the view uses (`BASE_ARRAY..=LAST_ARRAY`, `SLICE_START..=SLICE_MAX`).
    pub view_slices: (u32, u32),
    /// Metadata the hardware may hold for the surface: the bytes in memory are not the
    /// whole content while any of these is in use.
    pub metadata: Metadata,
}

impl Resolved {
    /// `[base, base + bytes)`.
    pub fn range(&self) -> core::ops::Range<u64> {
        self.base..self.base + self.bytes
    }
}

/// Which register block or descriptor a surface came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// `CB_COLOR<slot>_*`.
    Color(u8),
    /// The depth plane of `DB_*`.
    Depth,
    /// The stencil plane of `DB_*`.
    Stencil,
    /// A T# image descriptor.
    Image,
}

/// Compression and fast-clear metadata in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Metadata {
    /// CB: `INFO.FAST_CLEAR` (CMASK fast clear).
    pub cmask_fast_clear: bool,
    /// CB: `INFO.COMPRESSION` (FMASK).
    pub fmask: bool,
    /// DB: `DB_Z_INFO.TILE_SURFACE_ENABLE` (HTILE).
    pub htile: bool,
}

/// Why a surface was not resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The format has no addressable element here.
    Format(FormatError),
    /// More than one sample.
    Multisample(u32),
    /// The base address has bits set below the level-0 base alignment: a pipe/bank swizzle
    /// (open bead op-bmr.10) or a misaligned base. Not guessed.
    BaseSwizzle {
        /// Base address.
        base: u64,
        /// Required alignment.
        align: u32,
    },
    /// A zero base address.
    NoBase,
    /// The mip chain or a level's layout cannot be built.
    Mip(MipError),
    /// The tiling the registers state does not match the tile-mode slot they name.
    TileConfig(&'static str),
    /// The pitch the registers state is not the pitch the layout rules give.
    Pitch {
        /// Stated pitch in elements.
        stated: u32,
        /// Pitch the rules give.
        layout: u32,
    },
    /// A T# with `BASE_LEVEL > 0` whose 1D slot does not uniquely determine the
    /// visible mip addresses: level 0 may have been macro tiled.
    BaseLevelTiling,
    /// T# `TYPE` is not an image type this crate addresses (MSAA, reserved).
    ImageType(u32),
    /// The view's first slice is not a fixed byte distance from slice 0
    /// (`opgpu_tiling::Layout::slice_view`).
    SliceView(u32),
}

impl Refusal {
    /// A short label for counting refusals by kind.
    pub fn reason(&self) -> &'static str {
        match self {
            Refusal::Format(_) => "format",
            Refusal::Multisample(_) => "multisample",
            Refusal::BaseSwizzle { .. } => "base swizzle / misaligned base",
            Refusal::NoBase => "zero base",
            Refusal::Mip(MipError::Tiling(_, _)) => "tiling crate refuses the layout",
            Refusal::Mip(_) => "mip chain",
            Refusal::TileConfig(_) => "DB tiling disagrees with the slot",
            Refusal::Pitch { .. } => "pitch disagrees with the layout rules",
            Refusal::BaseLevelTiling => "BASE_LEVEL > 0 on a 1D slot",
            Refusal::ImageType(_) => "image type",
            Refusal::SliceView(_) => "view slice not at a fixed offset",
        }
    }
}

impl From<MipError> for Refusal {
    fn from(e: MipError) -> Self {
        Refusal::Mip(e)
    }
}

impl From<FormatError> for Refusal {
    fn from(e: FormatError) -> Self {
        Refusal::Format(e)
    }
}

fn check_base(base: u64, levels: &[Level]) -> Result<(), Refusal> {
    if base == 0 {
        return Err(Refusal::NoBase);
    }
    let align = levels[0].base_align;
    if !base.is_multiple_of(u64::from(align)) {
        return Err(Refusal::BaseSwizzle { base, align });
    }
    Ok(())
}

fn single(
    tables: &Tables,
    tile_index: u8,
    element: crate::format::Element,
    pitch: u32,
    height: u32,
    slices: u32,
) -> Result<Vec<Level>, Refusal> {
    let levels = chain(
        tables,
        &ChainInput {
            tile_index,
            element,
            base_pitch: pitch,
            height,
            shape: Shape::Array(slices),
            levels: 1,
            pow2_pad: false,
        },
    )?;
    if levels[0].pitch != pitch {
        return Err(Refusal::Pitch {
            stated: pitch,
            layout: levels[0].pitch,
        });
    }
    Ok(levels)
}

/// Resolve a colour target: the slices its view addresses, from the first.
///
/// The CB addresses slice `SLICE_START + n` of the surface at `CB_COLOR*_BASE` (GFX6-8 Mesa
/// `ac_init_gfx6_cb_surface`: `BASE` is the level's base, `VIEW` the first and last layer),
/// with the surface's own per-slice addressing. The result starts at the first slice:
/// `base` is that slice's address and `levels[0].layout` a slice view
/// (`opgpu_tiling::Layout::slice_view`) that keeps a 2D surface's per-slice bank rotation, so
/// slice `n` of the result is exactly surface slice `SLICE_START + n`. A view whose first
/// slice is not at a fixed byte distance is refused ([`Refusal::SliceView`]).
pub fn color_target(tables: &Tables, t: &ColorTarget) -> Result<Resolved, Refusal> {
    let element = color_element(t.format())?;
    let samples = f::cb_color0_attrib::NUM_SAMPLES.get(t.attrib);
    if samples != 0 {
        return Err(Refusal::Multisample(1 << samples));
    }
    let (first, count) = t.slices();
    let mut levels = single(
        tables,
        t.tile_mode_index() as u8,
        element,
        t.pitch_px(),
        t.height_px(),
        count,
    )?;
    let base = t.addr();
    check_base(base, &levels)?;
    // The CB strides slices by `SLICE.TILE_MAX`; the layout by its padded pitch * height.
    if (first, count) != (0, 1)
        && t.slice_px() * u64::from(element.bytes) != levels[0].layout.slice_bytes()
    {
        return Err(Refusal::SliceView(first));
    }
    let (delta, view) = levels[0]
        .layout
        .slice_view(first)
        .ok_or(Refusal::SliceView(first))?;
    levels[0].layout = view;
    let base = base + delta;
    Ok(Resolved {
        source: Source::Color(t.slot),
        base,
        bytes: chain_bytes(&levels),
        format: Format {
            kind: FormatKind::Color,
            data_format: t.format(),
            num_format: t.number_type(),
            element,
        },
        levels,
        view_levels: (0, 0),
        view_slices: (first, first + count - 1),
        metadata: Metadata {
            cmask_fast_clear: f::cb_color0_info::FAST_CLEAR.is_set(t.info),
            fmask: f::cb_color0_info::COMPRESSION.is_set(t.info),
            htile: false,
        },
    })
}

/// Compare the DB's own tiling statement (`DB_DEPTH_INFO`, `TILE_SPLIT`) with the slot the
/// plane names. On GFX7 Mesa programs only `DB_DEPTH_INFO` and `TILE_SPLIT`
/// (`ac_descriptors.c`), so those are what the DB addresses with; the slot is used here only
/// when they agree.
fn check_db_tiling(
    tables: &Tables,
    level: &Level,
    depth_info: u32,
    tile_split_field: u32,
) -> Result<(), Refusal> {
    let word = tables
        .tile_mode_word(level.tile_index)
        .ok_or(Refusal::TileConfig("TILE_MODE_INDEX"))?;
    let di = f::db_depth_info::ARRAY_MODE.get(depth_info);
    if di != (word >> 2) & 0xF {
        return Err(Refusal::TileConfig("ARRAY_MODE"));
    }
    if f::db_depth_info::PIPE_CONFIG.get(depth_info) != (word >> 6) & 0x1F {
        return Err(Refusal::TileConfig("PIPE_CONFIG"));
    }
    if let Some(g) = level.layout.macro_geometry() {
        if tile_split_field != (word >> 11) & 0x7 {
            return Err(Refusal::TileConfig("TILE_SPLIT"));
        }
        let log2 = |v: u32| v.trailing_zeros();
        for (name, field, value) in [
            (
                "BANK_WIDTH",
                f::db_depth_info::BANK_WIDTH,
                log2(g.banks.bank_width),
            ),
            (
                "BANK_HEIGHT",
                f::db_depth_info::BANK_HEIGHT,
                log2(g.banks.bank_height),
            ),
            (
                "MACRO_TILE_ASPECT",
                f::db_depth_info::MACRO_TILE_ASPECT,
                log2(g.banks.macro_aspect),
            ),
            (
                "NUM_BANKS",
                f::db_depth_info::NUM_BANKS,
                log2(g.banks.banks) - 1,
            ),
        ] {
            if field.get(depth_info) != value {
                return Err(Refusal::TileConfig(name));
            }
        }
    }
    Ok(())
}

/// Resolve the depth plane of a depth target.
pub fn depth_plane(tables: &Tables, d: &DepthTarget) -> Result<Resolved, Refusal> {
    let element = depth_element(d.z_format())?;
    let samples = f::db_z_info::NUM_SAMPLES.get(d.z_info);
    if samples != 0 {
        return Err(Refusal::Multisample(1 << samples));
    }
    let (first, count) = d.slices();
    let levels = single(
        tables,
        d.tile_mode_index() as u8,
        element,
        d.pitch_px(),
        d.height_px(),
        first + count,
    )?;
    check_db_tiling(
        tables,
        &levels[0],
        d.depth_info,
        f::db_z_info::TILE_SPLIT.get(d.z_info),
    )?;
    let base = d.z_addr();
    check_base(base, &levels)?;
    Ok(Resolved {
        source: Source::Depth,
        base,
        bytes: chain_bytes(&levels),
        format: Format {
            kind: FormatKind::Depth,
            data_format: d.z_format(),
            num_format: 0,
            element,
        },
        levels,
        view_levels: (0, 0),
        view_slices: (first, first + count - 1),
        metadata: Metadata {
            htile: d.htile(),
            ..Metadata::default()
        },
    })
}

/// Resolve the stencil plane of a depth target.
pub fn stencil_plane(tables: &Tables, d: &DepthTarget) -> Result<Resolved, Refusal> {
    // READ: gfx7.json DB_Z_INFO.NUM_SAMPLES applies to both DB planes;
    // Mesa ac_init_ds_surface emits the shared count and separate plane bases.
    // https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/common/ac_descriptors.c
    let samples = f::db_z_info::NUM_SAMPLES.get(d.z_info);
    if samples != 0 {
        return Err(Refusal::Multisample(1 << samples));
    }
    let element = stencil_element(d.stencil_format())?;
    let (first, count) = d.slices();
    let tile_index = f::db_stencil_info::TILE_MODE_INDEX.get(d.stencil_info) as u8;
    let levels = single(
        tables,
        tile_index,
        element,
        d.pitch_px(),
        d.height_px(),
        first + count,
    )?;
    check_db_tiling(
        tables,
        &levels[0],
        d.depth_info,
        f::db_stencil_info::TILE_SPLIT.get(d.stencil_info),
    )?;
    let base = u64::from(d.stencil_write_base) << 8;
    check_base(base, &levels)?;
    Ok(Resolved {
        source: Source::Stencil,
        base,
        bytes: chain_bytes(&levels),
        format: Format {
            kind: FormatKind::Stencil,
            data_format: d.stencil_format(),
            num_format: 0,
            element,
        },
        levels,
        view_levels: (0, 0),
        view_slices: (first, first + count - 1),
        metadata: Metadata {
            htile: d.htile() && !f::db_stencil_info::TILE_STENCIL_DISABLE.is_set(d.stencil_info),
            ..Metadata::default()
        },
    })
}

/// Resolve a T# image descriptor.
///
/// The T# base is level 0 (Mesa `ac_set_mutable_tex_desc_fields` adds level 0's offset, i.e.
/// nothing, on GFX6-8), `PITCH + 1` is level 0's pitch in pixels, `DEPTH + 1` is the
/// volume depth, the number of array slices, or the number of CUBES (six faces each),
/// `TILING_INDEX` is the slot of `BASE_LEVEL` (Mesa `ac_tile_mode_index(first_level)`),
/// and `POW2_PAD` says the chain was padded from level 0 (`ac_surface.c`: `pow2Pad =
/// levels > 1`).
///
/// The cube rule is the GFX6-8 one: radeonsi `si_make_texture_descriptor` and radv
/// `gfx6_make_texture_descriptor` set `depth = array_size / 6` for `SQ_RSRC_IMG_CUBE`, and
/// `ac_build_gfx6_texture_descriptor` writes `DEPTH(depth - 1)`; only GFX9+ program
/// `last_layer` there. `BASE_ARRAY`/`LAST_ARRAY` stay in faces. Little Nightmares' ambient
/// cubemap (`DEPTH = 0`, `LAST_ARRAY = 5`) and two-cube array (`DEPTH = 1`, `LAST_ARRAY =
/// 11`) agree (unemups4 retail-GNM log, entries 135 and 140).
pub fn image(tables: &Tables, t: &ImageRsrc) -> Result<Resolved, Refusal> {
    use enums::sq_rsrc_img_type as ty;
    let element = image_element(t.data_format())?;
    let w3 = t.0[3];
    let rsrc_type = t.rsrc_type();
    let depth = t.depth();
    let shape = match rsrc_type {
        ty::SQ_RSRC_IMG_1D
        | ty::SQ_RSRC_IMG_2D
        | ty::SQ_RSRC_IMG_1D_ARRAY
        | ty::SQ_RSRC_IMG_2D_ARRAY => Shape::Array(depth),
        ty::SQ_RSRC_IMG_CUBE => Shape::Cube(6 * depth), // DEPTH is 13 bits
        ty::SQ_RSRC_IMG_3D => Shape::Volume(depth),
        other => return Err(Refusal::ImageType(other)),
    };
    let tile_index = t.tiling_index() as u8;
    let base_level = t.base_level();
    let last_level = t.last_level().max(base_level);
    let input = ChainInput {
        tile_index,
        element,
        base_pitch: t.pitch(),
        height: t.height(),
        shape,
        levels: last_level + 1,
        pow2_pad: f::sq_img_rsrc_word3::POW2_PAD.is_set(w3),
    };
    let levels = chain(tables, &input)?;
    let stated = t.pitch().div_ceil(element.block_w);
    if levels[0].pitch != stated {
        return Err(Refusal::Pitch {
            stated,
            layout: levels[0].pitch,
        });
    }
    let base = t.base();
    check_base(base, &levels)?;
    if base_level > 0 {
        check_1d_base_level(tables, t.base(), base_level, &input, &levels)?;
    }
    let (first, last) = match rsrc_type {
        ty::SQ_RSRC_IMG_3D => (0, depth - 1),
        _ => (t.base_array(), t.last_array()),
    };
    Ok(Resolved {
        source: Source::Image,
        base,
        bytes: chain_bytes(&levels),
        format: Format {
            kind: FormatKind::Image,
            data_format: t.data_format(),
            num_format: t.num_format(),
            element,
        },
        levels,
        view_levels: (base_level, last_level),
        view_slices: (first, last),
        metadata: Metadata::default(),
    })
}

/// TILING_INDEX names BASE_LEVEL, whereas ChainInput needs level zero. For a
/// 1D slot that could have degraded from 2D, never choose an original slot by
/// guesswork. Admit only if *every* compatible origin in the table gives the
/// same visible levels (offsets, layouts and sizes) as the all-1D chain.
/// READ: Mesa ac_tile_mode_index(first_level), and mip::chain's AddrLib CIK
/// thin-mip degradation rules, among the supported non-PRT thin 1D/2D modes.
fn check_1d_base_level(
    tables: &Tables,
    base: u64,
    first: u32,
    input: &ChainInput,
    levels: &[Level],
) -> Result<(), Refusal> {
    let Some(mode) = tables.tile_mode(input.tile_index) else {
        return Err(Refusal::BaseLevelTiling);
    };
    if mode.array_mode != ArrayMode::Tiled1dThin1 {
        return Ok(());
    }
    for slot in 0..32 {
        let Some(origin) = tables.tile_mode(slot) else {
            continue;
        };
        if origin.array_mode != ArrayMode::Tiled2dThin1
            || origin.micro_tile_mode != mode.micro_tile_mode
        {
            continue;
        }
        let alternative = chain(
            tables,
            &ChainInput {
                tile_index: slot,
                ..*input
            },
        )
        .map_err(|_| Refusal::BaseLevelTiling)?;
        // A different stated level-zero pitch or a nondegraded BASE_LEVEL
        // cannot describe this T#. The original 2D slot need not be known.
        if alternative[0].pitch != levels[0].pitch
            || alternative[first as usize].tile_index != input.tile_index
        {
            continue;
        }
        if alternative[first as usize..] != levels[first as usize..]
            || check_base(base, &alternative).is_err()
        {
            return Err(Refusal::BaseLevelTiling);
        }
    }
    Ok(())
}
