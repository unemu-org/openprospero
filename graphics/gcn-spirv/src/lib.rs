// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! GCN (GFX7) to SPIR-V for the OpenProspero GPU runtime (`opgpu`, chapter 09, "Shaders").
//!
//! One SPIR-V invocation runs one lane of a GCN wave. Scalar state is computed identically
//! by every invocation of the wave, except masks written by vector instructions, which each
//! invocation holds for its own lane (`mask.rs`); vector state is per invocation. Everything that
//! depends on how the module is run (where registers start, where exports go, how
//! parameters are interpolated, what a runtime fault does) goes through the narrow
//! [`HostAbi`]; this crate never names a binding, a push constant or a builtin.
//!
//! Port pieces 8a to 8e (`docs/research/port-gcn-spirv-8a.md` through `-8d.md`,
//! `port-8e-images.md`;
//! design: `port-gcn-spirv-design.md`): scalar and vector ALU instructions, `exp`,
//! `v_interp_*`, structured control flow and the fetch-shader call (`flow.rs`),
//! memory/buffers through guest VA, and an admitted software texture unit (`image`).
//! LDS remains a named [`CompileError`]. Semantics follow
//! `opgpu_gcn::interp` instruction by instruction; the differential test
//! (`tests/differential.rs`) runs both on the interpreter's known-answer cases.
//!
//! Exact-policy floating point follows chapter 09 ("Host floating-point arithmetic"): the host
//! flushes f32 denormals and makes NaNs canonical whatever the module asks for, so the
//! recompiler repairs its float behaviour where it differs from GCN (`valu/fp.rs`).
//! [`FloatMode::Fast`] uses native arithmetic and GCN instruction modifiers, while
//! legacy operations retain the exact lowering. The runtime selects one process-wide policy.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod abi;
pub mod compute;
mod error;
pub mod float;
#[path = "../../float_mode.rs"]
mod float_mode;
pub use float_mode::FloatMode;
mod flow;
pub mod image;
mod io;
mod mask;
pub mod mem;
mod regs;
mod salu;
mod scc_mask;
pub mod shape;
pub mod spv;
mod valu;

pub use abi::{AbiError, HostAbi, Spread, State, StateReg};
pub use error::CompileError;
pub use rspirv;
/// The per-lane SCC branch's scalar-memory refusal and its diagnostic (`scc_mask.rs`).
pub use scc_mask::{
    observed_access as scc_observed_access, scalar_load_sites as scc_scalar_load_sites,
    unproven_scalar_loads, OBSERVED as SCC_OBSERVED, SCALAR_MEMORY as SCC_SCALAR_MEMORY,
};
pub use spv::Spv;

use std::collections::BTreeMap;

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::decode::{Format, Instruction};
use opgpu_gcn::interp::NO_EFFECT;
use rspirv::spirv::FunctionControl;

use regs::{abi, unimplemented, unsupported, CResult, Ctx, Launch, View};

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
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// The NaN policy.
    pub nan: NanMode,
    /// Arithmetic policy. Library defaults retain the original output; opgpu supplies
    /// the process-wide OPGPU_FLOAT setting explicitly (unset = fast).
    pub float_mode: FloatMode,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            nan: NanMode::Gcn,
            float_mode: FloatMode::Exact,
        }
    }
}

/// Translate `p` into a SPIR-V module (words) run through `host`, with the default
/// [`Options`].
pub fn compile(p: &Program, host: &mut dyn HostAbi) -> Result<Vec<u32>, CompileError> {
    compile_with(p, host, &Options::default())
}

/// Translate `p` into a SPIR-V module (words) run through `host`, with no subroutines.
pub fn compile_with(
    p: &Program,
    host: &mut dyn HostAbi,
    opts: &Options,
) -> Result<Vec<u32>, CompileError> {
    compile_full(p, &BTreeMap::new(), host, opts)
}

/// How many times a program is translated at most while loop-header assumptions are
/// widened (`flow.rs`).
const ATTEMPTS: usize = 8;

/// Translate `p` with the subroutines it may call (`s_swappc_b64`), by entry VA (the GNM
/// fetch shaders; `gcn::interp::Env::subroutines`).
pub fn compile_full(
    p: &Program,
    subs: &BTreeMap<u64, Program>,
    host: &mut dyn HostAbi,
    opts: &Options,
) -> Result<Vec<u32>, CompileError> {
    compile_full_shape(p, subs, host, opts).map(|compiled| compiled.words)
}

