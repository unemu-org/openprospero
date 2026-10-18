// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! GCN (GFX7) to SPIR-V for the OpenProspero GPU runtime (`opgpu`, chapter 09, "Shadery").
//!
//! One SPIR-V invocation runs one lane of a GCN wave. Scalar state is computed identically
//! by every invocation of the wave, except masks written by vector instructions, which each
//! invocation holds for its own lane (`mask.rs`); vector state is per invocation. Everything that
//! depends on how the module is run (where registers start, where exports go, how
//! parameters are interpolated, what a runtime fault does) goes through the narrow
//! [`HostAbi`]; this crate never names a binding, a push constant or a builtin.
//!
//! Port pieces 8a and 8b (`docs/research/port-gcn-spirv-8a.md`, `port-gcn-spirv-8b.md`;
//! design: `port-gcn-spirv-design.md`): straight-line programs of scalar and vector ALU
//! instructions, `exp` and `v_interp_*`. Every other opcode family, control flow and
//! subroutines are named [`CompileError`]s until their piece lands. Semantics follow
//! `opgpu_gcn::interp` instruction by instruction; the differential test
//! (`tests/differential.rs`) runs both on the interpreter's known-answer cases.
//!
//! Floating point follows chapter 09 ("Arytmetyka zmiennoprzecinkowa hosta"): the host
//! flushes f32 denormals and makes NaNs canonical whatever the module asks for, so the
//! recompiler never relies on its float behaviour where it differs from GCN (`valu/fp.rs`).

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod abi;
mod error;
pub mod float;
mod io;
mod mask;
mod regs;
mod salu;
pub mod spv;
mod valu;

pub use abi::{AbiError, HostAbi, Spread, State, StateReg};
pub use error::CompileError;
pub use rspirv;
pub use spv::Spv;

use opgpu_gcn::cfg::{Kind, Program, Terminator};
use opgpu_gcn::decode::{Format, Instruction};
use opgpu_gcn::interp::NO_EFFECT;
use rspirv::binary::Assemble;
use rspirv::spirv::FunctionControl;

use regs::{abi, unimplemented, CResult, Ctx, Launch, View};

/// What a NaN result holds (chapter 09; owner's decision 2026-10-18).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NanMode {
    /// As GCN (`gcn::interp`): the first NaN operand, quieted, or the default NaN. Costs
    /// about 1.27x on f32 arithmetic (S21, MEASURED).
    #[default]
    Gcn,
    /// The host's NaN bits (a canonical quiet NaN): a named deviation, for performance
    /// measurements only. It is one global switch of the runtime, never a per-game
    /// setting, and a test run in this mode says so.
    Host,
}

/// Translation options.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// The NaN policy.
    pub nan: NanMode,
}

/// Translate `p` into a SPIR-V module (words) run through `host`, with the default
/// [`Options`].
pub fn compile(p: &Program, host: &mut dyn HostAbi) -> Result<Vec<u32>, CompileError> {
    compile_with(p, host, &Options::default())
}

/// Translate `p` into a SPIR-V module (words) run through `host`.
pub fn compile_with(
    p: &Program,
    host: &mut dyn HostAbi,
    opts: &Options,
) -> Result<Vec<u32>, CompileError> {
    if p.kind != Kind::Shader {
        return Err(CompileError::Shape(
            "a subroutine is translated at its call site (port 8c)",
        ));
    }
    if p.blocks.len() != 1 || p.blocks[0].term != Terminator::End {
        return Err(CompileError::Shape("control flow (port 8c)"));
    }
    let launch = Launch {
        sgprs: host.sgpr_allocation().map_err(abi(None))?.min(104),
        vgprs: host.vgpr_allocation().map_err(abi(None))?.min(256),
        mode: host.initial_mode().map_err(abi(None))?,
        nan: opts.nan,
    };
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

    let mut c = Ctx::new(s, host, launch);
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
        spread: &c.spread,
    };
    c.abi.end(&mut view).map_err(abi(None))?;
    c.s.b.ret()?;

    c.s.b.select_block(Some(0))?;
    for r in c.regs.read_first.clone() {
        // MODE starts with the value the float lowering was chosen for.
        let v = if r == StateReg::Mode {
            c.s.u32c(c.launch.mode)
        } else {
            c.abi.initial(&mut c.s, r).map_err(abi(None))?
        };
        c.init(r, v)?;
    }
    c.s.b.branch(body)?;
    c.s.b.end_function()?;

    c.abi.entry(&mut c.s, main).map_err(abi(None))?;
    Ok(c.s.b.module().assemble())
}

fn step(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    c.at(o, i);
    let name = i.name();
    if NO_EFFECT.contains(&name) {
        if name == "s_barrier" {
            c.abi.barrier(&mut c.s, o).map_err(abi(Some(o)))?;
        }
        return Ok(());
    }
    let scalar = matches!(
        i.format,
        Format::Sop2 | Format::Sopk | Format::Sop1 | Format::Sopc | Format::Sopp | Format::Smrd
    );
    // MODE.VSKIP (bit 28) skips "valu, vmem, export, lds, gds" (guide table 3.3, page
    // 3-5; S_SETVSKIP, page 12-37); VINTRP counts as vector (ASSUMED, as `gcn::interp`).
    // Vector instructions are emitted under a test of it, unless VSKIP cannot be set
    // (MODE is not written before and starts with it clear).
    if !scalar && (c.regs.written(StateReg::Mode) || c.launch.mode >> 28 & 1 == 1) {
        let mode = c.get(StateReg::Mode)?;
        let u32 = c.s.t.u32;
        let k = c.s.u32c(1 << 28);
        let b = c.s.and(u32, mode, k)?;
        let zero = c.s.u32c(0);
        let run = c.s.cmp(rspirv::spirv::Op::IEqual, b, zero)?;
        let (then, merge) = (c.s.b.id(), c.s.b.id());
        c.s.b
            .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
        c.s.b.branch_conditional(run, then, merge, [])?;
        c.s.b.begin_block(Some(then))?;
        instruction(c, o, i)?;
        c.s.b.branch(merge)?;
        c.s.b.begin_block(Some(merge))?;
        return Ok(());
    }
    instruction(c, o, i)
}

fn instruction(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    match i.format {
        Format::Sop2 | Format::Sopk | Format::Sop1 | Format::Sopc | Format::Sopp => {
            salu::emit(c, o, i)
        }
        Format::Exp => io::exp(c, o, i),
        Format::Vintrp => io::vintrp(c, o, i),
        Format::Vop1 | Format::Vop2 | Format::Vop3 | Format::Vopc => valu::emit(c, o, i),
        Format::Smrd | Format::Mubuf | Format::Mtbuf => {
            Err(unimplemented(o, i, "scalar memory and buffers (port 8d)"))
        }
        Format::Mimg => Err(unimplemented(o, i, "images (port 8e)")),
        Format::Ds => Err(unimplemented(o, i, "LDS (port 8f)")),
        Format::Flat => Err(unimplemented(o, i, "FLAT (no GFX7 aperture model)")),
    }
}
