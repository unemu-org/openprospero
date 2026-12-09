// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Graphics-queue CS execution with buffers and sampler-less storage images. SPI layout is the existing Mesa/LLVM
//! launch decoder; instruction semantics are the Sea Islands wave interpreter.
//! This deliberately synchronous bounded path needs no host GPU or shader compiler.
//! It never participates in the draw hot path. See docs/research/s35-compute-launch.md.
//! On the GPU compute route (`crate::compute_gpu`, docs/research/s35-gpu-compute.md)
//! admitted buffer-only programs run on Vulkan behind the same launch admission and
//! all-or-nothing commit; everything else stays on this interpreter.
use crate::{Backing, Fault, Mappings};
use opgpu_drawstate::{
    launch::{self, Axis, SgprInput, VgprInput},
    regs::reg,
};
use opgpu_gcn::{
    cfg::Program,
    decode::{Body, Format, SmrdOffset},
    disasm::widths,
    interp::{self, Env, MemFault, Memory, Wave},
    operand::Operand,
};
use opgpu_pm4::{
    packet::{DispatchArgs, Op},
    ShadowRegs,
};
use std::cell::RefCell;
use std::collections::BTreeMap;

const MAX_THREADS: u64 = 65_536;
const MAX_STEPS: u64 = 1_000_000;
pub(crate) const MAX_IO: usize = 16 * 1024 * 1024;
pub(crate) const MAX_DIRTY: usize = 1024 * 1024;

// Dword register indices from Mesa gfx7.json (not byte MMIO addresses).
const PGM_LO: u32 = 0x2e0c;
const PGM_HI: u32 = 0x2e0d;
const START_X: u32 = 0x2e04;
const USER_DATA: u32 = 0x2e40;

/// Initial SH state for the words this executor consumes. Unlisted words have
/// no fallback: in particular PGM_LO/HI, RSRC1/2 and NUM_THREAD_X/Y/Z are required.
/// Mesa fbae286fd756, radv_queue.c:radv_emit_compute initializes START_X/Y/Z
/// to zero; gfx7.json names the sixteen user-data words. Their initial zero
/// values follow the hardware reset contract (not zero-filled Wave temporaries).
/// See docs/research/s35-compute-launch.md, "Unset compute registers", for the
/// full policy and the scheduling/scratch registers this executor doesn't read.
fn initial_value(index: u32) -> Option<u32> {
    match index {
        0x2e04..=0x2e06 | 0x2e40..=0x2e4f => Some(0),
        _ => None,
    }
}

fn register(regs: &ShadowRegs, index: u32, at: u64) -> Result<u32, Fault> {
    regs.get(index)
        .or_else(|| initial_value(index))
        .ok_or_else(|| Fault::packet(at, format!("compute missing register {index:#x}")))
}

/// Which route executed a nonempty dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Executed {
    /// Disabled or empty: no work, no shader state consumed.
    Nothing,
    Interpreter,
    Gpu,
    /// Tests only: both routes ran and staged identical bytes.
    Compared,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute(
    engine: &mut crate::draw::DrawEngine,
    maps: &Mappings,
    backing: &mut impl Backing,
    ctx: u32,
    regs: &ShadowRegs,
    indirect_base: Option<u64>,
    op: &Op<'_>,
    at: u64,
) -> Result<Executed, Fault> {
    let staged = run(
        engine,
        maps,
        backing,
        ctx,
        regs,
        indirect_base,
        op,
        at,
        false,
    )?;
    commit(engine, staged)
}

/// Discovery only (OPGPU_DISCOVERY=1): `Ok(Err(reason))` is a refusal of this
/// dispatch (launch/initiator/program admission, shader CFG, interpreter or
/// per-dispatch budget, or a GPU-route refusal on the `Compare` route) found
/// before anything was committed, so the caller can skip it. A GPU-route
/// refusal on the `Gpu` route is not a refusal: the interpreter decides the
/// dispatch. An unreadable program address is such a refusal too
/// (`skipped_shader_program_unreadable`). Memory faults of the dispatch itself
/// (unmapped/unreadable/unwritable, `BadAddress`) and commit failures still
/// fail the submit, exactly as in `execute`.
#[cold]
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_discovery(
    engine: &mut crate::draw::DrawEngine,
    maps: &Mappings,
    backing: &mut impl Backing,
    ctx: u32,
    regs: &ShadowRegs,
    indirect_base: Option<u64>,
    op: &Op<'_>,
    at: u64,
) -> Result<Result<Executed, String>, Fault> {
    match run(
        engine,
        maps,
        backing,
        ctx,
        regs,
        indirect_base,
        op,
        at,
        true,
    ) {
        Ok(staged) => commit(engine, staged).map(Ok),
        Err(Fault::BadPacket { reason, .. }) => Ok(Err(reason)),
        Err(fault) => Err(fault),
    }
}

