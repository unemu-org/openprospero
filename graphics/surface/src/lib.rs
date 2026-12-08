// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! GFX7 (Liverpool) surfaces for the OpenProspero GPU runtime (`opgpu`, chapter 09).
//!
//! Turns what a draw binds into surfaces: a colour target (`CB_COLOR<n>_*`), the depth and
//! stencil planes of the depth target (`DB_*`), or a T# image descriptor becomes a
//! [`Resolved`]: the GPU VA range, the format as the hardware states it (no host format),
//! and an [`opgpu_tiling::Layout`] per mip level. Anything the tiling crate cannot express,
//! or a base with a non-zero pipe/bank swizzle, is a [`Refusal`] by reason, never a guess.
//!
//! * [`format`](mod@format): element size and pixel block per data format (AddrLib's element library).
//! * [`mip`]: mip chains with AddrLib's level sizes, 2D→1D degrade and offsets.
//! * [`resolve`]: CB, DB and T# to [`Resolved`].
//! * [`cmask`]: the CMASK element address of an 8x8 tile of a colour target.
//!
//! A separate crate rather than a module of `opgpu-drawstate`: it needs `opgpu-tiling`,
//! which register decoding does not, and it carries its own AddrLib oracle.
//!
//! Ported from unemups4 (`crates/gnm/src/cache/tile.rs`, `cache/format.rs`, `vbuf.rs` T#
//! decode) and rebuilt on AddrLib; `docs/research/port-surface.md` has the review log.
//!
//! Tests: `cargo test` needs no outside data. `tests/captures.rs` resolves every surface the
//! Celeste and Little Nightmares captures bind and is ignored by default; run it with
//! `UNEMUPS4=~/src/unemu-org/unemups4 cargo test --release --test captures -- --ignored --nocapture`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod cmask;
pub mod format;
pub mod mip;
pub mod resolve;

pub use format::{Element, Format, FormatKind};
pub use mip::{chain, ChainInput, Level, MipError, Shape};
pub use resolve::{Metadata, Refusal, Resolved, Source};
