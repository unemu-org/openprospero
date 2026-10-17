// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! GFX7 (Liverpool) surface tiling for the OpenProspero GPU runtime (`opgpu`, chapter 09).
//!
//! A PS4 surface is named by a tile-mode slot, an element size and a padded pitch and height.
//! [`Tables::liverpool`] gives the slot contents Liverpool runs with, [`Layout::new`] resolves a
//! [`Surface`] against them, and [`Layout::offset`], [`Layout::detile`] and [`Layout::tile`]
//! address it. Supported: linear, 1D thin and 2D thin slots in every micro order (display, thin,
//! depth, rotated), single sample, element sizes 1-16 bytes, any slice count, including 2D
//! depth surfaces that tile-split. Not supported (an [`Error`], never a guess): PRT slots, a
//! non-zero pipe/bank swizzle (a base not aligned to [`Layout::base_align`]), multisampling.
//!
//! Ported from unemups4 `crates/core/src/tiling.rs` and rebuilt on AMD AddrLib as the reference;
//! `docs/research/port-tiling.md` holds the review log. Every address is checked against
//! AddrLib by `tests/addrlib.rs`.
//!
//! ```
//! use opgpu_tiling::{Layout, RowSize, Surface, Tables};
//! let tables = Tables::liverpool(RowSize::Kib2);
//! // A 1920x1080 RGBA8 render target on slot 14 (2D thin): pitch 1920, 1088 padded rows.
//! let l = Layout::new(&tables, Surface { tile_index: 14, element_bytes: 4, pitch: 1920, height: 1088 })?;
//! assert_eq!((l.pitch_align(), l.height_align()), (128, 64));
//! let _byte = l.offset(100, 200, 0);
//! # Ok::<(), opgpu_tiling::Error>(())
//! ```

pub mod layout;
pub mod micro;
pub mod table;

pub use layout::{Error, Layout, MacroGeometry, Surface, PIPE_INTERLEAVE_BYTES};
pub use micro::{element_index, MICRO_TILE_DIM, MICRO_TILE_ELEMENTS};
pub use table::{ArrayMode, MacroTileMode, MicroTileMode, PipeConfig, RowSize, Tables, TileMode};
