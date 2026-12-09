// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Byte address of an element of a GFX7 surface, and tiling/detiling of whole surfaces.
//!
//! The address functions are AMD AddrLib's (Mesa `src/amd/addrlib`, MIT), restated for the
//! cases Liverpool's table can name, single-sample surfaces and a zero pipe/bank swizzle:
//!
//! * linear: `EgBasedLib::ComputeSurfaceAddrFromCoordLinear`;
//! * 1D thin: `EgBasedLib::ComputeSurfaceAddrFromCoordMicroTiled`;
//! * 2D thin: `EgBasedLib::ComputeSurfaceAddrFromCoordMacroTiled`, with `SiLib::ComputePipeFromCoord`,
//!   `EgBasedLib::ComputeBankFromCoord` and the tile split, the macro row chosen as
//!   `CiLib::HwlComputeMacroModeIndex` chooses it.
//!
//! Every result is checked against AddrLib itself by `tests/addrlib.rs`.

use crate::micro::{element_index, MICRO_TILE_DIM, MICRO_TILE_ELEMENTS};
use crate::table::{ArrayMode, MacroTileMode, MicroTileMode, PipeConfig, Tables, TileMode};

/// Pipe interleave in bytes: `GB_ADDR_CONFIG.PIPE_INTERLEAVE_SIZE` = 256 B on GCN (AddrLib
/// `m_pipeInterleaveBytes`; Mesa `ac_gpu_info.h` `AMD_MEMCHANNEL_INTERLEAVE_BYTES`).
pub const PIPE_INTERLEAVE_BYTES: u32 = 256;

/// A surface as a descriptor names it: the tile-mode slot, the element size and the padded
/// extent the hardware walks. `pitch` and `height` are in elements (4x4 blocks for a
/// block-compressed format) and must be the padded values the surface was allocated with — the
/// T#/CB/DB pitch, and the padded height — not the visible width and height.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Surface {
    /// `GB_TILE_MODE` slot (`TILING_INDEX` / `TILE_MODE_INDEX`).
    pub tile_index: u8,
    /// Bytes per element: 1, 2, 4, 8 or 16.
    pub element_bytes: u32,
    /// Row pitch in elements.
    pub pitch: u32,
    /// Rows per slice, padded.
    pub height: u32,
}

/// Why a surface cannot be addressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The slot is past 31.
    NoSuchSlot(u8),
    /// The 8-pipe table leaves the slot zero (15, 18-26, 31): no surface should name it.
    UnprogrammedSlot(u8),
    /// The macro row `CiLib::HwlComputeMacroModeIndex` selects is not in the table.
    NoMacroRow(usize),
    /// The slot's array mode is not modelled (PRT, thick, 3D, or an unprogrammed slot read as
    /// something other than linear).
    UnsupportedArrayMode(u8, ArrayMode),
    /// The slot's pipe configuration is not modelled.
    UnsupportedPipeConfig(u8, PipeConfig),
    /// No micro tile order exists for this order and element size.
    UnsupportedElement(MicroTileMode, u32),
    /// The pitch is not a whole number of the layout's tiles.
    PitchNotAligned { pitch: u32, align: u32 },
    /// The height is not a whole number of the layout's tiles.
    HeightNotAligned { height: u32, align: u32 },
    /// A buffer is shorter than the surface, or a region larger than it.
    OutOfBounds,
}

/// The 2D macro-tile geometry a surface resolved to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MacroGeometry {
    /// `GB_MACROTILE_MODE` row (`CiLib::HwlComputeMacroModeIndex`).
    pub macro_mode_index: usize,
    /// Pipes (8 on Liverpool).
    pub pipes: u32,
    /// Pipe configuration of the slot.
    pub pipe_config: PipeConfig,
    /// Bank fields of the row.
    pub banks: MacroTileMode,
    /// Split size in bytes (`tileSplitBytes` after `Min(rowSize, …)`).
    pub tile_split_bytes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Linear,
    Micro,
    Macro(MacroGeometry),
}

/// A resolved surface: everything needed to address any element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    surface: Surface,
    tile_mode: TileMode,
    order: MicroTileMode,
    kind: Kind,
    /// The slice of the parent surface this layout's slice 0 is ([`Layout::slice_view`]). Only
    /// the 2D per-slice bank rotation counts from it; 0 for every other layout.
    first_slice: u32,
}