/// Static launch and program admission for decode-only inspection: the same
/// gates `run` applies, without dispatch dimensions, execution or commit. The
/// caller supplies the program read (the census revalidates a cached copy).
pub(crate) fn static_admission_with<P: std::borrow::Borrow<Program>>(
    regs: &ShadowRegs,
    read: impl FnOnce(u64) -> Result<P, Fault>,
) -> Result<(), Fault> {
    let (launch, _) = launch_admission(regs, 0)?;
    let code_va = program_address(regs, 0)?;
    let program = read(code_va)?;
    admit(program.borrow(), &launch, 0).map(|_| ())
}

/// A decided dispatch, nothing committed yet.
enum Staged<'a, B> {
    /// Disabled or empty.
    Nothing,
    /// The interpreter's transaction.
    Interpreter(Transaction<'a, B>),
    /// The GPU route's checked physical runs.
    Gpu(&'a mut B, u64, crate::compute_gpu::Runs),
    /// Tests only: the interpreter's transaction, equal to the GPU's runs.
    Compared(Transaction<'a, B>),
}

/// Publish a decided dispatch all-or-nothing ([`commit_runs`] for both routes)
/// and count it by route.
fn commit<B: Backing>(
    engine: &mut crate::draw::DrawEngine,
    staged: Staged<'_, B>,
) -> Result<Executed, Fault> {
    let executed = match staged {
        Staged::Nothing => return Ok(Executed::Nothing),
        Staged::Interpreter(memory) => {
            memory.commit()?;
            Executed::Interpreter
        }
        Staged::Gpu(backing, at, runs) => {
            commit_runs(backing, at, runs)?;
            Executed::Gpu
        }
        Staged::Compared(memory) => {
            memory.commit()?;
            Executed::Compared
        }
    };
    let stats = &mut engine.compute_state().stats;
    match executed {
        Executed::Interpreter => stats.interpreter_dispatches += 1,
        Executed::Gpu => stats.gpu_dispatches += 1,
        Executed::Compared => stats.compared_dispatches += 1,
        Executed::Nothing => (),
    }
    Ok(executed)
}

/// Everything before commit, on the engine's compute route
/// (docs/research/s35-gpu-compute.md). The interpreter-only route keeps the
/// original refusal order; the other routes check the interpreter's own
/// budgets only where the interpreter runs.
#[allow(clippy::too_many_arguments)]
fn run<'a, B: Backing>(
    engine: &mut crate::draw::DrawEngine,
    maps: &'a Mappings,
    backing: &'a mut B,
    ctx: u32,
    regs: &ShadowRegs,
    indirect_base: Option<u64>,
    op: &Op<'_>,
    at: u64,
    discovery: bool,
) -> Result<Staged<'a, B>, Fault> {
    use crate::compute_gpu::{ComputeRoute, Outcome};
    let initiator = match op {
        Op::DispatchDirect { initiator, .. } | Op::DispatchIndirect { initiator, .. } => *initiator,
        _ => unreachable!("compute receives dispatch packets only"),
    };
    // COMPUTE_SHADER_EN, FORCE_START_AT_000, ORDER_MODE and coherent cache
    // controls. Partial groups, ordered append, thread dimensions, ATC, restore
    // and reserved bits are outside this launch contract.
    if initiator & !(1 | 4 | 64 | (0x1f << 7)) != 0 {
        return Err(Fault::packet(at, "compute unsupported DISPATCH_INITIATOR"));
    }
    if initiator & 1 == 0 {
        return Ok(Staged::Nothing);
    }
    let end = match op {
        Op::DispatchDirect { x, y, z, .. } => [*x, *y, *z],
        Op::DispatchIndirect {
            args: DispatchArgs::Offset(offset),
            ..
        } => {
            let va = indirect_base
                .and_then(|b| b.checked_add(u64::from(*offset)))
                .ok_or_else(|| Fault::packet(at, "compute missing/overflowing indirect base"))?;
            if va & 3 != 0 {
                return Err(Fault::packet(at, "compute unaligned indirect arguments"));
            }
            let mut bytes = [0; 12];
            maps.read(backing, ctx, va, &mut bytes)?;
            std::array::from_fn(|i| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap()))
        }
        Op::DispatchIndirect {
            args: DispatchArgs::Addr(_),
            ..
        } => {
            return Err(Fault::packet(
                at,
                "compute ring DISPATCH_INDIRECT is unsupported",
            ));
        }
        _ => unreachable!(),
    };
    let mut start = [0; 3];
    if initiator & 4 == 0 {
        for (i, value) in start.iter_mut().enumerate() {
            *value = register(regs, START_X + i as u32, at)?;
        }
    }
    // AMD/Mesa: DIMs are end coordinates, not counts, when START is nonzero.
    // Empty launches do not fetch a shader or require shader launch state.
    if (0..3).any(|i| start[i] >= end[i]) {
        return Ok(Staged::Nothing);
    }
    let (launch, group_size) = launch_admission(regs, at)?;
    let group = launch.group.unwrap();
    let groups = (0..3).try_fold(1u64, |n, i| n.checked_mul(u64::from(end[i] - start[i])));
    // The interpreter's own budgets: threads and cleared LDS. The GPU route has
    // neither limit (it refuses LDS programs; its limits are the device's).
    let interpreter_budgets = || {
        if groups
            .and_then(|n| n.checked_mul(group_size))
            .is_none_or(|n| n > MAX_THREADS)
        {
            return Err(Fault::packet(
                at,
                "compute dispatch thread budget exhausted",
            ));
        }
        crate::compute_lds::budget(groups.unwrap_or(u64::MAX), group.lds_bytes, at)
    };
    let route = engine.compute_route;
    // The interpreter-only route keeps its original refusal order.
    if route == ComputeRoute::Interpreter {
        interpreter_budgets()?;
    }
    let code_va = program_address(regs, at)?;
    // Discovery: an unreadable program address is a refusal of this dispatch
    // (the BadPacket arm of execute_discovery), never a guest access.
    let program = crate::draw::read_program(maps, backing, ctx, code_va).map_err(|e| {
        match crate::draw::discovery_program_unreadable(discovery, "CS", code_va, &e) {
            Some(message) => Fault::packet(
                at,
                format!("{}: {message}", crate::draw::DISCOVERY_PROGRAM_UNREADABLE),
            ),
            None => e,
        }
    })?;
    let missing_image_coords = admit(&program, &launch, at)?;
    let mut user = Vec::new();
    for i in 0..launch.user_sgprs {
        user.push(register(regs, USER_DATA + u32::from(i), at)?);
    }
    let staged = if route == ComputeRoute::Interpreter {
        None
    } else {
        let rsrc = (
            register(regs, reg::COMPUTE_PGM_RSRC1, at)?,
            register(regs, reg::COMPUTE_PGM_RSRC2, at)?,
        );
        let dispatch = crate::compute_gpu::Dispatch {
            program: &program,
            launch: &launch,
            rsrc,
            threads: group.threads,
            code_va,
            user: &user,
            start,
            end,
        };
        // Anything the GPU route refuses or discards falls back to the
        // interpreter below; it is not a refusal of the dispatch.
        match crate::compute_gpu::run(engine, maps, &*backing, ctx, &dispatch) {
            Outcome::Staged(runs) => Some(runs),
            Outcome::Refused(class, detail) => {
                *engine
                    .compute_state()
                    .stats
                    .refusals
                    .entry(class.to_string())
                    .or_default() += 1;
                if route == ComputeRoute::Compare {
                    return Err(Fault::packet(
                        at,
                        format!("compute compare: GPU route refused: {class}: {detail}"),
                    ));
                }
                None
            }
        }
    };
    let interpreter = Interpreter {
        launch: &launch,
        group: &group,
        program: &program,
        missing_image_coords,
        code_va,
        user: &user,
        start,
        end,
        group_size,
    };
    match (route, staged) {
        (ComputeRoute::Gpu, Some(runs)) => return Ok(Staged::Gpu(backing, at, runs)),
        (ComputeRoute::Compare, Some(runs)) => {
            interpreter_budgets()?;
            let memory = interpreter.run(maps, backing, ctx, at)?;
            compare(&runs, &memory.dirty, at)?;
            return Ok(Staged::Compared(memory));
        }
        _ => (),
    }
    if route != ComputeRoute::Interpreter {
        interpreter_budgets()?;
    }
    Ok(Staged::Interpreter(
        interpreter.run(maps, backing, ctx, at)?,
    ))
}

