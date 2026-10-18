// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! GFX7 (Liverpool) draw state for the OpenProspero GPU runtime (`opgpu`, chapter 09).
//!
//! * [`regs`] (generated from Mesa gfx7.json): register indices, the full SH/context/
//!   uconfig catalog, bit fields and enum tables.
//! * [`derive()`] turns a [`opgpu_pm4::ShadowRegs`] plus a draw packet into a
//!   backend-independent [`DrawState`], and lists the registers the draw needs that the
//!   shadow does not hold.
//! * [`Tracker`] feeds PM4 walker items in order and yields a [`DrawState`] per draw.
//! * [`descriptor`] decodes V#, T# and S# words; memory is read only through
//!   [`opgpu_pm4::Memory`].
//! * [`launch`] decodes which registers a wave starts with (user data, workgroup and
//!   thread ids, pixel inputs) from `PGM_RSRC1/2` and the registers that select them.
//!
//! Ported from unemups4 (`crates/gnm/src/pm4/opcodes.rs` register catalog,
//! `derive.rs`, `state.rs` stage derivation, `vbuf.rs` descriptor decoders) and checked
//! against Mesa; `docs/research/port-drawstate.md` has the review log.
//!
//! Tests: `cargo test` runs everything that needs no outside data. The capture tests
//! (`tests/captures.rs`) read game command buffers from a local unemups4 checkout and are
//! ignored by default; run them with
//! `UNEMUPS4=~/src/unemu-org/unemups4 cargo test --release --test captures -- --ignored`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod catalog;
pub mod descriptor;
pub mod field;
pub mod launch;
pub mod regs;
pub mod state;
pub mod track;

pub use field::Field;
pub use launch::{Launch, LaunchError};
pub use state::{derive, DrawPacket, DrawState, Missing, PacketState, Stage};
pub use track::Tracker;