fn log2(v: u32) -> u32 {
    v.trailing_zeros()
}

impl Layout {
    /// Resolve `surface` against `tables`.
    pub fn new(tables: &Tables, surface: Surface) -> Result<Layout, Error> {
        let idx = surface.tile_index;
        let word = tables.tile_mode_word(idx).ok_or(Error::NoSuchSlot(idx))?;
        if word == 0 {
            // A zero word would decode as linear-general on two pipes; the driver simply never
            // programs these slots, so a surface naming one is a decode error upstream.
            return Err(Error::UnprogrammedSlot(idx));
        }
        let tm = TileMode::decode(word);
        let bytes = surface.element_bytes;
        if !matches!(bytes, 1 | 2 | 4 | 8 | 16) {
            return Err(Error::UnsupportedElement(tm.micro_tile_mode, bytes));
        }
        // The slot's order is used as is, also for a 128-bit element in display order. AddrLib's
        // surface allocator would not pick a display slot for 128 bpp ("128 bpp tiling must be
        // non-displayable", ciaddrlib.cpp), but its address function, given the slot, uses the
        // display order's 128-bit row; the known answers in tests/addrlib.rs are that.
        let order = tm.micro_tile_mode;
        let kind = match tm.array_mode {
            ArrayMode::LinearGeneral | ArrayMode::LinearAligned => Kind::Linear,
            ArrayMode::Tiled1dThin1 => {
                element_index(order, bytes, 0, 0).ok_or(Error::UnsupportedElement(order, bytes))?;
                Kind::Micro
            }
            ArrayMode::Tiled2dThin1 => {
                element_index(order, bytes, 0, 0).ok_or(Error::UnsupportedElement(order, bytes))?;
                let pipes = tm
                    .pipe_config
                    .num_pipes()
                    .ok_or(Error::UnsupportedPipeConfig(idx, tm.pipe_config))?;
                Kind::Macro(macro_geometry(tables, tm, bytes, pipes)?)
            }
            other => return Err(Error::UnsupportedArrayMode(idx, other)),
        };
        let layout = Layout {
            surface,
            tile_mode: tm,
            order,
            kind,
            first_slice: 0,
        };
        let (pa, ha) = (layout.pitch_align(), layout.height_align());
        if !surface.pitch.is_multiple_of(pa) || surface.pitch == 0 {
            return Err(Error::PitchNotAligned {
                pitch: surface.pitch,
                align: pa,
            });
        }
        if !surface.height.is_multiple_of(ha) || surface.height == 0 {
            return Err(Error::HeightNotAligned {
                height: surface.height,
                align: ha,
            });
        }
        Ok(layout)
    }

    /// The surface this layout was resolved from.
    pub fn surface(&self) -> Surface {
        self.surface
    }

    /// The decoded slot.
    pub fn tile_mode(&self) -> TileMode {
        self.tile_mode
    }

    /// The element order inside a micro tile actually used.
    pub fn micro_order(&self) -> MicroTileMode {
        self.order
    }

    /// The macro geometry, for a 2D-tiled surface.
    pub fn macro_geometry(&self) -> Option<MacroGeometry> {
        match self.kind {
            Kind::Macro(g) => Some(g),
            _ => None,
        }
    }

    /// The pitch alignment, in elements, the address function needs (AddrLib's `pitchAlign` for
    /// the tiled modes; 1 for linear, whose alignment is an allocation choice only).
    pub fn pitch_align(&self) -> u32 {
        match self.kind {
            Kind::Linear => 1,
            Kind::Micro => MICRO_TILE_DIM,
            Kind::Macro(g) => MICRO_TILE_DIM * g.banks.bank_width * g.pipes * g.banks.macro_aspect,
        }
    }

    /// The height alignment, in rows (AddrLib's `heightAlign`; 1 for linear).
    pub fn height_align(&self) -> u32 {
        match self.kind {
            Kind::Linear => 1,
            Kind::Micro => MICRO_TILE_DIM,
            Kind::Macro(g) => {
                MICRO_TILE_DIM * g.banks.bank_height * g.banks.banks / g.banks.macro_aspect
            }
        }
    }