/// Translate as [`compile_full`], retaining aggregate diagnostics from only the
/// successful attempt. Collecting shape does not change emitted instructions.
pub fn compile_full_shape(
    p: &Program,
    subs: &BTreeMap<u64, Program>,
    host: &mut dyn HostAbi,
    opts: &Options,
) -> Result<shape::Compilation, CompileError> {
    if p.kind != Kind::Shader {
        return Err(CompileError::Shape(
            "a subroutine is translated at its call site",
        ));
    }
    if subs.values().any(|s| s.kind != Kind::Subroutine) {
        return Err(CompileError::Shape(
            "a registered subroutine that is a shader",
        ));
    }
    host.prepare_program(p, subs).map_err(abi(None))?;
    host.prepare_subroutines(&subs.keys().copied().collect::<Vec<_>>())
        .map_err(abi(None))?;
    let launch = Launch {
        sgprs: host.sgpr_allocation().map_err(abi(None))?.min(104),
        vgprs: host.vgpr_allocation().map_err(abi(None))?.min(256),
        mode: host.initial_mode().map_err(abi(None))?,
        nan: opts.nan,
        initially_active: host.initially_active(),
    };
    let vskip = launch.mode >> 28 & 1 == 1
        || std::iter::once(p)
            .chain(subs.values())
            .any(|q| q.insts.iter().any(|(_, i)| writes_mode(i)));
    // Port 8d, rule R-M7: whether the program (or a subroutine) has a vector store.
    let stores = std::iter::once(p).chain(subs.values()).any(|q| {
        q.insts.iter().any(|(_, i)| {
            matches!(i.format, Format::Mubuf | Format::Mtbuf) && i.name().contains("store")
        })
    });
    let mut hints = flow::Hints::new();
    for _ in 0..ATTEMPTS {
        if let Some(words) = attempt(
            p,
            subs,
            host,
            launch,
            opts.float_mode,
            (vskip, stores),
            &mut hints,
        )? {
            return Ok(words);
        }
    }
    Err(CompileError::Shape(
        "loop-header facts do not settle (translation attempts exhausted)",
    ))
}

/// Whether `i` may write MODE (and so VSKIP).
fn writes_mode(i: &Instruction) -> bool {
    matches!(
        i.name(),
        "s_setreg_b32" | "s_setreg_imm32_b32" | "s_setvskip"
    )
}

/// One translation; `None` when a loop header's assumption had to be widened.
fn attempt(
    p: &Program,
    subs: &BTreeMap<u64, Program>,
    host: &mut dyn HostAbi,
    launch: Launch,
    float_mode: FloatMode,
    (vskip, stores): (bool, bool),
    hints: &mut flow::Hints,
) -> Result<Option<shape::Compilation>, CompileError> {
    let mut s = Spv::new();
    s.float_mode = float_mode;
    host.begin(&mut s).map_err(abi(None))?;
    let void = s.t.void;
    let fn_ty = s.b.type_function(void, []);
    // The program is a function of its own: s_endpgm anywhere is OpReturn. Its block 0
    // holds what the translation hoists (the lane index, the code VA); the program starts
    // in block 1.
    let prog =
        s.b.begin_function(void, None, FunctionControl::NONE, fn_ty)?;
    s.b.begin_block(None)?;
    s.b.select_block(None)?;
    let body = s.b.begin_block(None)?;
    let mut c = Ctx::new(s, host, launch);
    c.main = Some(p);
    c.set_program_function();
    c.vskip_possible = vskip;
    c.stores_possible = stores;
    mem::plan_fetches(&mut c, p);
    for sub in subs.values() {
        mem::plan_fetches(&mut c, sub);
    }
    let mut e = flow::Emitter::new(p, None, subs, hints);
    if e.program(&mut c)? {
        return Err(CompileError::Shape(
            "the program does not end with s_endpgm",
        ));
    }
    let retry = e.retry;
    let end = e
        .ends
        .iter()
        .skip(1)
        .fold(e.ends.first().cloned(), |a, b| a.map(|a| a.join(b)));
    c.s.b.select_block(Some(0))?;
    c.s.b.branch(body)?;
    c.s.b.end_function()?;
    if retry {
        return Ok(None);
    }
    let Some(end) = end else {
        return Err(CompileError::Shape("the program never ends"));
    };

    // main: the registers' values at wave start (block 0, filled last: only then is it
    // known which may be read before written), the program, the ABI's end.
    let main =
        c.s.b
            .begin_function(void, None, FunctionControl::NONE, fn_ty)?;
    c.s.b.begin_block(None)?;
    c.s.b.select_block(None)?;
    let run = c.s.b.begin_block(None)?;
    c.s.b.function_call(void, None, prog, [])?;
    c.restore(end);
    let mut view = View {
        s: &mut c.s,
        regs: &mut c.regs,
        flow: &c.flow,
    };
    c.abi.end(&mut view).map_err(abi(None))?;
    c.s.b.ret()?;
    c.s.b.select_block(Some(0))?;
    for r in c.regs.read_first.clone() {
        // MODE starts with the value the float lowering was chosen for.
        let v = if r == StateReg::Mode {
            c.s.u32c(c.launch.mode)
        } else {
            match c.abi.initial(&mut c.s, r) {
                // Read only as the value predicated writes keep in dead lanes
                // (`Ctx::kept`): never observed, any value is exact.
                Err(crate::abi::AbiError::Undefined(_)) if !c.regs.observed_first.contains(&r) => {
                    c.s.u32c(0)
                }
                v => v.map_err(abi(None))?,
            }
        };
        c.init(r, v)?;
    }
    c.s.b.branch(run)?;
    c.s.b.end_function()?;

    c.abi.entry(&mut c.s, main).map_err(abi(None))?;
    Ok(Some(shape::finish(
        c.s.b.module(),
        c.s.shape,
        launch.sgprs,
        launch.vgprs,
    )))
}

