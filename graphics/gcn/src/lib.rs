// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! GFX7 (Liverpool, Sea Islands) GCN instruction decoding for the OpenProspero GPU runtime
//! (`opgpu`, chapter 09): the first piece of the shader stack.
//!
//! * [`decode()`] turns the dwords at the start of a stream into an [`Instruction`] (format,
//!   opcode, typed fields, length) or a named [`DecodeError`]; [`decode_all`] walks a
//!   program. Nothing is executed and nothing is guessed: an undefined opcode, a reserved
//!   operand code, a literal where none fits or a missing dword is an error.
//! * [`opcodes`] (generated from AMD's Sea Islands ISA guide) names every GFX7 opcode.
//! * [`disasm()`] prints an instruction in LLVM's AMDGPU syntax, for debugging.
//! * [`cfg`](mod@cfg) finds a program's extent, basic blocks and branches, recovers the structured
//!   region tree (if/else, loops) a structured backend needs, and states which scalar
//!   branches test a lane mask. Shapes outside the model are named errors.
//! * [`interp`] runs a program on one 64-lane wave, walking the CFG with whole-wave branch
//!   conditions; memory through a trait, images through a texture-unit trait; every
//!   opcode or form it does not implement is a named error.
//!
//! Checked against LLVM 21 (every GFX7 encoding `llvm-mc -mcpu=gfx701` produces for a corpus
//! covering every opcode and operand form; LLVM cannot disassemble GFX7, so the corpus is
//! built by assembling) and Mesa ACO's GFX7 opcode numbers. Ported from unemups4
//! `crates/gcn/src/{decoder,inst,operand,opcodes,disasm}.rs`;
//! `docs/research/port-gcn-decode.md` has the review log.
//!
//! Tests: `cargo test` needs no outside data. `tests/shaders.rs` decodes unemups4's shader
//! corpus in place and is ignored by default; run it with
//! `UNEMUPS4=~/src/unemu-org/unemups4 cargo test --test shaders -- --ignored`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod cfg;
pub mod decode;
pub mod disasm;
pub mod interp;
pub mod opcodes;
pub mod operand;

pub use decode::{decode, decode_all, Body, DecodeError, Format, Instruction};
pub use disasm::disasm;
pub use operand::Operand;