    /// Base address alignment in bytes for a zero pipe/bank swizzle (AddrLib's `baseAlign`).
    pub fn base_align(&self) -> u32 {
        match self.kind {
            Kind::Linear => match self.tile_mode.array_mode {
                ArrayMode::LinearAligned => PIPE_INTERLEAVE_BYTES,
                _ => self.surface.element_bytes,
            },
            Kind::Micro => PIPE_INTERLEAVE_BYTES,
            Kind::Macro(g) => {
                let tile = g
                    .tile_split_bytes
                    .min(MICRO_TILE_ELEMENTS * self.surface.element_bytes);
                g.pipes * g.banks.bank_width * g.banks.banks * g.banks.bank_height * tile
            }
        }
    }

    /// The slice of the parent surface this layout's slice 0 is (0 unless the layout came
    /// from [`Layout::slice_view`] of a 2D surface).
    pub fn first_slice(&self) -> u32 {
        self.first_slice
    }

    /// Slices `first..` of this surface as a surface of their own, e.g. the slices a colour
    /// target view addresses from `CB_COLOR*_VIEW.SLICE_START`: the byte distance of slice
    /// `first` from this surface's base, and a layout such that
    /// `delta + view.offset(x, y, z) == self.offset(x, y, first + z)` for every element.
    ///
    /// Linear and 1D slices are a whole-slice stride (`ComputeSurfaceAddrFromCoordLinear` and
    /// `ComputeSurfaceAddrFromCoordMicroTiled` add `slice * sliceBytes`), so the view is this
    /// layout. A 2D slice is the stride plus the per-slice bank rotation of
    /// `ComputeBankFromCoord`; the view keeps that rotation by counting slices from `first`.
    /// `None` when the 2D stride of one bank/pipe channel is not a whole pipe interleave: the
    /// distance would then carry into the pipe and bank bits and is not a fixed byte offset.
    pub fn slice_view(&self, first: u32) -> Option<(u64, Layout)> {
        match self.kind {
            Kind::Linear | Kind::Micro => Some((u64::from(first) * self.slice_bytes(), *self)),
            Kind::Macro(g) => {
                let (channel, per_tile) = self.macro_slice_stride(g);
                let stride = channel * u64::from(per_tile) * u64::from(first);
                if !stride.is_multiple_of(u64::from(PIPE_INTERLEAVE_BYTES)) {
                    return None;
                }
                let delta = (stride >> log2(PIPE_INTERLEAVE_BYTES))
                    << (log2(PIPE_INTERLEAVE_BYTES) + log2(g.pipes) + log2(g.banks.banks));
                let view = Layout {
                    first_slice: self.first_slice.checked_add(first)?,
                    ..*self
                };
                Some((delta, view))
            }
        }
    }

    /// Bytes of one slice in one pipe/bank channel and the split planes per micro tile, as
    /// `macro_element_offset` strides slices.
    fn macro_slice_stride(&self, g: MacroGeometry) -> (u64, u32) {
        let s = self.surface;
        let b = g.banks;
        let full = MICRO_TILE_ELEMENTS * s.element_bytes;
        let (micro_tile_bytes, per_tile) = if full > g.tile_split_bytes {
            (g.tile_split_bytes, full / g.tile_split_bytes)
        } else {
            (full, 1)
        };
        let macro_pitch = MICRO_TILE_DIM * b.bank_width * g.pipes * b.macro_aspect;
        let macro_height = MICRO_TILE_DIM * b.bank_height * b.banks / b.macro_aspect;
        let macro_bytes = u64::from(micro_tile_bytes)
            * u64::from(macro_pitch / MICRO_TILE_DIM)
            * u64::from(macro_height / MICRO_TILE_DIM)
            / u64::from(g.pipes * b.banks);
        let per_row = u64::from(s.pitch / macro_pitch);
        (
            per_row * u64::from(s.height / macro_height) * macro_bytes,
            per_tile,
        )
    }

    /// Bytes one slice occupies, i.e. the stride between slices.
    pub fn slice_bytes(&self) -> u64 {
        u64::from(self.surface.pitch)
            * u64::from(self.surface.height)
            * u64::from(self.surface.element_bytes)
    }

    /// Bytes `slices` slices occupy.
    pub fn size_bytes(&self, slices: u32) -> u64 {
        self.slice_bytes() * u64::from(slices)
    }

