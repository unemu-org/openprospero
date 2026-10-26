// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! GFX7 (Liverpool) PM4 decoding for the OpenProspero GPU runtime (`opgpu`, chapter 09).
//!
//! * [`Walker`] walks one command buffer given as bytes plus the GPU VA they came from
//!   and yields an [`Item`] per packet. It never dereferences a guest address.
//! * [`decode_type3`] turns a Type-3 packet into a typed [`Op`] for the packets GNM emits.
//! * [`ShadowRegs`] applies `SET_*_REG`, Type-0 and `CLEAR_STATE` to a register shadow.
//! * An `INDIRECT_BUFFER` is an [`Op::Jump`] item. The walker does not follow it;
//!   [`resolve()`] follows jumps through a caller-supplied [`Memory`].
//!
//! Decode only: nothing here executes a packet. Ported piece by piece from unemups4
//! (`crates/gnm/src/pm4/decode.rs`, `opcodes.rs`, `state.rs`) and checked against Mesa and
//! the Linux radeon headers; `docs/research/port-pm4.md` has the review log.
//!
//! Tests: `cargo test` runs everything that needs no outside data. The capture tests
//! (`tests/captures.rs`) read game command buffers from a local unemups4 checkout and are
//! ignored by default; run them with
//! `UNEMUPS4=~/src/unemu-org/unemups4 cargo test --test captures -- --ignored`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod clear_state_ci;
pub mod clear_state_ps4;
pub mod header;
pub mod opcode;
pub mod packet;
pub mod resolve;
pub mod shadow;
pub mod walk;
pub mod window;
pub mod words;

pub use header::{Header, PacketType, ShaderType};
pub use packet::{decode_type3, Op};
pub use resolve::{resolve, Limits, Memory, MemoryError, ResolveError};
pub use shadow::{Applied, RegError, ShadowRegs};
pub use walk::{Item, Walker};
pub use window::Window;
pub use words::Words;