/// Tests only (ComputeRoute::Compare): the GPU's checked runs against the
/// interpreter's staged physical bytes, byte for byte, including which bytes.
fn compare(
    runs: &crate::compute_gpu::Runs,
    dirty: &BTreeMap<(u32, u64), u8>,
    at: u64,
) -> Result<(), Fault> {
    let mut gpu = BTreeMap::new();
    for (id, off, bytes) in runs {
        for (i, &b) in bytes.iter().enumerate() {
            gpu.insert((*id, off + i as u64), b);
        }
    }
    if gpu == *dirty {
        return Ok(());
    }
    let first = gpu
        .keys()
        .chain(dirty.keys())
        .filter(|k| gpu.get(k) != dirty.get(k))
        .min()
        .copied()
        .unwrap();
    Err(Fault::packet(
        at,
        format!(
            "compute compare: GPU and interpreter differ at backing {} offset {:#x}: gpu={:?} interpreter={:?} (gpu {} bytes, interpreter {})",
            first.0,
            first.1,
            gpu.get(&first),
            dirty.get(&first),
            gpu.len(),
            dirty.len()
        ),
    ))
}

/// The bounded CPU wave interpreter over one decoded, admitted dispatch.
struct Interpreter<'a> {
    launch: &'a launch::Launch,
    group: &'a launch::Group,
    program: &'a Program,
    missing_image_coords: crate::compute_inputs::MissingImageCoords,
    code_va: u64,
    user: &'a [u32],
    start: [u32; 3],
    end: [u32; 3],
    group_size: u64,
}
impl Interpreter<'_> {
    /// Run every workgroup; return the staged, uncommitted transaction.
    fn run<'b, B: Backing>(
        self,
        maps: &'b Mappings,
        backing: &'b mut B,
        ctx: u32,
        at: u64,
    ) -> Result<Transaction<'b, B>, Fault> {
        let Interpreter {
            launch,
            group,
            program,
            missing_image_coords,
            code_va,
            user,
            start,
            end,
            group_size,
        } = self;
        let memory = RefCell::new(Transaction::new(maps, backing, ctx, at));
        // Buffer and image accesses share the transaction: one MAP/permission
        // contract, one forwarding map, one budget and one commit/undo.
        let mut port = Port(&memory);
        let mut images = crate::compute_images::Unit::new(&memory, program, missing_image_coords);
        let subs = BTreeMap::new();
        let mut remaining = MAX_STEPS;
        let mut lds = Vec::new();
        // X is the fastest-moving thread coordinate; groups are serialized. The waves of
        // a group share one LDS and run cooperatively up to each s_barrier (compute_lds.rs).
        for z in start[2]..end[2] {
            for y in start[1]..end[1] {
                for x in start[0]..end[0] {
                    let mut waves = Vec::new();
                    for first in (0..group_size).step_by(64) {
                        let lanes = (group_size - first).min(64);
                        let mut wave = Wave {
                            exec: u64::MAX >> (64 - lanes),
                            sgprs: (launch.rsrc1.sgprs as usize).min(104),
                            vgprs: launch.rsrc1.vgprs as usize,
                            mode: u32::from(launch.rsrc1.float_mode)
                                | (u32::from(launch.rsrc1.dx10_clamp) << 8)
                                | (u32::from(launch.rsrc1.ieee_mode) << 9),
                            ..Wave::default()
                        };
                        wave.sgpr[..user.len()].copy_from_slice(user);
                        for &(r, input) in &launch.sgprs {
                            if let SgprInput::WorkgroupId(axis) = input {
                                wave.sgpr[r as usize] = [x, y, z][axis_index(axis)];
                            }
                            // TG_SIZE remains unavailable: admit rejects its use.
                        }
                        for lane in 0..lanes as usize {
                            let linear = first as u32 + lane as u32;
                            let id = [
                                linear % group.threads[0],
                                (linear / group.threads[0]) % group.threads[1],
                                linear / group.threads[0] / group.threads[1],
                            ];
                            for &(r, input) in &launch.vgprs {
                                if let VgprInput::ThreadId(axis) = input {
                                    wave.vgpr[r as usize][lane] = id[axis_index(axis)];
                                }
                            }
                        }
                        waves.push(wave);
                    }
                    crate::compute_lds::run_group(
                        &mut waves,
                        group.lds_bytes,
                        &mut lds,
                        at,
                        |wave, from| {
                            let result = interp::run_until_barrier(
                                wave,
                                program,
                                &mut Env {
                                    code_va,
                                    subroutines: &subs,
                                    memory: &mut port,
                                    images: Some(&mut images),
                                    max_instructions: remaining,
                                    memtime: 0,
                                },
                                from,
                            );
                            if let Some(fault) = memory.borrow_mut().fault.take() {
                                return Err(fault);
                            }
                            let (result, stop) = result.map_err(|e| {
                                Fault::packet(at, format!("compute execution: {e:?}"))
                            })?;
                            remaining -= result.instructions;
                            Ok(stop)
                        },
                    )?;
                }
            }
        }
        drop(images);
        Ok(memory.into_inner())
    }
}