    /// Byte offset, from the surface base, of element `(x, y)` of slice `slice`.
    pub fn offset(&self, x: u32, y: u32, slice: u32) -> u64 {
        let s = self.surface;
        let bytes = u64::from(s.element_bytes);
        match self.kind {
            Kind::Linear => {
                (u64::from(slice) * u64::from(s.height) * u64::from(s.pitch)
                    + u64::from(y) * u64::from(s.pitch)
                    + u64::from(x))
                    * bytes
            }
            Kind::Micro => {
                let micro_tile_bytes = u64::from(MICRO_TILE_ELEMENTS) * bytes;
                let tile = u64::from(y / MICRO_TILE_DIM) * u64::from(s.pitch / MICRO_TILE_DIM)
                    + u64::from(x / MICRO_TILE_DIM);
                let pixel = u64::from(self.element(x, y));
                u64::from(slice) * self.slice_bytes() + tile * micro_tile_bytes + pixel * bytes
            }
            Kind::Macro(g) => self.macro_offset(g, x, y, slice),
        }
    }

    fn element(&self, x: u32, y: u32) -> u32 {
        // Resolution checked that the order exists for this element size.
        element_index(self.order, self.surface.element_bytes, x, y).unwrap_or(0)
    }

    fn macro_offset(&self, g: MacroGeometry, x: u32, y: u32, slice: u32) -> u64 {
        self.macro_element_offset(
            g,
            x,
            y,
            slice,
            self.element(x, y) * self.surface.element_bytes,
        )
    }

    // The element offset is supplied separately so bulk copies resolve the
    // bank/pipe/split base once per micro-tile plane, never once per pixel.
    fn macro_element_offset(
        &self,
        g: MacroGeometry,
        x: u32,
        y: u32,
        slice: u32,
        mut element_offset: u32,
    ) -> u64 {
        let s = self.surface;
        let b = g.banks;
        let mut micro_tile_bytes = MICRO_TILE_ELEMENTS * s.element_bytes;

        // Tile split: a micro tile larger than the split is stored as several slices.
        let (slices_per_tile, split_slice) = if micro_tile_bytes > g.tile_split_bytes {
            let per_tile = micro_tile_bytes / g.tile_split_bytes;
            let split_slice = element_offset / g.tile_split_bytes;
            element_offset %= g.tile_split_bytes;
            micro_tile_bytes = g.tile_split_bytes;
            (per_tile, split_slice)
        } else {
            (1, 0)
        };

        let macro_pitch = MICRO_TILE_DIM * b.bank_width * g.pipes * b.macro_aspect;
        let macro_height = MICRO_TILE_DIM * b.bank_height * b.banks / b.macro_aspect;
        let macro_bytes = u64::from(micro_tile_bytes)
            * u64::from(macro_pitch / MICRO_TILE_DIM)
            * u64::from(macro_height / MICRO_TILE_DIM)
            / u64::from(g.pipes * b.banks);
        let per_row = u64::from(s.pitch / macro_pitch);
        let macro_offset =
            (u64::from(y / macro_height) * per_row + u64::from(x / macro_pitch)) * macro_bytes;
        let slice_bytes = per_row * u64::from(s.height / macro_height) * macro_bytes;
        let slice_offset =
            slice_bytes * (u64::from(split_slice) + u64::from(slices_per_tile) * u64::from(slice));
        let tile_row = (y / MICRO_TILE_DIM) % b.bank_height;
        let tile_col = ((x / MICRO_TILE_DIM) / g.pipes) % b.bank_width;
        let tile_offset = u64::from((tile_row * b.bank_width + tile_col) * micro_tile_bytes);

        let total = slice_offset + macro_offset + u64::from(element_offset) + tile_offset;

        let pipe = u64::from(pipe_from_coord(g.pipe_config, x, y));
        let bank = u64::from(bank_from_coord(
            g,
            x,
            y,
            slice.wrapping_add(self.first_slice),
            split_slice,
        ));

        let interleave_bits = log2(PIPE_INTERLEAVE_BYTES);
        let pipe_bits = log2(g.pipes);
        let bank_bits = log2(b.banks);
        // AddrLib's m_bankInterleave is 1 on GCN, so there are no bank-interleave bits.
        (total & (u64::from(PIPE_INTERLEAVE_BYTES) - 1))
            | (pipe << interleave_bits)
            | (bank << (interleave_bits + pipe_bits))
            | ((total >> interleave_bits) << (interleave_bits + pipe_bits + bank_bits))
    }

