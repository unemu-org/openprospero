// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! GCN (GFX7) to SPIR-V for the OpenProspero GPU runtime (`opgpu`, chapter 09, "Shadery").
//!
//! One SPIR-V invocation runs one lane of a GCN wave. Scalar state is computed identically
//! by every invocation of the wave; vector state is per invocation. Everything that
//! depends on how the module is run (where registers start, where exports go, how
//! parameters are interpolated, what a runtime fault does) goes through the narrow
//! [`HostAbi`]; this crate never names a binding, a push constant or a builtin.
//!
//! This is port piece 8a (`docs/research/port-gcn-spirv-8a.md`; design:
//! `port-gcn-spirv-design.md`): straight-line programs of scalar ALU instructions,
//! `exp` and `v_interp_*`. Every other opcode family, control flow and subroutines are
//! named [`CompileError`]s until their piece lands. Semantics follow `opgpu_gcn::interp`
//! instruction by instruction; the differential test (`tests/differential.rs`) runs both
//! on the interpreter's known-answer cases.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod abi;
mod error;
mod io;
mod regs;
mod salu;
pub mod spv;

pub use abi::{AbiError, HostAbi, State, StateReg};
pub use error::CompileError;
pub use rspirv;
pub use spv::Spv;

use opgpu_gcn::cfg::{Kind, Program, Terminator};
use opgpu_gcn::decode::{Format, Instruction};
use opgpu_gcn::interp::NO_EFFECT;
use rspirv::binary::Assemble;
use rspirv::spirv::FunctionControl;

use regs::{abi, unimplemented, CResult, Ctx, View};

/// Translate `p` into a SPIR-V module (words) run through `host`.
pub fn compile(p: &Program, host: &mut dyn HostAbi) -> Result<Vec<u32>, CompileError> {
    if p.kind != Kind::Shader {
        return Err(CompileError::Shape(
            "a subroutine is translated at its call site (port 8c)",
        ));
    }
    if p.blocks.len() != 1 || p.blocks[0].term != Terminator::End {
        return Err(CompileError::Shape("control flow (port 8c)"));
    }
    let mut s = Spv::new();
    host.begin(&mut s).map_err(abi(None))?;
    let void = s.t.void;
    let fn_ty = s.b.type_function(void, []);
    let main =
        s.b.begin_function(void, None, FunctionControl::NONE, fn_ty)?;
    // Block 0 receives the registers' values at wave start once the program is
    // translated: only then is it known which registers are read before they are
    // written. The program itself is block 1.
    s.b.begin_block(None)?;
    s.b.select_block(None)?;
    let body = s.b.begin_block(None)?;

    let mut c = Ctx::new(s, host);
    let Some(((_, last), insts)) = p.instructions(0).split_last() else {
        return Err(CompileError::Shape("empty program"));
    };
    if last.name() != "s_endpgm" {
        return Err(CompileError::Shape(
            "the program does not end with s_endpgm",
        ));
    }
    for (o, i) in insts {
        step(&mut c, *o, i)?;
    }
    let mut view = View {
        s: &mut c.s,
        regs: &mut c.regs,
    };
    c.abi.end(&mut view).map_err(abi(None))?;
    c.s.b.ret()?;

    c.s.b.select_block(Some(0))?;
    for r in c.regs.read_first.clone() {
        let v = c.abi.initial(&mut c.s, r).map_err(abi(None))?;
        c.init(r, v)?;
    }
    c.s.b.branch(body)?;
    c.s.b.end_function()?;

    c.abi.entry(&mut c.s, main).map_err(abi(None))?;
    Ok(c.s.b.module().assemble())
}

fn step(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    let name = i.name();
    if NO_EFFECT.contains(&name) {
        if name == "s_barrier" {
            c.abi.barrier(&mut c.s, o).map_err(abi(Some(o)))?;
        }
        return Ok(());
    }
    match i.format {
        Format::Sop2 | Format::Sopk | Format::Sop1 | Format::Sopc | Format::Sopp => {
            salu::emit(c, o, i)
        }
        Format::Exp => io::exp(c, o, i),
        Format::Vintrp => io::vintrp(c, o, i),
        Format::Vop1 | Format::Vop2 | Format::Vop3 | Format::Vopc => {
            Err(unimplemented(o, i, "vector ALU (port 8b)"))
        }
        Format::Smrd | Format::Mubuf | Format::Mtbuf => {
            Err(unimplemented(o, i, "scalar memory and buffers (port 8d)"))
        }
        Format::Mimg => Err(unimplemented(o, i, "images (port 8e)")),
        Format::Ds => Err(unimplemented(o, i, "LDS (port 8f)")),
        Format::Flat => Err(unimplemented(o, i, "FLAT (no GFX7 aperture model)")),
    }
}