/// RSRC/thread launch gates, in `run`'s original order.
fn launch_admission(regs: &ShadowRegs, at: u64) -> Result<(launch::Launch, u64), Fault> {
    let rsrc1 = register(regs, reg::COMPUTE_PGM_RSRC1, at)?;
    let rsrc2 = register(regs, reg::COMPUTE_PGM_RSRC2, at)?;
    // Scratch and trap/exception delivery have no runtime backing/contract.
    if rsrc2 & (1 | (1 << 6) | (3 << 13) | (0x7f << 24)) != 0 {
        return Err(Fault::packet(
            at,
            "compute scratch/trap/exception launch is unsupported",
        ));
    }
    if rsrc1 & ((1 << 20) | (1 << 22) | (1 << 25) | (0x3f << 26)) != 0 || rsrc2 & (1 << 31) != 0 {
        return Err(Fault::packet(
            at,
            "compute privileged/debug/reserved launch is unsupported",
        ));
    }
    let threads = [
        register(regs, reg::COMPUTE_NUM_THREAD_X, at)?,
        register(regs, reg::COMPUTE_NUM_THREAD_Y, at)?,
        register(regs, reg::COMPUTE_NUM_THREAD_Z, at)?,
    ];
    let launch = launch::compute(rsrc1, rsrc2, threads)
        .map_err(|e| Fault::packet(at, format!("compute launch: {e}")))?;
    let group = launch.group.unwrap();
    let group_size = group.threads.iter().map(|&v| u64::from(v)).product::<u64>();
    if group_size > 1024 {
        return Err(Fault::packet(at, "compute workgroup exceeds 1024 threads"));
    }
    Ok((launch, group_size))
}