    /// Copy `width` x `height` elements of `slices` slices from the tiled `src` into the
    /// tightly packed row-major `dst` (`width * element_bytes` bytes per row).
    pub fn detile(
        &self,
        src: &[u8],
        width: u32,
        height: u32,
        slices: u32,
        dst: &mut [u8],
    ) -> Result<(), Error> {
        self.copy(width, height, slices, src.len(), dst.len(), |t, l, n| {
            dst[l..l + n].copy_from_slice(&src[t..t + n])
        })
    }

    /// Refresh only runs intersecting changed 4 KiB source blocks. Returns
    /// copied source bytes and a mask of changed (slice-major) linear rows.
    /// Padding changes never mark a visible row. Uses the same address walk as
    /// full detiling, including split planes and cropped micro tiles.
    pub fn detile_changed(
        &self,
        src: &[u8],
        width: u32,
        height: u32,
        slices: u32,
        dst: &mut [u8],
        changed_blocks: &[bool],
    ) -> Result<(usize, Vec<bool>), Error> {
        if changed_blocks.len() != src.len().div_ceil(4096) {
            return Err(Error::OutOfBounds);
        }
        let mut bytes = 0;
        let mut rows = vec![false; height as usize * slices as usize];
        let row_bytes = width as usize * self.surface.element_bytes as usize;
        self.copy(width, height, slices, src.len(), dst.len(), |t, l, n| {
            if changed_blocks[t / 4096..=(t + n - 1) / 4096]
                .iter()
                .any(|v| *v)
                && dst[l..l + n] != src[t..t + n]
            {
                dst[l..l + n].copy_from_slice(&src[t..t + n]);
                bytes += n;
                rows[l / row_bytes] = true;
            }
        })?;
        Ok((bytes, rows))
    }

    /// The inverse of [`detile`](Self::detile): write the row-major `src` into the tiled `dst`.
    /// Bytes of `dst` that belong to padding are left as they are.
    pub fn tile(
        &self,
        src: &[u8],
        width: u32,
        height: u32,
        slices: u32,
        dst: &mut [u8],
    ) -> Result<(), Error> {
        self.copy(width, height, slices, dst.len(), src.len(), |t, l, n| {
            dst[t..t + n].copy_from_slice(&src[l..l + n])
        })
    }