/// Translate one instruction that is not a block's branch.
pub(crate) fn step(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    c.at(o, i);
    let name = i.name();
    if NO_EFFECT.contains(&name) {
        if name == "s_barrier" {
            // Review 8d round 2, B2: the conditions of rule R-M7. A host barrier is met only
            // when every invocation of the wave reaches it: not under per-lane control flow,
            // not after an instruction that may stop only some lanes.
            if c.divergent() > 0 {
                return Err(unsupported(
                    o,
                    i,
                    "s_barrier under per-lane control flow (the host barrier would not be met \
                     by every invocation; port 8d, rule R-M7)",
                ));
            }
            if c.flow.lane_fault {
                return Err(unsupported(
                    o,
                    i,
                    "s_barrier after an instruction that may stop some lanes (the host barrier \
                     would not be met by every invocation; port 8d, rule R-M7)",
                ));
            }
            c.abi.barrier(&mut c.s, o).map_err(|e| match e {
                crate::abi::AbiError::Unsupported(why) => unsupported(o, i, why),
                e => abi(Some(o))(e),
            })?;
        }
        return Ok(());
    }
    let scalar = matches!(
        i.format,
        Format::Sop2 | Format::Sopk | Format::Sop1 | Format::Sopc | Format::Sopp | Format::Smrd
    );
    // Decided before the instruction, from the facts it reads.
    let exec_ok = c.divergent() == 0 || salu::exec_write_ok(c, i);
    // MODE.VSKIP (bit 28) skips "valu, vmem, export, lds, gds" (guide table 3.3, page
    // 3-5; S_SETVSKIP, page 12-37); VINTRP counts as vector (ASSUMED, as `gcn::interp`).
    // Vector instructions are emitted under a test of it when VSKIP can be set somewhere
    // in the program.
    if !scalar && c.vskip_possible {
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
        exec_rule(c, o, i, exec_ok)?;
        c.s.b.branch(merge)?;
        c.s.b.begin_block(Some(merge))?;
        c.done();
        return Ok(());
    }
    instruction(c, o, i)?;
    exec_rule(c, o, i, exec_ok)?;
    c.done();
    Ok(())
}

/// Model v2, rules R-a and R-b: an EXEC write in a per-lane instance that is not
/// [`salu::exec_write_ok`] is a named error.
fn exec_rule(c: &Ctx, o: usize, i: &Instruction, ok: bool) -> CResult<()> {
    if !ok && c.touched.iter().any(|r| matches!(r, StateReg::Exec(_))) {
        return Err(unsupported(
            o,
            i,
            "an EXEC write under per-lane control flow that may add lanes outside the \
             region's current visit (model v2, rules R-a and R-b)",
        ));
    }
    Ok(())
}

fn instruction(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    if i.name().contains("movrel") {
        c.s.shape.relative_register_sites += 1;
    }
    match i.format {
        Format::Sop2 | Format::Sopk | Format::Sop1 | Format::Sopc | Format::Sopp => {
            salu::emit(c, o, i)
        }
        Format::Exp => io::exp(c, o, i),
        Format::Vintrp => io::vintrp(c, o, i),
        Format::Vop1 | Format::Vop2 | Format::Vop3 | Format::Vopc => valu::emit(c, o, i),
        Format::Smrd => {
            c.s.shape.scalar_memory_sites += 1;
            mem::smrd(c, o, i)
        }
        Format::Mubuf | Format::Mtbuf => {
            c.s.shape.buffer_sites += 1;
            mem::buffer(c, o, i)
        }
        Format::Mimg => image::emit(c, o, i),
        Format::Ds => Err(unimplemented(o, i, "LDS (port 8f)")),
        Format::Flat => Err(unimplemented(o, i, "FLAT (no GFX7 aperture model)")),
    }
}