fn program_address(regs: &ShadowRegs, at: u64) -> Result<u64, Fault> {
    let lo = register(regs, PGM_LO, at)?;
    let hi = register(regs, PGM_HI, at)?;
    if hi & !0xff != 0 {
        return Err(Fault::packet(
            at,
            "compute program exceeds 48-bit PGM field",
        ));
    }
    Ok((u64::from(lo) | (u64::from(hi) << 32)) << 8)
}

fn axis_index(axis: Axis) -> usize {
    match axis {
        Axis::X => 0,
        Axis::Y => 1,
        Axis::Z => 2,
    }
}

/// What a CPU-executed graphics stage admits beyond compute (`crate::gs`). Compute
/// passes [`Allow::COMPUTE`]; every other refusal below is shared.
#[derive(Clone, Copy)]
pub(crate) struct Allow {
    /// Prefix of refusal messages.
    pub stage: &'static str,
    /// `s_sendmsg` (it reads M0). The caller validates every executed message.
    pub messages: bool,
    /// `s_swappc_b64` in a shader and `s_setpc_b64` in a subroutine (fetch-shader calls).
    /// The caller summarizes each callee at its call site before [`crate::compute_inputs::validate`].
    pub calls: bool,
    /// LDS instructions and `s_barrier` (`crate::compute_lds`, workgroup execution).
    pub lds: bool,
    /// Image load/store (`crate::compute_images`, the compute image unit).
    pub images: bool,
    /// `exp` (the VS copy shader of a layered GS draw, `crate::gs::CopyLayers`). The
    /// caller reads the executed exports; nothing is written to memory.
    pub exports: bool,
}
impl Allow {
    pub const COMPUTE: Allow = Allow {
        stage: "compute",
        messages: false,
        calls: false,
        lds: true,
        images: true,
        exports: false,
    };
}

/// Static refusal at every reachable instruction, including untaken branches.
/// The interpreter checks ALU allocations dynamically; memory operands need the
/// additional checks here. Never invent TG_SIZE, scratch or privileged state.
fn admit(
    program: &Program,
    launch: &launch::Launch,
    at: u64,
) -> Result<crate::compute_inputs::MissingImageCoords, Fault> {
    let accesses = accesses(program, launch, at, Allow::COMPUTE)?;
    crate::compute_inputs::validate(program, launch, &accesses, at)
}