    fn copy(
        &self,
        width: u32,
        height: u32,
        slices: u32,
        tiled_len: usize,
        linear_len: usize,
        mut f: impl FnMut(usize, usize, usize),
    ) -> Result<(), Error> {
        let s = self.surface;
        let n = s.element_bytes as usize;
        if width > s.pitch || height > s.height {
            return Err(Error::OutOfBounds);
        }
        let need_linear = width as usize * height as usize * slices as usize * n;
        if (tiled_len as u64) < self.size_bytes(slices) || linear_len < need_linear {
            return Err(Error::OutOfBounds);
        }
        if self.kind == Kind::Linear {
            let row = width as usize * n;
            for z in 0..slices {
                for y in 0..height {
                    let tiled =
                        ((z as usize * s.height as usize + y as usize) * s.pitch as usize) * n;
                    let linear = ((z as usize * height as usize + y as usize) * width as usize) * n;
                    f(tiled, linear, row);
                }
            }
            return Ok(());
        }
        // Every thin micro tile has a fixed element permutation. Tile-split
        // layouts additionally select a plane with its own bank XOR rotation;
        // resolving that plane's base independently avoids assuming that its
        // high address bits can be XORed into another plane's base.
        let plane_bytes = match self.kind {
            Kind::Macro(g) => g.tile_split_bytes.min(64 * s.element_bytes),
            Kind::Micro => 64 * s.element_bytes,
            Kind::Linear => unreachable!(),
        };
        let planes = (64 * s.element_bytes / plane_bytes) as usize;
        let local: [[(usize, usize); 8]; 8] = std::array::from_fn(|y| {
            std::array::from_fn(|x| {
                let element = self.element(x as u32, y as u32) * s.element_bytes;
                let within = u64::from(element % plane_bytes);
                let delta = match self.kind {
                    Kind::Macro(g) => {
                        (within & 255)
                            | ((within >> 8) << (8 + log2(g.pipes) + log2(g.banks.banks)))
                    }
                    _ => within,
                };
                ((element / plane_bytes) as usize, delta as usize)
            })
        });
        // At most eight runs per row. Stack storage removes eight allocations
        // per conversion; each contiguous run is copied with one memcpy.
        let mut runs = [[(0usize, 0usize, 0usize, 0usize); 8]; 8];
        let mut counts = [0; 8];
        for y in 0..8 {
            let mut x = 0;
            while x < 8 {
                let start = x;
                let (plane, delta) = local[y][x];
                x += 1;
                while x < 8 && local[y][x] == (plane, delta + (x - start) * n) {
                    x += 1;
                }
                runs[y][counts[y]] = (start, x - start, plane, delta);
                counts[y] += 1;
            }
        }
        for z in 0..slices {
            for ty in (0..height).step_by(8) {
                for tx in (0..width).step_by(8) {
                    // The smallest supported split is 64 bytes, so even a
                    // 128-bit tile has at most sixteen planes.
                    let mut bases = [0; 16];
                    for (plane, base) in bases.iter_mut().enumerate().take(planes) {
                        *base = match self.kind {
                            Kind::Macro(g) => {
                                self.macro_element_offset(g, tx, ty, z, plane as u32 * plane_bytes)
                                    as usize
                            }
                            _ => self.offset(tx, ty, z) as usize,
                        };
                    }
                    for y in 0..8.min(height - ty) as usize {
                        let linear = ((z as usize * height as usize + ty as usize + y)
                            * width as usize
                            + tx as usize)
                            * n;
                        for &(x, len, plane, delta) in &runs[y][..counts[y]] {
                            if x >= (width - tx) as usize {
                                break;
                            }
                            let len = len.min((width - tx) as usize - x);
                            // Bases are aligned to a plane; local element bits
                            // occupy disjoint positions, including pipe insertion.
                            f(bases[plane] | delta, linear + x * n, len * n);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// `CiLib::HwlComputeMacroModeIndex` for one sample, no fmask, non-PRT.
fn macro_geometry(
    tables: &Tables,
    tm: TileMode,
    bytes: u32,
    pipes: u32,
) -> Result<MacroGeometry, Error> {
    let tile_bytes_1x = MICRO_TILE_ELEMENTS * bytes;
    let split = if tm.micro_tile_mode == MicroTileMode::Depth {
        tm.tile_split
    } else {
        // A colour slot's field is a sample-split factor.
        256u32.max(tm.tile_split * tile_bytes_1x)
    };
    let split = split.min(tables.row_size().bytes());
    let tile_bytes = split.min(tile_bytes_1x).max(64);
    let index = log2(tile_bytes / 64) as usize;
    let banks = tables
        .macro_tile_mode(index)
        .ok_or(Error::NoMacroRow(index))?;
    Ok(MacroGeometry {
        macro_mode_index: index,
        pipes,
        pipe_config: tm.pipe_config,
        banks,
        tile_split_bytes: split,
    })
}

/// `SiLib::ComputePipeFromCoord` for the 8-pipe configurations, no swizzle, thin modes.
fn pipe_from_coord(cfg: PipeConfig, x: u32, y: u32) -> u32 {
    let tx = x / MICRO_TILE_DIM;
    let ty = y / MICRO_TILE_DIM;
    let bit = |v: u32, n: u32| (v >> n) & 1;
    let (x3, x4, x5) = (bit(tx, 0), bit(tx, 1), bit(tx, 2));
    let (y3, y4, y5) = (bit(ty, 0), bit(ty, 1), bit(ty, 2));
    match cfg {
        PipeConfig::P8_32x32_16x16 => (x3 ^ y3 ^ x4) | ((x4 ^ y4) << 1) | ((x5 ^ y5) << 2),
        PipeConfig::P8_32x32_8x16 => (x4 ^ y3 ^ x5) | ((x3 ^ y4) << 1) | ((x5 ^ y5) << 2),
        // Layout::new refuses a slot whose pipe configuration has no pipe count, so a
        // MacroGeometry never carries one.
        PipeConfig::Other(_) => unreachable!("pipe configuration refused in Layout::new"),
    }
}

/// `EgBasedLib::ComputeBankFromCoord` for `ADDR_TM_2D_TILED_THIN1`, no swizzle. The P8
/// configurations get no `HwlPreAdjustBank` (SiLib applies it to P4_32x32 and P8_32x64_32x32).
/// `slice` is the slice of the whole surface (a view's slice plus its first slice).
fn bank_from_coord(g: MacroGeometry, x: u32, y: u32, slice: u32, split_slice: u32) -> u32 {
    let b = g.banks;
    let tx = x / MICRO_TILE_DIM / (b.bank_width * g.pipes);
    let ty = y / MICRO_TILE_DIM / b.bank_height;
    let bit = |v: u32, n: u32| (v >> n) & 1;
    let (x3, x4, x5, x6) = (bit(tx, 0), bit(tx, 1), bit(tx, 2), bit(tx, 3));
    let (y3, y4, y5, y6) = (bit(ty, 0), bit(ty, 1), bit(ty, 2), bit(ty, 3));
    let bank = match b.banks {
        16 => (x3 ^ y6) | ((x4 ^ y5 ^ y6) << 1) | ((x5 ^ y4) << 2) | ((x6 ^ y3) << 3),
        8 => (x3 ^ y5) | ((x4 ^ y4 ^ y5) << 1) | ((x5 ^ y3) << 2),
        4 => (x3 ^ y4) | ((x4 ^ y3) << 1),
        _ => x3 ^ y3,
    };
    let slice_rotation = (b.banks / 2 - 1).wrapping_mul(slice);
    let split_rotation = (b.banks / 2 + 1) * split_slice;
    ((bank ^ slice_rotation) ^ split_rotation) & (b.banks - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::{RowSize, LIVERPOOL_MACROTILE_MODE};

    #[test]
    #[ignore = "CPU-only 1080p scalar/bulk tiling benchmark; no GPU or private evidence"]
    fn whole_surface_bulk_copy_benchmark() {
        use std::{hint::black_box, time::Instant};
        let tables = Tables::liverpool(RowSize::Kib2);
        for (tile_index, element_bytes) in [(0, 2), (10, 4), (14, 4), (13, 4)] {
            let probe = Layout::new(
                &tables,
                Surface {
                    tile_index,
                    element_bytes,
                    pitch: 4096,
                    height: 4096,
                },
            )
            .unwrap();
            let (width, height) = (1920u32, 1080u32);
            let layout = Layout::new(
                &tables,
                Surface {
                    tile_index,
                    element_bytes,
                    pitch: width.next_multiple_of(probe.pitch_align()),
                    height: height.next_multiple_of(probe.height_align()),
                },
            )
            .unwrap();
            let n = element_bytes as usize;
            let linear: Vec<_> = (0..width as usize * height as usize * n)
                .map(|i| (i * 37 ^ i >> 7) as u8)
                .collect();
            let mut tiled = vec![0xa5; layout.size_bytes(1) as usize];
            let started = Instant::now();
            for y in 0..height {
                for x in 0..width {
                    let at = layout.offset(x, y, 0) as usize;
                    let off = (y * width + x) as usize * n;
                    tiled[at..at + n].copy_from_slice(&linear[off..off + n]);
                }
            }
            let scalar_tile_us = started.elapsed().as_micros();
            let mut bulk = vec![0xa5; tiled.len()];
            let started = Instant::now();
            layout
                .tile(black_box(&linear), width, height, 1, &mut bulk)
                .unwrap();
            let bulk_tile_us = started.elapsed().as_micros();
            assert_eq!(tiled, bulk);
            let mut out = vec![0; linear.len()];
            let started = Instant::now();
            for y in 0..height {
                for x in 0..width {
                    let at = layout.offset(x, y, 0) as usize;
                    let off = (y * width + x) as usize * n;
                    out[off..off + n].copy_from_slice(&tiled[at..at + n]);
                }
            }
            let scalar_detile_us = started.elapsed().as_micros();
            assert_eq!(out, linear);
            let started = Instant::now();
            layout
                .detile(black_box(&tiled), width, height, 1, &mut out)
                .unwrap();
            let bulk_detile_us = started.elapsed().as_micros();
            assert_eq!(out, linear);
            eprintln!("tiling slot={tile_index} bytes={element_bytes} scalar_tile_us={scalar_tile_us} bulk_tile_us={bulk_tile_us} scalar_detile_us={scalar_detile_us} bulk_detile_us={bulk_detile_us}");
        }
    }

    #[test]
    fn bulk_copy_matches_scalar_offsets_for_tiles_slices_and_cropped_rows() {
        let tables = Tables::liverpool(RowSize::Kib2);
        let mut checked = 0;
        for tile_index in 0..32 {
            for element_bytes in [1, 2, 4, 8, 16] {
                let Ok(layout) = Layout::new(
                    &tables,
                    Surface {
                        tile_index,
                        element_bytes,
                        pitch: 256,
                        height: 256,
                    },
                ) else {
                    continue;
                };
                for (width, height, slices) in [(15, 11, 2), (253, 251, 2)] {
                    let n = element_bytes as usize;
                    let linear: Vec<_> =
                        (0..width as usize * height as usize * slices as usize * n)
                            .map(|i| (i.wrapping_mul(37) ^ (i >> 7)) as u8)
                            .collect();
                    let mut scalar = vec![0xa5; layout.size_bytes(slices) as usize];
                    for z in 0..slices {
                        for y in 0..height {
                            for x in 0..width {
                                let t = layout.offset(x, y, z) as usize;
                                let l = ((z * height + y) * width + x) as usize * n;
                                scalar[t..t + n].copy_from_slice(&linear[l..l + n]);
                            }
                        }
                    }
                    let mut bulk = vec![0xa5; scalar.len()];
                    layout
                        .tile(&linear, width, height, slices, &mut bulk)
                        .unwrap();
                    assert_eq!(bulk, scalar, "tile {tile_index} bytes {n}");
                    let mut out = vec![0; linear.len()];
                    layout
                        .detile(&scalar, width, height, slices, &mut out)
                        .unwrap();
                    assert_eq!(out, linear, "detile {tile_index} bytes {n}");
                    let mut changed = vec![false; scalar.len().div_ceil(4096)];
                    for (x, y, z) in [
                        (0, 0, 0),
                        (width - 1, height - 1, slices - 1),
                        (width / 2, height / 2, 0),
                    ] {
                        let at = layout.offset(x, y, z) as usize;
                        scalar[at] ^= 0x5a;
                        changed[at / 4096] = true;
                    }
                    let (copied, rows) = layout
                        .detile_changed(&scalar, width, height, slices, &mut out, &changed)
                        .unwrap();
                    let mut expected = vec![0; out.len()];
                    layout
                        .detile(&scalar, width, height, slices, &mut expected)
                        .unwrap();
                    assert_eq!(out, expected, "partial slot={tile_index} bytes={n}");
                    assert!(copied > 0 && copied <= 3 * width as usize * n);
                    assert!(rows[0] && rows[((slices - 1) * height + height - 1) as usize]);
                    assert_eq!(
                        layout
                            .detile_changed(&scalar, width, height, slices, &mut out, &changed)
                            .unwrap()
                            .0,
                        0
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 50);
    }
    /// A macro row the table lacks is refused by name (second review, S-1). Liverpool's table has
    /// every row the formula can select (0..=4), so the path is reached with a cut-down table.
    #[test]
    fn a_missing_macro_row_is_an_error() {
        static ROWS_0_1: [u32; 2] = [LIVERPOOL_MACROTILE_MODE[0], LIVERPOOL_MACROTILE_MODE[1]];
        let t = Tables::with_macro_rows(RowSize::Kib2, &ROWS_0_1);
        let s = |bytes| Surface {
            tile_index: 14,
            element_bytes: bytes,
            pitch: 1024,
            height: 1024,
        };
        // 2-byte elements select row 1, which is there.
        assert_eq!(
            Layout::new(&t, s(2))
                .unwrap()
                .macro_geometry()
                .unwrap()
                .macro_mode_index,
            1
        );
        // 4-byte elements select row 2, which is not.
        assert_eq!(Layout::new(&t, s(4)), Err(Error::NoMacroRow(2)));
    }
}