/// [`admit`]'s per-instruction refusals and register accesses, without the
/// initialization gate.
pub(crate) fn accesses(
    program: &Program,
    launch: &launch::Launch,
    at: u64,
    allow: Allow,
) -> Result<BTreeMap<usize, crate::compute_inputs::Access>, Fault> {
    let tg_size = launch.sgpr(SgprInput::TgSize);
    let mut accesses = BTreeMap::new();
    for &(offset, i) in &program.insts {
        let name = i.name();
        let stage = allow.stage;
        let refuse =
            |why: &str| Fault::packet(at, format!("{stage} {name} at dword {offset}: {why}"));
        let unsupported = match i.format {
            Format::Ds if !allow.lds => Some("LDS/GDS is unsupported"),
            Format::Mimg if !allow.images => Some("images are unsupported"),
            _ if name == "s_barrier" && !allow.lds => Some("workgroup barriers are unsupported"),
            Format::Ds => crate::compute_lds::refusal(&i),
            Format::Exp if !allow.exports => Some("compute exports are unsupported"),
            Format::Vintrp => Some("pixel interpolation in compute is unsupported"),
            Format::Flat => Some("FLAT/scratch addressing is unsupported"),
            _ if name.starts_with("s_sendmsg") && !(allow.messages && name == "s_sendmsg") => {
                Some("compute messages are unsupported")
            }
            _ if name == "s_memtime" => Some("compute clock is unsupported"),
            _ if name.contains("movrel") => Some("relative register addressing is unsupported"),
            _ if name.starts_with("buffer_atomic") => Some("buffer atomics are unsupported"),
            _ if (name.starts_with("s_swappc") || name.starts_with("s_setpc"))
                && !(allow.calls && matches!(name, "s_swappc_b64" | "s_setpc_b64")) =>
            {
                Some("compute calls are unsupported")
            }
            _ if matches!(name, "v_readlane_b32" | "v_writelane_b32") => {
                Some("arbitrary cross-lane register access is unsupported")
            }
            _ if name.starts_with("s_setreg") || name == "s_setvskip" => {
                Some("dynamic MODE writes need a vector-initialization proof")
            }
            _ => None,
        };
        if let Some(why) = unsupported {
            return Err(refuse(why));
        }
        if interp::NO_EFFECT.contains(&name) {
            accesses.insert(offset, crate::compute_inputs::Access::default());
            continue;
        }
        let mut access = crate::compute_inputs::Access::default();
        let mut check = |o: Operand, width: u8, read: bool| -> Result<(), Fault> {
            match o {
                Operand::Sgpr(r) => {
                    let end = usize::from(r) + usize::from(width);
                    if end > (launch.rsrc1.sgprs as usize).min(104) {
                        return Err(refuse("SGPR outside allocation"));
                    }
                    if read && tg_size.is_some_and(|t| t >= r && usize::from(t) < end) {
                        return Err(refuse("TG_SIZE read is unsupported"));
                    }
                }
                Operand::Vgpr(r) if u32::from(r) + u32::from(width) > launch.rsrc1.vgprs => {
                    return Err(refuse("VGPR outside allocation"));
                }
                Operand::LdsDirect
                | Operand::FlatScratchLo
                | Operand::FlatScratchHi
                | Operand::TbaLo
                | Operand::TbaHi
                | Operand::TmaLo
                | Operand::TmaHi
                | Operand::Ttmp(_) => {
                    return Err(refuse("LDS/scratch/trap register is unsupported"));
                }
                _ => (),
            }
            access.operand(o, width, read);
            Ok(())
        };
        let [d, a, b, c] = widths::alu(name);
        match i.body {
            Body::Sop1 { sdst, ssrc0 } => {
                if name != "s_getpc_b64" {
                    check(ssrc0, a, true)?;
                }
                // s_setpc_b64 (a subroutine return) has no destination.
                if name != "s_setpc_b64" {
                    check(sdst, d, false)?;
                }
            }
            Body::Sop2 { sdst, ssrc0, ssrc1 } => {
                check(ssrc0, a, true)?;
                check(ssrc1, b, true)?;
                check(sdst, d, false)?;
            }
            Body::Sopc { ssrc0, ssrc1 } => {
                check(ssrc0, a, true)?;
                check(ssrc1, b, true)?;
            }
            Body::Sopk { sdst, .. } => {
                check(sdst, d, !matches!(name, "s_movk_i32" | "s_getreg_b32"))?;
            }
            Body::Vop1 { vdst, src0 } => {
                check(src0, a, true)?;
                check(vdst, d, false)?;
            }
            Body::Vop2 {
                vdst, src0, vsrc1, ..
            } => {
                check(src0, a, true)?;
                check(vsrc1, b, true)?;
                check(vdst, d, false)?;
            }
            Body::Vopc { src0, vsrc1 } => {
                check(src0, a, true)?;
                check(vsrc1, b, true)?;
            }
            Body::Vop3 {
                vdst, sdst, src, ..
            } => {
                let mask = matches!(
                    name,
                    "v_cndmask_b32" | "v_addc_u32" | "v_subb_u32" | "v_subbrev_u32"
                );
                for (o, w) in src
                    .into_iter()
                    .zip([a, b, if mask { 2 } else { c }])
                    .take(vop3_sources(&i))
                {
                    check(o, w, true)?;
                }
                check(vdst, d, false)?;
                if let Some(o) = sdst {
                    check(o, 2, false)?;
                }
            }
            Body::Smrd {
                sdst,
                sbase,
                offset,
            } => {
                check(
                    Operand::Sgpr(sbase),
                    if name.starts_with("s_buffer_") { 4 } else { 2 },
                    true,
                )?;
                if let SmrdOffset::Sgpr(r) = offset {
                    check(r, 1, true)?;
                }
                check(sdst, widths::mem_data(name), false)?;
            }
            Body::Buffer {
                srsrc,
                soffset,
                vaddr,
                vdata,
                addr64,
                offen,
                idxen,
                lds,
                tfe,
                ..
            } => {
                if lds {
                    return Err(refuse("buffer-to-LDS loads are unsupported"));
                }
                // MUBUF and MTBUF share the operand checks below. Normalize
                // their prefixes before classifying VDATA: every store reads
                // it, and only loads can define it for subsequent instructions.
                let operation = name
                    .strip_prefix("buffer_")
                    .or_else(|| name.strip_prefix("tbuffer_"));
                let stores = match operation {
                    Some(op) if op.starts_with("store_") => true,
                    Some(op) if op.starts_with("load_") => false,
                    _ => return Err(refuse("unsupported buffer operation")),
                };
                check(Operand::Sgpr(srsrc), 4, true)?;
                check(soffset, 1, true)?;
                let addr_width = if addr64 {
                    2
                } else {
                    u8::from(offen) + u8::from(idxen)
                };
                if addr_width != 0 {
                    check(Operand::Vgpr(vaddr), addr_width, true)?;
                }
                check(
                    Operand::Vgpr(vdata),
                    widths::mem_data(name) + u8::from(tfe),
                    stores,
                )?;
            }
            Body::Mimg {
                dmask,
                r128,
                tfe,
                lwe,
                vaddr,
                vdata,
                srsrc,
                ..
            } => {
                // Sampler-less load/store only (compute_images.rs). Sampling needs
                // derivatives/LOD rules and atomics need read-modify-write commit.
                let stores = match name {
                    "image_store" | "image_store_mip" => true,
                    "image_load" | "image_load_mip" => false,
                    _ if name.starts_with("image_sample")
                        || name.starts_with("image_gather")
                        || name == "image_get_lod" =>
                    {
                        return Err(refuse("compute image sampling is unsupported"));
                    }
                    _ if name.starts_with("image_atomic") => {
                        return Err(refuse("compute image atomics are unsupported"));
                    }
                    _ => return Err(refuse("compute image operation is unsupported")),
                };
                if tfe || lwe {
                    return Err(refuse("image TFE/LWE is unsupported"));
                }
                // ISA table 8.7: DMASK 0 forces an invalid format; its VGPR
                // traffic is not documented, so it is not guessed.
                if dmask & 0xf == 0 {
                    return Err(refuse("image DMASK 0 is unsupported"));
                }
                check(Operand::Sgpr(srsrc), if r128 { 4 } else { 8 }, true)?;
                // Table 8.8: every admitted T# reads x (word 0). Which further
                // words it reads (y, the DA slice, the mip id) depends on the
                // executed T# TYPE; the image unit checks them against the same
                // initialization proof once the executed descriptor is known.
                check(Operand::Vgpr(vaddr), 1, true)?;
                check(
                    Operand::Vgpr(vdata),
                    (dmask & 0xf).count_ones() as u8,
                    stores,
                )?;
            }
            Body::Ds { .. } => {
                for (o, width, read) in crate::compute_lds::operands(&i) {
                    check(o, width, read)?;
                }
            }
            // EXP reads the VGPR of each enabled channel; with COMPR, VSRC0 holds
            // channels 0-1 and VSRC1 channels 2-3 (CI ISA, EXP). NULL and EN 0 read
            // nothing.
            Body::Exp {
                en,
                target,
                compr,
                vsrc,
                ..
            } => {
                if target != opgpu_gcn::decode::ExportTarget::Null {
                    for (c, v) in vsrc.into_iter().enumerate() {
                        let used = if compr {
                            c < 2 && en & (3 << (2 * c)) != 0
                        } else {
                            en & (1 << c) != 0
                        };
                        if used {
                            check(Operand::Vgpr(v), 1, true)?;
                        }
                    }
                }
            }
            // CI ISA S_SENDMSG: GS messages carry the wave id in M0[7:0].
            Body::Sopp { .. } if name == "s_sendmsg" => check(Operand::M0, 1, true)?,
            Body::Sopp { .. } => (),
            _ => unreachable!("other formats were refused above"),
        }
        access.implicit(&i);
        accesses.insert(offset, access);
    }
    Ok(accesses)
}

// CI ISA VOP3 encodes three fields even for VOP1/VOP2/compare operations.
// Unused fields do not read launch registers. Keep this local to admission.
fn vop3_sources(i: &opgpu_gcn::decode::Instruction) -> usize {
    let n = i.name();
    if i.op < 256 {
        return 2;
    }
    if i.op >= 384 {
        return 1;
    }
    if i.op < 320 {
        return if matches!(
            n,
            "v_cndmask_b32" | "v_addc_u32" | "v_subb_u32" | "v_subbrev_u32"
        ) {
            3
        } else {
            2
        };
    }
    if [
        "v_mad",
        "v_fma",
        "v_bfe",
        "v_bfi",
        "v_lerp",
        "v_alignbit",
        "v_alignbyte",
        "v_min3",
        "v_max3",
        "v_med3",
        "v_sad",
        "v_cube",
        "v_div_fixup",
        "v_div_fmas",
        "v_div_scale",
        "v_msad",
        "v_qsad",
        "v_mqsad",
        "v_cvt_pk_u8_f32",
        "v_mullit_f32",
    ]
    .iter()
    .any(|prefix| n.starts_with(prefix))
    {
        3
    } else {
        2
    }
}

/// Store forwarding is keyed by translated backing bytes, so two guest VAs for
/// the same memory observe one value. A failed lane/wave discards the whole map.
/// Also the ES/GS ring journal (`crate::gs`).
pub(crate) struct Transaction<'a, B> {
    maps: &'a Mappings,
    backing: &'a mut B,
    ctx: u32,
    at: u64,
    dirty: BTreeMap<(u32, u64), u8>,
    io: usize,
    fault: Option<Fault>,
}
impl<'a, B: Backing> Transaction<'a, B> {
    pub(crate) fn new(maps: &'a Mappings, backing: &'a mut B, ctx: u32, at: u64) -> Self {
        Transaction {
            maps,
            backing,
            ctx,
            at,
            dirty: BTreeMap::new(),
            io: 0,
            fault: None,
        }
    }
    /// The fault a failed [`Memory`] access recorded, if any.
    pub(crate) fn take_fault(&mut self) -> Option<Fault> {
        self.fault.take()
    }
    /// Preserve a detailed image-unit refusal across the interpreter's static
    /// string error interface, just as `access` preserves memory faults.
    pub(crate) fn image_fault(&mut self, reason: impl Into<String>) {
        self.fault = Some(Fault::packet(self.at, reason));
    }
    fn charge(&mut self, len: usize) -> Result<(), Fault> {
        self.io = self.io.saturating_add(len);
        if self.io > MAX_IO {
            return Err(Fault::packet(self.at, "compute memory budget exhausted"));
        }
        Ok(())
    }
    fn access(&mut self, result: Result<(), Fault>) -> Result<(), MemFault> {
        result.map_err(|e| {
            self.fault = Some(e);
            MemFault
        })
    }
    pub(crate) fn commit(self) -> Result<(), Fault> {
        let mut writes: Vec<(u32, u64, Vec<u8>)> = Vec::new();
        for ((id, off), byte) in self.dirty {
            if let Some(last) = writes
                .last_mut()
                .filter(|v| v.0 == id && v.1 + v.2.len() as u64 == off)
            {
                last.2.push(byte);
            } else {
                writes.push((id, off, vec![byte]));
            }
        }
        commit_runs(self.backing, self.at, writes)
    }
}
/// Publish staged physical writes all-or-nothing: preflight every destination and
/// save its original bytes before the first write; undo everything on a failure.
/// Shared by the interpreter transaction and the GPU route's checked runs.
pub(crate) fn commit_runs(
    backing: &mut impl Backing,
    at: u64,
    writes: Vec<(u32, u64, Vec<u8>)>,
) -> Result<(), Fault> {
    let mut writes: Vec<(u32, u64, Vec<u8>, Vec<u8>)> = writes
        .into_iter()
        .map(|(id, off, bytes)| (id, off, bytes, Vec::new()))
        .collect();
    // Preflight every destination and save the complete undo image before
    // the first write. Read authority here is host backup authority; guest
    // loads still require GPU_READ through MAPs, even for forwarded bytes.
    for (id, off, bytes, original) in &mut writes {
        backing
            .check(*id, *off, bytes.len(), true)
            .map_err(|e| Fault::packet(at, format!("compute commit preflight: {e}")))?;
        backing
            .check(*id, *off, bytes.len(), false)
            .map_err(|e| Fault::packet(at, format!("compute undo preflight: {e}")))?;
        original.resize(bytes.len(), 0);
        backing
            .read(*id, *off, original)
            .map_err(|e| Fault::packet(at, format!("compute undo read: {e}")))?;
    }
    for (i, (id, off, bytes, _)) in writes.iter().enumerate() {
        if let Err(e) = backing.write(*id, *off, bytes) {
            // Include the faulting write: a backing may have changed a prefix.
            let mut rollback_error = None;
            for (id, off, _, original) in writes[..=i].iter().rev() {
                if let Err(error) = backing.write(*id, *off, original) {
                    rollback_error = Some(error);
                }
            }
            return Err(Fault::packet(
                at,
                format!("compute commit failed: {e}; rollback: {rollback_error:?}"),
            ));
        }
    }
    // Publication/labels remain in the executor's existing ordered path.
    Ok(())
}
/// The wave's buffer memory: the shared transaction, borrowed per access.
struct Port<'t, 'a, B>(&'t RefCell<Transaction<'a, B>>);
impl<B: Backing> Memory for Port<'_, '_, B> {
    fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
        self.0.borrow_mut().read(va, out)
    }
    fn write(&mut self, va: u64, data: &[u8]) -> Result<(), MemFault> {
        self.0.borrow_mut().write(va, data)
    }
}
impl<B: Backing> Memory for Transaction<'_, B> {
    fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
        let result = (|| {
            self.charge(out.len())?;
            let spans = self.maps.read_segments(self.ctx, va, out.len())?;
            self.maps.read(self.backing, self.ctx, va, out)?;
            let mut pos = 0;
            for (id, off, n) in spans {
                for i in 0..n {
                    if let Some(&v) = self.dirty.get(&(id, off + i as u64)) {
                        out[pos + i] = v;
                    }
                }
                pos += n;
            }
            Ok(())
        })();
        self.access(result)
    }
    fn write(&mut self, va: u64, data: &[u8]) -> Result<(), MemFault> {
        let result = (|| {
            self.charge(data.len())?;
            self.maps
                .check_write(self.backing, self.ctx, va, data.len())?;
            let spans = self.maps.write_segments(self.ctx, va, data.len())?;
            let mut pos = 0;
            for (id, off, n) in spans {
                for i in 0..n {
                    self.dirty.insert((id, off + i as u64), data[pos + i]);
                    if self.dirty.len() > MAX_DIRTY {
                        return Err(Fault::packet(
                            self.at,
                            "compute dirty-byte budget exhausted",
                        ));
                    }
                }
                pos += n;
            }
            Ok(())
        })();
        self.access(result)
    }
}
