// SPDX-License-Identifier: BSD-2-Clause
//! Exact, bounded scalar descriptor discovery. Unknown values remain unknown;
//! GPU MIMG still compares the actual descriptor words with this catalogue.
use crate::{Backing, Fault, Mappings};
use opgpu_drawstate::state::Shader;
use opgpu_gcn::{
    cfg::Program,
    decode::{Body, SmrdOffset},
    operand::Operand,
};
use opgpu_gcn_spirv::image::{AdmissionError, Bindings, Sampler};
use std::collections::BTreeMap;

#[derive(Debug)]
pub enum Error {
    Memory(Fault),
    Admission(AdmissionError),
    Unresolved(&'static str),
    Resident,
}
impl From<Fault> for Error {
    fn from(e: Fault) -> Self {
        Self::Memory(e)
    }
}
impl From<AdmissionError> for Error {
    fn from(e: AdmissionError) -> Self {
        Self::Admission(e)
    }
}
type Registers = [Option<u32>; 104];
fn value(r: &Registers, o: Operand) -> Option<u32> {
    match o {
        Operand::Sgpr(n) => r.get(n as usize).copied().flatten(),
        Operand::Int(v) => Some(v as i32 as u32),
        Operand::Literal(v) => Some(v),
        Operand::Float(v) => Some((v.value() as f32).to_bits()),
        _ => None,
    }
}
fn set(r: &mut Registers, d: Operand, v: Option<u32>) {
    if let Operand::Sgpr(n) = d {
        if let Some(dst) = r.get_mut(n as usize) {
            *dst = v;
        }
    }
}
fn span(r: &Registers, n: u8, count: usize) -> Option<Vec<u32>> {
    r.get(n as usize..n as usize + count)?
        .iter()
        .copied()
        .collect()
}

/// Forward CFG joins retain only equal known words. No branch predicate or
/// varying coordinate is guessed. Unsupported scalar construction is a named
/// refusal when it reaches an image descriptor, never a substituted binding.
pub fn discover(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    p: &Program,
    dirty_aliases: &[(u64, u64)],
) -> Result<BTreeMap<usize, Bindings>, Error> {
    discover_inner(
        maps,
        backing,
        ctx,
        shader,
        p,
        dirty_aliases,
        &mut |_, _, _| {},
    )
}

/// [`discover`], also giving the main-program scalar loads whose every word it read at
/// the address every wave computes (`GraphicsAbi::with_scalar_loads`).
pub fn discover_with_loads(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    p: &Program,
    dirty_aliases: &[(u64, u64)],
) -> Result<(BTreeMap<usize, Bindings>, std::collections::BTreeSet<usize>), Error> {
    let mut loads = std::collections::BTreeSet::new();
    let bindings = discover_resident_plan_loads(
        maps,
        backing,
        ctx,
        shader,
        &crate::shader_analysis::Plan::new(p),
        None,
        dirty_aliases,
        false,
        &mut |_, _, _| {},
        Some(&mut loads),
    )?;
    Ok((bindings, loads))
}

/// [`discover`] for a program that calls `subroutines` (a VS and its fetch
/// shader): discovery continues across each call with what the callees write
/// unknown ([`call_clobbers`]).
pub fn discover_across_calls<'a>(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    p: &Program,
    subroutines: impl IntoIterator<Item = &'a Program>,
) -> Result<BTreeMap<usize, Bindings>, Error> {
    discover_resident_plan(
        maps,
        backing,
        ctx,
        shader,
        &crate::shader_analysis::Plan::new(p),
        call_clobbers(subroutines),
        &[],
        false,
        &mut |_, _, _| {},
    )
}

/// Diagnostic catalogue of actual T# values, including a descriptor whose
/// admission fails. Unknown scalar values still remain unknown. This does not
/// grant execution support for an unsupported image format or layout.
pub fn inspect_resources(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    p: &Program,
) -> (
    Vec<opgpu_drawstate::descriptor::ImageRsrc>,
    Result<(), Error>,
) {
    let mut resources = Vec::new();
    let result = discover_inner(maps, backing, ctx, shader, p, &[], &mut |_, raw, _| {
        let mut words = [0; 8];
        words[..raw.len()].copy_from_slice(raw);
        let t = opgpu_drawstate::descriptor::ImageRsrc(words);
        if !resources.contains(&t) {
            resources.push(t);
        }
    })
    .map(|_| ());
    (resources, result)
}

pub(crate) fn discover_inner(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    p: &Program,
    dirty_aliases: &[(u64, u64)],
    inspect: &mut impl FnMut(usize, &[u32], Option<[u32; 4]>),
) -> Result<BTreeMap<usize, Bindings>, Error> {
    discover_resident(maps, backing, ctx, shader, p, dirty_aliases, false, inspect)
}

pub(crate) fn discover_resident(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    p: &Program,
    dirty_aliases: &[(u64, u64)],
    allow_surface_aliases: bool,
    inspect: &mut impl FnMut(usize, &[u32], Option<[u32; 4]>),
) -> Result<BTreeMap<usize, Bindings>, Error> {
    discover_resident_plan(
        maps,
        backing,
        ctx,
        shader,
        &crate::shader_analysis::Plan::new(p),
        None,
        dirty_aliases,
        allow_surface_aliases,
        inspect,
    )
}

/// `calls`: the SGPRs the program's subroutines may write ([`call_clobbers`]);
/// None refuses a program with a call (`skipped_image_descriptor_call`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn discover_resident_plan(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    p: &crate::shader_analysis::Plan,
    calls: Option<u128>,
    dirty_aliases: &[(u64, u64)],
    allow_surface_aliases: bool,
    inspect: &mut impl FnMut(usize, &[u32], Option<[u32; 4]>),
) -> Result<BTreeMap<usize, Bindings>, Error> {
    discover_resident_plan_loads(
        maps,
        backing,
        ctx,
        shader,
        p,
        calls,
        dirty_aliases,
        allow_surface_aliases,
        inspect,
        None,
    )
}

/// [`discover_resident_plan`], also giving the dword offsets of the scalar loads whose
/// address it resolved from the draw's inputs and whose every word it read
/// (`HostAbi::scalar_load_mapped`; research note `docs/research/s35-scc-smem.md`).
/// Proofs stop at a call: its scalar clobber summary does not prove memory effects.
/// Descriptor discovery still continues with the callee-written SGPRs unknown.
#[allow(clippy::too_many_arguments)]
pub(crate) fn discover_resident_plan_loads(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    p: &crate::shader_analysis::Plan,
    calls: Option<u128>,
    dirty_aliases: &[(u64, u64)],
    allow_surface_aliases: bool,
    inspect: &mut impl FnMut(usize, &[u32], Option<[u32; 4]>),
    loads: Option<&mut std::collections::BTreeSet<usize>>,
) -> Result<BTreeMap<usize, Bindings>, Error> {
    discover_with_calls::<false>(
        shader,
        p,
        calls,
        dirty_aliases,
        allow_surface_aliases,
        inspect,
        &mut |at, word| maps.read(backing, ctx, at, word),
        None,
        loads,
    )
}

/// The SGPRs (bit n: `s[n]`) any of `subroutines` writes, for discovery across
/// their calls. A call runs one of them in place (cfg `check_call`: it returns to
/// the block after the call and keeps the return pair), so every scalar register
/// it does not write keeps its value; a written one becomes unknown. Discovery
/// tracks scalar values only and never guesses which subroutine ran. None when a
/// subroutine itself has an image instruction: its descriptor sites belong to no
/// discovered program and stay refused.
pub(crate) fn call_clobbers<'a>(
    subroutines: impl IntoIterator<Item = &'a Program>,
) -> Option<u128> {
    let mut written = 0u128;
    for p in subroutines {
        for (_, i) in &p.insts {
            if matches!(i.body, Body::Mimg { .. }) {
                return None;
            }
            written |= opgpu_gcn::cfg::exec::scalar_writes(i).regs;
        }
    }
    Some(written)
}

/// Probe the same scalar loads used by descriptor discovery, without reading
/// pending bytes or treating an image's GPU sampling range as a CPU read.
#[cfg(test)]
pub(crate) fn needs_host_read(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    p: &Program,
    pending: &mut impl FnMut(u64, u64) -> bool,
) -> bool {
    needs_host_read_plan(
        maps,
        backing,
        ctx,
        shader,
        &crate::shader_analysis::Plan::new(p),
        None,
        pending,
    )
}
pub(crate) fn needs_host_read_plan(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    p: &crate::shader_analysis::Plan,
    calls: Option<u128>,
    pending: &mut impl FnMut(u64, u64) -> bool,
) -> bool {
    let mut blocked = false;
    let _ = discover_with_calls::<false>(
        shader,
        p,
        calls,
        &[],
        false,
        &mut |_, _, _| {},
        &mut |at, word| {
            if pending(at, word.len() as u64) {
                blocked = true;
                return Err(Fault::packet(
                    at,
                    "descriptor read requires pending GPU publication",
                ));
            }
            maps.read(backing, ctx, at, word)
        },
        None,
        None,
    );
    blocked
}

fn discover_with_read<const AUDIT: bool>(
    shader: &Shader,
    p: &crate::shader_analysis::Plan,
    dirty_aliases: &[(u64, u64)],
    allow_surface_aliases: bool,
    inspect: &mut impl FnMut(usize, &[u32], Option<[u32; 4]>),
    read: &mut impl FnMut(u64, &mut [u8]) -> Result<(), Fault>,
    audit: Option<&mut dyn FnMut(usize, &opgpu_gcn::Instruction, &[Option<u32>; 104])>,
    loads: Option<&mut std::collections::BTreeSet<usize>>,
) -> Result<BTreeMap<usize, Bindings>, Error> {
    discover_with_calls::<AUDIT>(
        shader,
        p,
        None,
        dirty_aliases,
        allow_surface_aliases,
        inspect,
        read,
        audit,
        loads,
    )
}

#[allow(clippy::too_many_arguments)]
fn discover_with_calls<const AUDIT: bool>(
    shader: &Shader,
    p: &crate::shader_analysis::Plan,
    calls: Option<u128>,
    dirty_aliases: &[(u64, u64)],
    allow_surface_aliases: bool,
    inspect: &mut impl FnMut(usize, &[u32], Option<[u32; 4]>),
    read: &mut impl FnMut(u64, &mut [u8]) -> Result<(), Fault>,
    mut audit: Option<&mut dyn FnMut(usize, &opgpu_gcn::Instruction, &[Option<u32>; 104])>,
    mut loads: Option<&mut std::collections::BTreeSet<usize>>,
) -> Result<BTreeMap<usize, Bindings>, Error> {
    if p.relative {
        return Err(Error::Unresolved(
            "skipped_image_descriptor_relative_register",
        ));
    }
    let mut initial = [None; 104];
    if shader.user_sgprs() > 16 {
        return Err(Error::Unresolved("skipped_image_descriptor_launch"));
    }
    if p.calls && calls.is_none() {
        return Err(Error::Unresolved("skipped_image_descriptor_call"));
    }
    for (dst, word) in initial
        .iter_mut()
        .zip(shader.user_data.iter())
        .take(shader.user_sgprs() as usize)
    {
        *dst = Some(*word);
    }
    let mut incoming: Vec<Option<Registers>> = vec![None; p.blocks.len()];
    incoming[0] = Some(initial);
    let mut bindings = BTreeMap::new();
    let mut unconditional = vec![false; p.blocks.len()];
    unconditional[0] = true;
    // A callee may change memory even when its SGPR clobber mask is empty.
    // Keep descriptor discovery, but never export a no-fault proof after a call.
    let mut after_calls = (loads.is_some() && p.calls).then(|| vec![false; p.blocks.len()]);
    for (block_index, block) in p.blocks.iter().enumerate() {
        let Some(mut r) = incoming[block_index] else {
            continue;
        };
        // A counted loop's header (chapter 09 amendment 2026-12-09): every
        // forward edge into it is already joined (blocks are in offset order),
        // and the back edge is not. An SGPR the loop never writes has the same
        // value on the back edge; one it writes is unknown on every iteration.
        // Facts derived inside the body from this state hold on every
        // iteration, so one walk is exact and the back edge adds nothing.
        if let Some(l) = p.counted_loops.iter().find(|l| l.header == block_index) {
            for (n, value) in r.iter_mut().enumerate() {
                if l.writes & (1u128 << n) != 0 {
                    *value = None;
                }
            }
        }
        for step in &block.steps {
            let offset = step.offset;
            let i = &step.instruction;
            if AUDIT {
                if let Some(observer) = &mut audit {
                    observer(offset, i, &r);
                }
                if matches!(i.body, Body::Mimg { .. }) {
                    // Inventory admits each actual T#/S# independently. A refused
                    // site must not conceal later descriptors in this CFG.
                    continue;
                }
            }
            match i.body {
                Body::Mimg {
                    srsrc, ssamp, r128, ..
                } => {
                    let raw = span(&r, srsrc, if r128 { 4 } else { 8 })
                        .ok_or(Error::Unresolved("skipped_image_resource_unresolved"))?;
                    // Snapshot this instruction's pair before either admission
                    // can fail. Do not reuse a previous MIMG's sampler, and do
                    // not turn unknown SGPRs into zero-filled descriptor words.
                    let sampler_raw = if matches!(i.op, 0..=5 | 14) {
                        None
                    } else {
                        span(&r, ssamp, 4).map(|w| w.try_into().unwrap())
                    };
                    inspect(offset, &raw, sampler_raw);
                    let resource = p.resource(&raw)?;
                    // The catalogue gives an exact admitted allocation, before
                    // any texel can be consumed. Drain/publish resident writes
                    // through every readable VA alias, then rebuild discovery.
                    // The GPU guard remains necessary for dynamic buffer reads.
                    let range = resource.surface().range();
                    if !allow_surface_aliases
                        && dirty_aliases
                            .iter()
                            .any(|&(lo, hi)| range.start < hi && lo < range.end)
                    {
                        return Err(Error::Resident);
                    }
                    let samplers = if matches!(i.op, 0..=5 | 14) {
                        vec![]
                    } else {
                        let raw = sampler_raw
                            .ok_or(Error::Unresolved("skipped_image_sampler_unresolved"))?;
                        vec![Sampler::new(raw)?]
                    };
                    bindings.insert(
                        offset,
                        Bindings {
                            resources: vec![resource],
                            samplers,
                        },
                    );
                }
                Body::Smrd {
                    sdst,
                    sbase,
                    offset,
                } => {
                    let offset_dw = step.offset;
                    let Some((count, buffer)) = crate::shader_analysis::scalar_load(i.op) else {
                        invalidate(&mut r, sdst, 1);
                        continue;
                    };
                    let base = span(&r, sbase, if buffer { 4 } else { 2 });
                    let off = match offset {
                        SmrdOffset::Imm(v) => Some(u64::from(v) * 4),
                        SmrdOffset::Literal(v) => Some(u64::from(v) * 4),
                        SmrdOffset::Sgpr(v) => value(&r, v).map(u64::from),
                    };
                    if let (Some(base), Some(off)) = (base, off) {
                        // Liverpool V# has an eight-bit base high field. Its
                        // padding is not part of the address; ordinary scalar
                        // pointers retain their complete high word.
                        let address = u64::from(base[0])
                            | (u64::from(if buffer { base[1] & 0xff } else { base[1] }) << 32);
                        let start = address.checked_add(off).ok_or(Error::Unresolved(
                            "skipped_image_descriptor_address_overflow",
                        ))? & !3;
                        let limit = if buffer {
                            let stride = (base[1] >> 16) & 16383;
                            Some(address + u64::from(base[2]) * u64::from(stride.max(1)))
                        } else {
                            None
                        };
                        for n in 0..count {
                            let Operand::Sgpr(d) = sdst else { break };
                            let dest = d as usize + n;
                            if dest >= 104 {
                                return Err(Error::Unresolved(
                                    "skipped_image_descriptor_register_span",
                                ));
                            }
                            let at = if AUDIT {
                                let range = (n as u64)
                                    .checked_mul(4)
                                    .and_then(|offset| start.checked_add(offset))
                                    .filter(|at| at.checked_add(4).is_some());
                                let Some(at) = range else {
                                    r[dest] = None;
                                    continue;
                                };
                                at
                            } else {
                                // The ordinary fail-stop path never continues
                                // past its first failed MAP read.
                                start + n as u64 * 4
                            };
                            if limit.is_none_or(|end| at + 4 <= end) {
                                if dirty_aliases.iter().any(|&(lo, hi)| at < hi && at + 4 > lo) {
                                    return Err(Error::Resident);
                                }
                                let mut word = [0; 4];
                                if let Err(e) = read(at, &mut word) {
                                    if AUDIT {
                                        r[dest] = None;
                                        continue;
                                    }
                                    return Err(if unconditional[block_index] {
                                        Error::Memory(e)
                                    } else {
                                        Error::Unresolved(
                                            "skipped_image_descriptor_conditional_memory",
                                        )
                                    });
                                }
                                r[dest] = Some(u32::from_le_bytes(word));
                            } else if AUDIT {
                                r[dest] = None;
                            } else {
                                // An out-of-range scalar buffer word is zero (as
                                // gcn::interp and the recompiler), never the
                                // register's previous value.
                                r[dest] = Some(0);
                            }
                        }
                        // Every word this load makes was read through MAP at the
                        // address every wave computes (a failed read ended the
                        // draw above): HostAbi::scalar_load_mapped.
                        if !AUDIT
                            && !after_calls.as_ref().is_some_and(|calls| calls[block_index])
                            && matches!(sdst, Operand::Sgpr(_))
                        {
                            if let Some(loads) = loads.as_deref_mut() {
                                loads.insert(offset_dw);
                            }
                        }
                    } else {
                        invalidate(&mut r, sdst, count);
                    }
                }
                Body::Sop1 { sdst, ssrc0 } => {
                    let count = step.dst_words;
                    let wide = count == 2;
                    let a = value(&r, ssrc0);
                    let high = if wide {
                        match ssrc0 {
                            Operand::Sgpr(n) => r.get(n as usize + 1).copied().flatten(),
                            Operand::Int(v) => Some(if v < 0 { u32::MAX } else { 0 }),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let out = match i.op {
                        3 | 4 => a,
                        7 => a.map(|x| !x),
                        _ => None,
                    };
                    invalidate(&mut r, sdst, count);
                    set(&mut r, sdst, out);
                    if wide {
                        if let Operand::Sgpr(n) = sdst {
                            set(
                                &mut r,
                                Operand::Sgpr(n + 1),
                                if i.op == 4 { high } else { None },
                            );
                        }
                    }
                }
                Body::Sop2 { sdst, ssrc0, ssrc1 } => {
                    let out = value(&r, ssrc0).zip(value(&r, ssrc1)).and_then(|(a, b)| {
                        Some(match i.op {
                            0 | 2 => a.wrapping_add(b),
                            1 | 3 => a.wrapping_sub(b),
                            38 => a.wrapping_mul(b),
                            14 => a & b,
                            16 => a | b,
                            18 => a ^ b,
                            30 => a.wrapping_shl(b & 31),
                            32 => a.wrapping_shr(b & 31),
                            _ => return None,
                        })
                    });
                    // Destination width differs from both the type spelling
                    // and source width (e.g. s_bfe_u64, s_bcnt1_i32_b64).
                    invalidate(&mut r, sdst, step.dst_words);
                    set(&mut r, sdst, out);
                }
                Body::Sopk { sdst, simm16, .. } => {
                    let out = if i.op == 0 {
                        Some(simm16 as i16 as i32 as u32)
                    } else {
                        None
                    };
                    invalidate(&mut r, sdst, step.dst_words);
                    set(&mut r, sdst, out);
                }
                Body::Vop1 { vdst, .. } | Body::Vop2 { vdst, .. } => {
                    invalidate(&mut r, vdst, step.dst_words)
                }
                Body::Vop3 { vdst, sdst, .. } => {
                    invalidate(&mut r, vdst, step.dst_words);
                    if let Some(d) = sdst {
                        invalidate(&mut r, d, 2);
                    }
                }
                _ => (),
            }
        }
        if let opgpu_gcn::cfg::Terminator::Call { ret, .. } = block.term {
            // The callee ran in place: what it may write is unknown after it,
            // and so is the return pair the call instruction saved.
            let clobbered = calls.unwrap_or(u128::MAX) | (3u128 << ret);
            for (n, value) in r.iter_mut().enumerate() {
                if clobbered & (1u128 << n) != 0 {
                    *value = None;
                }
            }
        }
        for next in block.term.successors() {
            if let Some(after_calls) = &mut after_calls {
                after_calls[next] |= after_calls[block_index]
                    || matches!(block.term, opgpu_gcn::cfg::Terminator::Call { .. });
            }
            unconditional[next] |= unconditional[block_index] && block.term.successors().len() == 1;
            if p.blocks[next].start <= block.start {
                if p.counted_loops
                    .iter()
                    .any(|l| l.latch == block_index && l.header == next)
                {
                    // Already covered by the header's state (above).
                    continue;
                }
                return Err(Error::Unresolved("skipped_image_descriptor_loop"));
            }
            match &mut incoming[next] {
                None => incoming[next] = Some(r),
                Some(old) => {
                    for (a, b) in old.iter_mut().zip(r) {
                        if *a != b {
                            *a = None;
                        }
                    }
                }
            }
        }
    }
    Ok(bindings)
}
fn invalidate(r: &mut Registers, d: Operand, count: usize) {
    if let Operand::Sgpr(n) = d {
        for item in r.iter_mut().skip(n as usize).take(count) {
            *item = None;
        }
    }
}

/// Permit masks built from EXEC/VCC and saved masks, not literal lane numbers,
/// user SGPR masks or wave-mask observations. The recompiler independently proves
/// narrowing/parking and refuses reductions of per-lane VCC/EXEC. This needs no
/// wave64 subgroup: only each invocation's predicate and its raster quad matter.
pub(crate) fn validate_masks(p: &Program) -> Result<(), &'static str> {
    validate_masks_detail(p).map_err(|why| why.reason)
}

/// The offending site belongs to the immutable decoded program; raw words are
/// attached by the byte-checked program cache, never reread for diagnostics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MaskRefusal {
    pub reason: &'static str,
    pub instruction: usize,
    pub rule: &'static str,
}

/// Semantic proofs for the coverage allow-list, not a general SALU value
/// analysis. EXEC is mutable: Exec0 denotes only its launch value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CoverageValue {
    Exec0,
    WqmExec0,
    Const(u64),
    Unknown,
}

/// None is a comparison/predicate expression supported by the existing lane
/// model; it makes no claim to be an exact wave-wide coverage value. In contrast,
/// Some(Unknown) has no allow-list proof. A derived read of it must refuse
/// immediately; it must never be propagated through arbitrary instructions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CoverageFact {
    value: Option<CoverageValue>,
    // When value is a per-lane predicate, retain its coverage bound. Mixing a
    // comparison into WQM must not erase the difference from initial EXEC.
    predicate_coverage: CoverageValue,
    exec_derived: bool,
    /// A complemented per-lane predicate `!P` (`s_not_b64`, `s_nor_b64`,
    /// `s_nand_b64`, `s_xnor_b64`, research note `s35-io-loops.md`).
    /// `predicate_coverage` keeps the bound S of `P`. `!P` has ones on every
    /// lane whose `P` bit is 0, also lanes outside S and lanes the host has
    /// no counterpart for, so its own coverage is all ones (`coverage`). Each
    /// lane's own bit is exact on both sides (bitwise, per lane), but no
    /// whole-wave test, EXEC write or per-lane read may see it. `binary`
    /// rewrites every operation on it with De Morgan's laws, so `b & !P` is
    /// `andn2(b, P)` and gets the bound rule of `andn2`.
    outside: bool,
}
impl CoverageFact {
    const UNKNOWN: Self = Self {
        value: Some(CoverageValue::Unknown),
        predicate_coverage: CoverageValue::Unknown,
        exec_derived: false,
        outside: false,
    };
    fn known(value: CoverageValue) -> Self {
        Self {
            value: Some(value),
            predicate_coverage: CoverageValue::Unknown,
            exec_derived: matches!(value, CoverageValue::Exec0 | CoverageValue::WqmExec0),
            outside: false,
        }
    }
    fn unsupported(self) -> bool {
        self.value == Some(CoverageValue::Unknown)
    }
    /// A subset of the launch EXEC: the launch EXEC, none, or a per-lane
    /// predicate bounded by either.
    fn within_launch(self) -> bool {
        use CoverageValue::*;
        matches!(self.coverage(), Exec0 | Const(0))
    }
    fn coverage(self) -> CoverageValue {
        if self.outside {
            return CoverageValue::Const(u64::MAX);
        }
        self.value.unwrap_or(self.predicate_coverage)
    }
    /// For a complement `!P`, the predicate `P` (`outside` documents the
    /// representation); any other fact is returned unchanged.
    fn uncomplemented(self) -> Self {
        Self {
            outside: false,
            ..self
        }
    }
    fn predicate(self) -> Self {
        if self.unsupported() {
            self
        } else if self.outside {
            // No compare runs under a complemented EXEC (EXEC writes of a
            // complement refuse); keep the guard local anyway.
            Self {
                value: Some(CoverageValue::Unknown),
                outside: false,
                ..self
            }
        } else {
            Self {
                value: None,
                predicate_coverage: self.coverage(),
                ..self
            }
        }
    }
    fn not(self) -> Self {
        use CoverageValue::*;
        match self.value {
            Some(Const(c)) => Self {
                value: Some(Const(!c)),
                ..self
            },
            // The complement of a per-lane predicate is a complement that
            // keeps the predicate's bound; the complement of a complement is
            // the predicate again.
            None if self.predicate_coverage != Unknown => Self {
                outside: !self.outside,
                ..self
            },
            _ => Self {
                value: Some(Unknown),
                ..self
            },
        }
    }
    fn wqm(self) -> Self {
        use CoverageValue::*;
        // WQM of `!P` is not a complement of a predicate (s_wqm_b64 of a
        // complement also refuses at the instruction).
        if self.outside {
            return Self {
                value: Some(Unknown),
                outside: false,
                ..self
            };
        }
        let value = self.value.map(|v| match v {
            Exec0 | WqmExec0 => WqmExec0,
            Const(c) => Const((0..16).fold(0, |r, q| {
                r | if c & (15 << (q * 4)) != 0 {
                    15 << (q * 4)
                } else {
                    0
                }
            })),
            Unknown => Unknown,
        });
        let predicate_coverage = if self.value.is_none() {
            Self::known(self.predicate_coverage).wqm().value.unwrap()
        } else {
            self.predicate_coverage
        };
        Self {
            value,
            predicate_coverage,
            ..self
        }
    }
    fn binary(op: &str, a: Self, b: Self) -> Self {
        use CoverageValue::*;
        // Saveexec includes the complemented forms too; apply the same algebra.
        match op {
            "nand" => return Self::binary("and", a, b).not(),
            "nor" => return Self::binary("or", a, b).not(),
            "xnor" => return Self::binary("xor", a, b).not(),
            _ => (),
        }
        // A complemented operand (`outside`): rewrite with De Morgan's laws so
        // the algebra below only sees predicates. `b & !P` is `andn2(b, P)`,
        // bounded only under the `andn2` rule; `!P & !Q` is `!(P | Q)`.
        if a.outside || b.outside {
            let (p, q) = (a.uncomplemented(), b.uncomplemented());
            // Whether each operand of the AND/OR/XOR is negated.
            let (na, nb) = match op {
                "and" | "or" | "xor" => (a.outside, b.outside),
                "andn2" | "orn2" => (a.outside, !b.outside),
                _ => return Self::UNKNOWN,
            };
            let and = matches!(op, "and" | "andn2");
            return match (op, na, nb) {
                ("xor", true, true) => Self::binary("xor", p, q),
                ("xor", _, _) => Self::binary("xor", p, q).not(),
                // and: P & Q, !P & Q, P & !Q, !(P | Q).
                (_, false, false) if and => Self::binary("and", p, q),
                (_, true, false) if and => Self::binary("andn2", q, p),
                (_, false, true) if and => Self::binary("andn2", p, q),
                (_, true, true) if and => Self::binary("or", p, q).not(),
                // or: P | Q, !(P & !Q), !(Q & !P), !(P & Q).
                (_, false, false) => Self::binary("or", p, q),
                (_, true, false) => Self::binary("andn2", p, q).not(),
                (_, false, true) => Self::binary("andn2", q, p).not(),
                (_, true, true) => Self::binary("and", p, q).not(),
            };
        }
        let (av, bv) = (a.value, b.value);
        let zero = Some(Const(0));
        let ones = Some(Const(u64::MAX));
        // `-1 & !b`, `0 | !b` and `-1 ^ b` are complements of a non-constant
        // operand (constant pairs fold below).
        if !matches!(bv, Some(Const(_))) {
            match op {
                "andn2" if av == ones => return b.not(),
                "orn2" if av == zero => return b.not(),
                "xor" if av == ones => return b.not(),
                _ => (),
            }
        }
        if op == "xor" && bv == ones && !matches!(av, Some(Const(_))) {
            return a.not();
        }
        let value = if let (Some(Const(a)), Some(Const(b))) = (av, bv) {
            Some(Const(match op {
                "and" => a & b,
                "or" => a | b,
                "andn2" => a & !b,
                "orn2" => a | !b,
                "xor" => a ^ b,
                _ => return Self::UNKNOWN,
            }))
        } else {
            match op {
                "and" if av == zero || bv == zero => zero,
                "and" if av == ones => bv,
                "and" if bv == ones => av,
                "or" if av == ones || bv == ones => ones,
                "or" | "xor" if av == zero => bv,
                "or" | "xor" | "andn2" if bv == zero => av,
                "andn2" if av == zero || bv == ones => zero,
                "orn2" if av == ones || bv == zero => ones,
                "orn2" if bv == ones => av,
                // Equal *known* values are aliases. Two Unknowns need not agree.
                "and" | "or" if av == bv && av.is_some() && av != Some(Unknown) => av,
                "andn2" | "xor" if av == bv && av.is_some() && av != Some(Unknown) => zero,
                "orn2" if av == bv && av.is_some() && av != Some(Unknown) => ones,
                "and"
                    if matches!(
                        (av, bv),
                        (Some(Exec0), Some(WqmExec0)) | (Some(WqmExec0), Some(Exec0))
                    ) =>
                {
                    Some(Exec0)
                }
                "or" if matches!(
                    (av, bv),
                    (Some(Exec0), Some(WqmExec0)) | (Some(WqmExec0), Some(Exec0))
                ) =>
                {
                    Some(WqmExec0)
                }
                "andn2" if (av, bv) == (Some(Exec0), Some(WqmExec0)) => zero,
                "orn2" if (av, bv) == (Some(WqmExec0), Some(Exec0)) => ones,
                _ if av == Some(Unknown) || bv == Some(Unknown) => Some(Unknown),
                // Retain the established comparison-mask operations (e.g. W3).
                _ if av.is_none() || bv.is_none() => None,
                _ => Some(Unknown),
            }
        };
        let mut result = Self {
            value,
            predicate_coverage: Unknown,
            exec_derived: !matches!(value, Some(Const(_))) && (a.exec_derived || b.exec_derived),
            outside: false,
        };
        if value.is_none() {
            let (ac, bc) = (a.coverage(), b.coverage());
            result.predicate_coverage = match op {
                "and" | "or" => Self::binary(op, Self::known(ac), Self::known(bc))
                    .value
                    .unwrap(),
                "andn2" if ac == bc || ac == Exec0 && bc == WqmExec0 => ac,
                "xor" if ac == bc => ac,
                // Constant identities retain the selected predicate's bound.
                "xor" | "andn2" if bv == zero => ac,
                "xor" if av == zero => bc,
                "orn2" if bv == ones => ac,
                "andn2" | "orn2" | "xor" => Unknown,
                _ => Unknown,
            };
            if result.predicate_coverage == Unknown {
                result.value = Some(Unknown);
            }
        }
        result
    }
}

/// A bounded disjunction of path values. Transfers examine every alternative;
/// losing the bound produces Unknown with the union of EXEC provenance.
#[derive(Clone, Copy, Debug)]
struct CoverageSet {
    values: [CoverageFact; 4],
    len: usize,
}
impl CoverageSet {
    const UNKNOWN: Self = Self::one(CoverageFact::UNKNOWN);
    const fn one(value: CoverageFact) -> Self {
        Self {
            values: [value; 4],
            len: 1,
        }
    }
    fn known(value: CoverageValue) -> Self {
        Self::one(CoverageFact::known(value))
    }
    fn members(&self) -> &[CoverageFact] {
        &self.values[..self.len]
    }
    fn exec_derived(self) -> bool {
        self.members().iter().any(|v| v.exec_derived)
    }
    fn unknown(exec_derived: bool) -> Self {
        Self::one(CoverageFact {
            exec_derived,
            ..CoverageFact::UNKNOWN
        })
    }
    fn insert(&mut self, value: CoverageFact) {
        if self.members().contains(&value) {
            return;
        }
        if self.len == self.values.len() {
            *self = Self::unknown(self.exec_derived() || value.exec_derived);
        } else {
            self.values[self.len] = value;
            self.len += 1;
        }
    }
    fn join(&mut self, other: Self) {
        for &value in other.members() {
            self.insert(value);
        }
    }
    /// The same set of alternatives (members are distinct).
    fn same(&self, other: &Self) -> bool {
        self.len == other.len && other.members().iter().all(|v| self.members().contains(v))
    }
    fn map(self, f: impl Fn(CoverageFact) -> CoverageFact) -> Self {
        let mut result = Self::one(f(self.values[0]));
        for &value in &self.members()[1..] {
            result.insert(f(value));
        }
        result
    }
    fn unsupported(self) -> bool {
        self.members().iter().any(|v| v.unsupported())
    }
    fn unsupported_branch(self) -> bool {
        self.members()
            .iter()
            .any(|v| (v.exec_derived && v.unsupported()) || v.outside)
    }
    /// A member is a complement (`CoverageFact::outside`).
    fn outside(self) -> bool {
        self.members().iter().any(|v| v.outside)
    }
    fn constant_mask(self) -> bool {
        self.members()
            .iter()
            .all(|v| matches!(v.value, Some(CoverageValue::Const(0 | u64::MAX))))
    }
    fn predicate(self) -> Self {
        self.map(CoverageFact::predicate)
    }
    fn not(self) -> Self {
        self.map(CoverageFact::not)
    }
    fn wqm(self) -> Self {
        self.map(CoverageFact::wqm)
    }
    fn binary(op: &str, a: Self, b: Self) -> Self {
        let mut result = Self::one(CoverageFact::binary(op, a.values[0], b.values[0]));
        for &a in a.members() {
            for &b in b.members() {
                result.insert(CoverageFact::binary(op, a, b));
            }
        }
        result
    }
}

#[derive(Clone, Copy)]
struct MaskPatterns {
    // Exact pair values and provenance of each 32-bit half are separate. A
    // partial overwrite invalidates the pair but preserves the untouched half.
    pairs: [CoverageSet; 128],
    derived_halves: u128,
    scc: CoverageSet,
    /// Buffer-only programs (`draw::buffer_exec_proof`): every EXEC write must
    /// stay within the launch EXEC. Their host invocations are exactly the
    /// live guest lanes, so lanes outside it have no host counterpart.
    live_lanes_only: bool,
    /// The pair (index into `pairs`) that holds `s_cselect_b64 d, exec|-1, 0`
    /// of the current EXEC on an EXEC-independent SCC, while neither it nor
    /// EXEC has been written since: the first step of the counted EXEC exit
    /// (`draw::loops::exec_exit`, chapter 09 amendment 2026-12-10).
    exec_select: Option<usize>,
}
impl MaskPatterns {
    fn initial() -> Self {
        let mut state = Self {
            pairs: [CoverageSet::UNKNOWN; 128],
            derived_halves: 3 << 126,
            scc: CoverageSet::UNKNOWN,
            live_lanes_only: false,
            exec_select: None,
        };
        state.pairs[125] = CoverageSet::unknown(true);
        state.pairs[126] = CoverageSet::known(CoverageValue::Exec0);
        state.pairs[127] = CoverageSet::unknown(true);
        state
    }
    fn pair(o: Operand) -> Option<usize> {
        match o {
            Operand::Sgpr(n) => Some(n as usize),
            Operand::FlatScratchLo => Some(104),
            Operand::FlatScratchHi => Some(105),
            Operand::VccLo => Some(106),
            Operand::VccHi => Some(107),
            Operand::TbaLo => Some(108),
            Operand::TbaHi => Some(109),
            Operand::TmaLo => Some(110),
            Operand::TmaHi => Some(111),
            Operand::Ttmp(n) => Some(112 + n as usize),
            Operand::M0 => Some(124),
            Operand::ExecLo => Some(126),
            Operand::ExecHi => Some(127),
            _ => None,
        }
    }
    fn read(&self, o: Operand) -> CoverageSet {
        match o {
            Operand::Int(c) => CoverageSet::known(CoverageValue::Const(c as i64 as u64)),
            Operand::Literal(c) => CoverageSet::known(CoverageValue::Const(u64::from(c))),
            Operand::Float(c) => CoverageSet::known(CoverageValue::Const(c.value().to_bits())),
            // SCC stores a mask-test fact for branches, not the numeric 0/1
            // value observed by SALU. Numeric copies must retain provenance.
            Operand::Scc => CoverageSet::unknown(self.scc.exec_derived()),
            Operand::Vccz => CoverageSet::unknown(self.depends(Operand::VccLo, 2)),
            Operand::Execz => CoverageSet::unknown(self.depends(Operand::ExecLo, 2)),
            _ => Self::pair(o).map_or(CoverageSet::UNKNOWN, |n| self.pairs[n]),
        }
    }
    fn reg_bits(o: Operand, width: u8) -> u128 {
        Self::pair(o).map_or(0, |n| {
            (n..(n + width as usize).min(128)).fold(0u128, |r, n| r | (1 << n))
        })
    }
    fn depends(&self, o: Operand, width: u8) -> bool {
        match o {
            Operand::Scc => self.scc.exec_derived(),
            Operand::Vccz => self.depends(Operand::VccLo, 2),
            Operand::Execz => self.depends(Operand::ExecLo, 2),
            _ => self.derived_halves & Self::reg_bits(o, width) != 0,
        }
    }
    fn read_width(&self, o: Operand, width: u8) -> CoverageSet {
        if let (Operand::Float(c), 1) = (o, width) {
            return CoverageSet::known(CoverageValue::Const(u64::from(
                (c.value() as f32).to_bits(),
            )));
        }
        if width == 1 && Self::pair(o).is_some() {
            // A numeric half has no whole-mask interpretation. Only a
            // constant identity in this same instruction can discharge it.
            CoverageSet::unknown(self.depends(o, width))
        } else {
            self.read(o).map(|f| {
                if width == 1 {
                    CoverageFact {
                        value: f.value.map(|v| match v {
                            CoverageValue::Const(c) => {
                                CoverageValue::Const(c & u64::from(u32::MAX))
                            }
                            v => v,
                        }),
                        ..f
                    }
                } else {
                    f
                }
            })
        }
    }
    fn pair_bits(n: usize) -> u128 {
        (1u128 << n) | if n < 127 { 1u128 << (n + 1) } else { 0 }
    }
    fn join(&mut self, other: Self) {
        self.derived_halves |= other.derived_halves;
        for (a, b) in self.pairs.iter_mut().zip(other.pairs) {
            a.join(b);
        }
        self.scc.join(other.scc);
        if self.exec_select != other.exec_select {
            self.exec_select = None;
        }
    }
    /// The same facts: a loop header's state has reached its fixpoint.
    fn same(&self, other: &Self) -> bool {
        self.derived_halves == other.derived_halves
            && self.live_lanes_only == other.live_lanes_only
            && self.exec_select == other.exec_select
            && self.scc.same(&other.scc)
            && self.pairs.iter().zip(&other.pairs).all(|(a, b)| a.same(b))
    }
    /// All numeric scalar reads must be independent of EXEC. Whole predicate
    /// operands have a separate, deliberately narrow contract below. This match
    /// is exhaustive over decoded bodies; no new encoding gets an empty read set.
    fn independent_reads(&self, i: &opgpu_gcn::decode::Instruction) -> bool {
        let name = i.name();
        if ["readlane", "readfirstlane", "writelane", "mbcnt"]
            .iter()
            .any(|n| name.contains(n))
        {
            return false;
        }
        if name.starts_with("v_movrel") && self.depends(Operand::M0, 1) {
            return false;
        }
        let widths = opgpu_gcn::disasm::widths::alu(name);
        let independent = |o, width| !self.depends(o, width);
        // The whole mask operand of a per-lane select is read as this lane's bit. A
        // comparison predicate is exact on both sides. So are the constant masks 0 and
        // all ones, and the launch EXEC (a saved copy, or one of the whole masks a
        // `s_cselect_b64` picks) while EXEC stays within the launch EXEC (research
        // note `s35-vcc-uniform.md`): a lane the guest writes is then a launch lane,
        // whose launch bit is 1 as in the host's all-ones EXEC. Lanes outside the
        // launch EXEC are not written by the guest; on the host they behave as live
        // lanes, as for every other vector instruction. Under a WQM-widened EXEC a
        // helper lane would read 0 in the guest and 1 on the host: refused.
        let exec_within_launch = self
            .read(Operand::ExecLo)
            .members()
            .iter()
            .all(|f| f.within_launch());
        let predicate = |o| {
            !self.depends(o, 2)
                || self.read(o).members().iter().all(|f| match f.value {
                    // A complement is 1 on lanes the guest left out of EXEC
                    // when its sources ran; that a host helper invocation
                    // reads the same bit there is not proven. Refused.
                    None => !f.outside,
                    Some(CoverageValue::Const(0 | u64::MAX)) => true,
                    Some(CoverageValue::Exec0) => exec_within_launch,
                    Some(_) => false,
                })
        };
        let mask_input = matches!(
            name,
            "v_cndmask_b32" | "v_addc_u32" | "v_subb_u32" | "v_subbrev_u32"
        );
        match i.body {
            Body::Sop1 { sdst, ssrc0 } => {
                // Relative addressing has no admitted coverage contract, even
                // when its encoded source itself is independent.
                if name.starts_with("s_movrel") {
                    return false;
                }
                (name == "s_getpc_b64" || independent(ssrc0, widths[1]))
                    && (!matches!(name, "s_cmov_b32" | "s_cmov_b64")
                        || independent(Operand::Scc, 1))
                    && (!matches!(
                        name,
                        "s_cmov_b32"
                            | "s_cmov_b64"
                            | "s_bitset0_b32"
                            | "s_bitset1_b32"
                            | "s_bitset0_b64"
                            | "s_bitset1_b64"
                    ) || independent(sdst, widths[0]))
            }
            Body::Sop2 { ssrc0, ssrc1, .. } => {
                independent(ssrc0, widths[1])
                    && independent(ssrc1, widths[2])
                    && (!matches!(
                        name,
                        "s_cselect_b32" | "s_cselect_b64" | "s_addc_u32" | "s_subb_u32"
                    ) || independent(Operand::Scc, 1))
            }
            Body::Sopc { ssrc0, ssrc1 } => {
                independent(ssrc0, widths[1]) && independent(ssrc1, widths[2])
            }
            Body::Sopk { sdst, .. } => {
                (matches!(name, "s_movk_i32" | "s_getreg_b32" | "s_setreg_imm32_b32")
                    || independent(sdst, 1))
                    && (name != "s_cmovk_i32" || independent(Operand::Scc, 1))
            }
            Body::Sopp { .. } if name == "s_ttracedata" => {
                // Compiler debug marker: the shared interpreter/lowering
                // NO_EFFECT contract has no shader-visible result. Its scalar
                // payload must still be independent of raster coverage.
                independent(Operand::M0, 1) && independent(Operand::VccLo, 2)
            }
            Body::Sopp { .. } => {
                // Branch conditions are checked using their mask-test facts.
                // Other SOPP side effects have no admitted EXEC contract.
                matches!(
                    name,
                    "s_nop"
                        | "s_endpgm"
                        | "s_branch"
                        | "s_cbranch_execz"
                        | "s_cbranch_execnz"
                        | "s_cbranch_scc0"
                        | "s_cbranch_scc1"
                        | "s_cbranch_vccz"
                        | "s_cbranch_vccnz"
                        | "s_waitcnt"
                )
            }
            Body::Vop1 { src0, .. } => {
                !matches!(name, "v_readfirstlane_b32" | "v_readlane_b32")
                    && independent(src0, widths[1])
            }
            Body::Vop2 { src0, vsrc1, .. } => {
                independent(src0, widths[1])
                    && independent(vsrc1, widths[2])
                    && (!mask_input || predicate(Operand::VccLo))
            }
            Body::Vopc { src0, vsrc1 } => {
                independent(src0, widths[1]) && independent(vsrc1, widths[2])
            }
            Body::Vop3 {
                vdst,
                mut src,
                abs,
                neg,
                ..
            } => {
                let count = match i.op {
                    0..=255 => 2,
                    256..=319 if mask_input => 3,
                    256..=319 if matches!(name, "v_mac_f32" | "v_mac_legacy_f32") => {
                        src[2] = vdst;
                        3
                    }
                    256..=319 => 2,
                    320..=383
                        if matches!(
                            name,
                            "v_mul_lo_u32"
                                | "v_mul_hi_u32"
                                | "v_mul_lo_i32"
                                | "v_mul_hi_i32"
                                | "v_lshl_b64"
                                | "v_lshr_b64"
                                | "v_ashr_i64"
                        ) =>
                    {
                        2
                    }
                    320..=383 => 3,
                    _ if name == "v_nop" => 0,
                    _ => 1,
                };
                src.into_iter().zip(&widths[1..]).take(count).enumerate()
                    .all(|(k, (o, &width))| {
                        if mask_input && k == 2 {
                            (abs | neg) & 4 == 0 && predicate(o)
                        } else {
                            independent(o, width)
                        }
                    })
                    // DIV_FMAS also reads VCC implicitly, but has no proved
                    // coverage pattern. Do not treat it as an ordinary FMA.
                    && (!matches!(name, "v_div_fmas_f32" | "v_div_fmas_f64")
                        || independent(Operand::VccLo, 2))
            }
            Body::Smrd { sbase, offset, .. } => {
                independent(
                    Operand::Sgpr(sbase),
                    if name.starts_with("s_buffer_") { 4 } else { 2 },
                ) && !matches!(offset, opgpu_gcn::decode::SmrdOffset::Sgpr(o)
                        if !independent(o, 1))
            }
            Body::Buffer {
                srsrc,
                soffset,
                lds,
                ..
            } => {
                independent(Operand::Sgpr(srsrc), 4)
                    && independent(soffset, 1)
                    && (!lds || independent(Operand::M0, 1))
            }
            Body::Mimg {
                srsrc, ssamp, r128, ..
            } => {
                independent(Operand::Sgpr(srsrc), if r128 { 4 } else { 8 })
                    && independent(Operand::Sgpr(ssamp), 4)
            }
            Body::Vintrp { .. } | Body::Ds { .. } => independent(Operand::M0, 1),
            Body::Exp { .. } => true,
            // No contract for FLAT's scratch/aperture state in image PSs.
            Body::Flat { .. } => false,
        }
    }

    /// The allow-list. A coverage-dependent instruction either matches one of
    /// these semantic patterns now, or is refused now, even if its result is dead.
    /// There is deliberately no transfer for arbitrary EXEC-derived arithmetic.
    fn admit(&mut self, i: &opgpu_gcn::decode::Instruction) -> Result<(), &'static str> {
        use opgpu_gcn::cfg::exec::scalar_writes;
        let name = i.name();
        let writes = scalar_writes(i);
        let widths = opgpu_gcn::disasm::widths::alu(name);
        let mut dest = None;
        let mut exec = None;
        let mut scc = None;
        let mut admitted = false;
        let mut call = false;
        let mut select = None;
        match i.body {
            Body::Sop1 { sdst, ssrc0 } => {
                let a = self.read_width(ssrc0, widths[1]);
                match name {
                    "s_mov_b64" | "s_wqm_b64" => {
                        let out = if name == "s_wqm_b64" { a.wqm() } else { a };
                        // Whole masks and constants can be copied; unknown
                        // independent data can only be copied as ordinary data.
                        // WQM of a complement would widen its outside lanes.
                        admitted = !out.unsupported() && !(name == "s_wqm_b64" && a.outside());
                        dest = Some((sdst, out));
                        if name == "s_wqm_b64" {
                            scc = Some(out);
                        }
                    }
                    "s_and_saveexec_b64" | "s_or_saveexec_b64" => {
                        let old = self.read(Operand::ExecLo);
                        let op = if name == "s_and_saveexec_b64" {
                            "and"
                        } else {
                            "or"
                        };
                        let out = CoverageSet::binary(op, a, old);
                        if out.unsupported() {
                            return Err("saveexec operands have no admitted coverage pattern");
                        }
                        admitted = true;
                        dest = Some((sdst, old));
                        exec = Some(out);
                        scc = Some(out);
                    }
                    // The callee (a cfg `Kind::Subroutine`: no call, no
                    // end, returns in place) is not part of this program.
                    // Its side of the contract is `coverage_callee_refusal`,
                    // checked per draw. This side: nothing the callee can
                    // read numerically is EXEC-derived (EXEC itself is
                    // closed to it), and EXEC is an admitted fact for its
                    // implicit gating and EXECZ tests.
                    "s_swappc_b64" => {
                        if self.derived_halves & !(3 << 126) != 0 || self.scc.exec_derived() {
                            return Err("call with EXEC-derived scalar state live");
                        }
                        if self.read(Operand::ExecLo).unsupported() {
                            return Err("call under EXEC without an admitted coverage pattern");
                        }
                        call = true;
                    }
                    "s_setpc_b64" | "s_rfe_b64" => {
                        return Err("indirect transfer in image program has no coverage contract");
                    }
                    _ if name.contains("saveexec") => {
                        return Err("saveexec opcode is not in the coverage allow-list");
                    }
                    // Independent constants need no coverage contract. They
                    // are retained only to recognize later clear/identity masks.
                    // The complement of a per-lane predicate is a complement
                    // (`CoverageFact::outside`); the SCC it writes refuses as
                    // a branch condition. NOT of EXEC itself stays unknown.
                    "s_not_b64" => {
                        let out = a.not();
                        admitted = self.depends(ssrc0, 2) && !out.unsupported();
                        dest = Some((sdst, out));
                        scc = Some(out);
                    }
                    _ => (),
                }
            }
            Body::Sop2 { sdst, ssrc0, ssrc1 } => {
                let extend = |v: CoverageSet| {
                    if widths[0] != 1 {
                        return v;
                    }
                    v.map(|f| match f.value {
                        Some(CoverageValue::Const(c)) => {
                            CoverageFact::known(CoverageValue::Const(c as u32 as i32 as i64 as u64))
                        }
                        _ => f,
                    })
                };
                let (a, b) = (
                    extend(self.read_width(ssrc0, widths[1])),
                    extend(self.read_width(ssrc1, widths[2])),
                );
                if let Some(
                    op @ ("and" | "or" | "andn2" | "orn2" | "xor" | "nand" | "nor" | "xnor"),
                ) = name
                    .strip_prefix("s_")
                    .and_then(|n| n.strip_suffix("_b64").or_else(|| n.strip_suffix("_b32")))
                {
                    // Equal operand *identity* is a proof even for an unknown
                    // numeric half. Equal abstract Unknowns are never aliases.
                    let mut out = if name == "s_orn2_b64"
                        && ssrc1 == Operand::ExecLo
                        && Self::pair(ssrc0).is_some()
                        && Self::pair(ssrc0) == self.exec_select
                    {
                        // `Y | ~E` with Y = SCC ? E (or ~0) : 0 and E this
                        // EXEC: all ones, or the complement of E. A known
                        // EXEC value is taken as the predicate it bounds
                        // (exact per lane), so `~E` is a bounded complement.
                        let mut out = CoverageSet::known(CoverageValue::Const(u64::MAX));
                        out.join(b.map(|e| match e.value {
                            Some(CoverageValue::Const(c)) => {
                                CoverageFact::known(CoverageValue::Const(!c))
                            }
                            _ => e.predicate().not(),
                        }));
                        out
                    } else if ssrc0 == ssrc1 && matches!(op, "xor" | "andn2" | "xnor" | "orn2") {
                        CoverageSet::known(CoverageValue::Const(if matches!(op, "xor" | "andn2") {
                            0
                        } else {
                            u64::MAX
                        }))
                    } else {
                        CoverageSet::binary(op, a, b)
                    };
                    if widths[0] == 1 {
                        out = out.map(|f| match f.value {
                            Some(CoverageValue::Const(c)) => {
                                CoverageFact::known(CoverageValue::Const(u64::from(c as u32)))
                            }
                            _ => f,
                        });
                        // Numeric reads are admitted only when annihilated to
                        // a proved constant in this very instruction.
                        admitted = out
                            .members()
                            .iter()
                            .all(|f| matches!(f.value, Some(CoverageValue::Const(_))));
                    } else {
                        admitted = !out.unsupported();
                    }
                    dest = Some((sdst, out));
                    scc = Some(out);
                } else if name == "s_cselect_b64" && !self.scc.exec_derived() {
                    // SCC is independent of EXEC, so host and guest select the
                    // same operand: the result is one of the two whole masks,
                    // exactly as if an SCC branch had copied either of them
                    // and the paths joined. SCC itself is not written.
                    let mut out = a;
                    out.join(b);
                    admitted = !out.unsupported();
                    dest = Some((sdst, out));
                    if matches!(ssrc0, Operand::ExecLo | Operand::Int(-1))
                        && ssrc1 == Operand::Int(0)
                    {
                        select = Self::pair(sdst);
                    }
                }
            }
            Body::Vopc { .. } => {
                dest = Some((Operand::VccLo, self.read(Operand::ExecLo).predicate()));
            }
            Body::Vop2 { .. } if writes.regs & (3 << 106) != 0 => {
                dest = Some((Operand::VccLo, self.read(Operand::ExecLo).predicate()));
            }
            Body::Vop3 { vdst, sdst, .. } => {
                if i.op < 256 {
                    dest = Some((vdst, self.read(Operand::ExecLo).predicate()));
                } else if let Some(d) = sdst {
                    dest = Some((d, self.read(Operand::ExecLo).predicate()));
                }
            }
            _ => (),
        }
        // Explicit numeric EXEC reads keep the existing diagnostic category.
        if !admitted && !self.independent_reads(i) {
            return Err("instruction is not an admitted use of EXEC-derived state");
        }
        if name.starts_with("v_cmpx_") || name.starts_with("v_cmpsx_") {
            exec = Some(CoverageSet::binary(
                "and",
                self.read(Operand::ExecLo),
                self.read(Operand::ExecLo).predicate(),
            ));
        }
        let exec_bits = 3 << 126;
        if writes.regs & exec_bits != 0 && exec.is_none() {
            exec = dest.filter(|(d, _)| *d == Operand::ExecLo).map(|(_, f)| f);
        }
        if writes.regs & exec_bits != 0
            && (writes.regs & exec_bits != exec_bits || exec.is_none_or(|f| f.unsupported()))
        {
            return Err("EXEC write has no admitted coverage pattern");
        }
        if writes.regs & exec_bits != 0 && exec.is_some_and(|f| f.outside()) {
            return Err("EXEC write of a complemented predicate not bounded by an AND");
        }
        if self.live_lanes_only
            && writes.regs & exec_bits != 0
            && exec.is_some_and(|f| !f.members().iter().all(|m| m.within_launch()))
        {
            return Err("EXEC write may hold lanes outside the launch EXEC");
        }
        // Coverage masks may only live in ordinary SGPR pairs, VCC, or
        // EXEC. Do not let a copy configure M0, scratch/aperture or trap state
        // whose implicit consumers would need a different semantic contract.
        if dest.is_some_and(|(d, f)| {
            f.exec_derived()
                && !matches!(d, Operand::Sgpr(0..=102) | Operand::VccLo | Operand::ExecLo)
        }) {
            return Err("EXEC-derived mask destination is not in the coverage allow-list");
        }
        // Every derived input has already been accounted for by a listed
        // pattern. Unlisted instructions can therefore only write independent
        // data; they never propagate an unknown derived result.
        self.derived_halves &= !writes.regs;
        let dest = dest.and_then(|(d, out)| Self::pair(d).map(|n| (n, out)));
        let exec = exec.map(|out| (126, out));
        for (n, out) in dest.into_iter().chain(exec) {
            let written = writes.regs & Self::pair_bits(n);
            if out.exec_derived() {
                self.derived_halves |= written;
            }
        }
        for (n, fact) in self.pairs.iter_mut().enumerate() {
            let pair = Self::pair_bits(n);
            if writes.regs & pair != 0 {
                *fact = CoverageSet::unknown(self.derived_halves & pair != 0);
            }
        }
        if let Some(fact) = scc {
            self.scc = fact;
        } else if name.starts_with("s_cmp_")
            || name.starts_with("s_cmpk_")
            || name.starts_with("s_bitcmp")
            || matches!(
                name,
                "s_add_u32"
                    | "s_sub_u32"
                    | "s_add_i32"
                    | "s_sub_i32"
                    | "s_addc_u32"
                    | "s_subb_u32"
                    | "s_min_i32"
                    | "s_min_u32"
                    | "s_max_i32"
                    | "s_max_u32"
                    | "s_lshl_b32"
                    | "s_lshl_b64"
                    | "s_lshr_b32"
                    | "s_lshr_b64"
                    | "s_ashr_i32"
                    | "s_ashr_i64"
                    | "s_bfe_u32"
                    | "s_bfe_i32"
                    | "s_bfe_u64"
                    | "s_bfe_i64"
                    | "s_absdiff_i32"
                    | "s_addk_i32"
                    | "s_not_b32"
                    | "s_abs_i32"
            )
        {
            // Only definite, independent SCC definitions discharge a live
            // mask test. A may-write set is insufficient (e.g. MULK/SETVSKIP).
            // Every input has already passed independent_reads above.
            self.scc = CoverageSet::UNKNOWN;
        }
        for (n, out) in dest.into_iter().chain(exec) {
            let pair = Self::pair_bits(n);
            if writes.regs & pair == pair {
                self.pairs[n] = out;
            }
        }
        if self
            .exec_select
            .is_some_and(|n| call || writes.regs & (Self::pair_bits(n) | Self::pair_bits(126)) != 0)
        {
            self.exec_select = None;
        }
        if select.is_some() {
            self.exec_select = select;
        }
        if call {
            // The callee may write any scalar register except EXEC with
            // EXEC-independent data (its contract), so every exact value is
            // lost. VCC alone may also hold its add/sub carry: a per-lane
            // predicate of this EXEC, like the caller's own `v_add_i32`, or
            // the old independent value. Both alternatives stay; the carry
            // keeps VCC derived, so a later call or numeric use refuses.
            let carry = self.read(Operand::ExecLo).predicate();
            for pair in &mut self.pairs[..125] {
                *pair = CoverageSet::UNKNOWN;
            }
            self.pairs[106].join(carry);
            self.derived_halves |= 3 << 106;
            self.scc = CoverageSet::UNKNOWN;
        }
        Ok(())
    }
    fn unsupported_branch(&self, term: opgpu_gcn::cfg::Terminator) -> bool {
        use opgpu_gcn::cfg::{Cond, Terminator};
        let Terminator::Branch { cond, .. } = term else {
            return false;
        };
        let fact = match cond {
            Cond::Execz | Cond::Execnz => return self.read(Operand::ExecLo).unsupported(),
            Cond::Scc0 | Cond::Scc1 => self.scc,
            Cond::Vccz | Cond::Vccnz => self.read(Operand::VccLo),
        };
        fact.unsupported_branch()
    }
}

pub(crate) fn validate_masks_detail(p: &Program) -> Result<(), MaskRefusal> {
    validate_masks_from(p, MaskPatterns::initial())
}

/// `validate_masks_detail` for a buffer-only main program: additionally, no
/// EXEC write may hold a lane outside the launch EXEC (`within_launch`).
pub(crate) fn validate_live_lane_masks(p: &Program) -> Result<(), MaskRefusal> {
    validate_masks_from(
        p,
        MaskPatterns {
            live_lanes_only: true,
            ..MaskPatterns::initial()
        },
    )
}

/// Passes over a program with counted loops before its loop headers' EXEC
/// facts must have reached their fixpoint (each pass joins every back edge).
const MASK_FIXPOINT_PASSES: usize = 16;

fn validate_masks_from(p: &Program, initial: MaskPatterns) -> Result<(), MaskRefusal> {
    validate_masks_within(p, initial, MASK_FIXPOINT_PASSES)
}

/// [`validate_masks_from`] with a pass bound (tests use a small one).
fn validate_masks_within(
    p: &Program,
    initial: MaskPatterns,
    passes: usize,
) -> Result<(), MaskRefusal> {
    // A back edge is admitted only in a counted uniform loop (chapter 09
    // amendment 2026-12-09, `draw::loops::counted_loops`). Its facts join the
    // header's, and the program is walked again until no header changes.
    let mut counted = None;
    let mut back: Vec<Option<([bool; 108], MaskPatterns)>> = vec![None; p.blocks.len()];
    for _ in 0..passes {
        if !validate_masks_pass(p, initial, &mut back, &mut counted)? {
            return Ok(());
        }
    }
    Err(MaskRefusal {
        reason: "skipped_graphics_loop",
        instruction: p.insts.first().map_or(0, |(o, _)| *o),
        rule: "EXEC mask facts of a loop do not converge",
    })
}

/// One walk in block order. Back-edge states join `back`; returns whether any
/// of them changed (another pass is needed).
fn validate_masks_pass(
    p: &Program,
    initial: MaskPatterns,
    back: &mut [Option<([bool; 108], MaskPatterns)>],
    counted: &mut Option<bool>,
) -> Result<bool, MaskRefusal> {
    let mut changed = false;
    let mut incoming = back.to_vec();
    match &mut incoming[0] {
        Some((masks, coverage)) => {
            *masks = [false; 108];
            coverage.join(initial);
        }
        none => *none = Some(([false; 108], initial)),
    }
    for (index, block) in p.blocks.iter().enumerate() {
        let Some((mut masks, mut coverage)) = incoming[index] else {
            continue;
        };
        for &(offset, ref i) in &p.insts[block.insts.clone()] {
            let refusal = |reason, rule| MaskRefusal {
                reason,
                instruction: offset,
                rule,
            };
            if crate::draw::explicit_exec(i.body)
                && !matches!(i.body, Body::Sop1 { .. } | Body::Sop2 { .. })
            {
                return Err(refusal(
                    "skipped_image_exec_observation",
                    "numeric EXEC observation",
                ));
            }
            let is_mask = |o: Operand| match o {
                _ if coverage.read(o).constant_mask() => true,
                Operand::ExecLo | Operand::Int(0) | Operand::Int(-1) => true,
                Operand::VccLo => masks[106] && masks[107],
                Operand::Sgpr(n) => {
                    masks.get(n as usize).copied().unwrap_or(false)
                        && masks.get(n as usize + 1).copied().unwrap_or(false)
                }
                _ => false,
            };
            let mut dest = None;
            let mut tag = false;
            match i.body {
                Body::Sop1 { sdst, ssrc0 } => {
                    dest = Some((sdst, if i.name().ends_with("b64") { 2 } else { 1 }));
                    tag = is_mask(ssrc0)
                        && (matches!(i.name(), "s_mov_b64" | "s_wqm_b64" | "s_not_b64")
                            || i.name().ends_with("_saveexec_b64"));
                    if (matches!(sdst, Operand::ExecLo | Operand::ExecHi | Operand::Execz)
                        || matches!(ssrc0, Operand::ExecLo | Operand::ExecHi | Operand::Execz)
                        || i.name().contains("saveexec")
                        || i.name().contains("wqm"))
                        && !tag
                    {
                        return Err(refusal(
                            "skipped_image_exec_mask",
                            "unsupported EXEC mask operand",
                        ));
                    }
                }
                Body::Sop2 { sdst, ssrc0, ssrc1 } => {
                    dest = Some((sdst, if i.name().ends_with("b64") { 2 } else { 1 }));
                    // CSELECT picks one whole mask; its SCC is checked by
                    // `MaskPatterns::admit` (independent of EXEC).
                    tag = is_mask(ssrc0)
                        && is_mask(ssrc1)
                        && matches!(
                            i.name(),
                            "s_and_b64"
                                | "s_andn2_b64"
                                | "s_or_b64"
                                | "s_orn2_b64"
                                | "s_xor_b64"
                                | "s_nand_b64"
                                | "s_nor_b64"
                                | "s_xnor_b64"
                                | "s_cselect_b64"
                        );
                    if [sdst, ssrc0, ssrc1]
                        .into_iter()
                        .any(|o| matches!(o, Operand::ExecLo | Operand::ExecHi | Operand::Execz))
                        && !tag
                    {
                        return Err(refusal(
                            "skipped_image_exec_mask",
                            "unsupported EXEC mask operand",
                        ));
                    }
                }
                Body::Sopk { sdst, .. } => dest = Some((sdst, 1)),
                Body::Smrd { sdst, .. } => {
                    dest = Some((sdst, opgpu_gcn::disasm::widths::mem_data(i.name()) as usize))
                }
                Body::Vop1 { vdst, .. } | Body::Vop2 { vdst, .. } => dest = Some((vdst, 1)),
                Body::Vopc { .. } => {
                    dest = Some((Operand::VccLo, 2));
                    tag = true;
                }
                Body::Vop3 { sdst: Some(d), .. } => {
                    dest = Some((d, 2));
                    tag = true;
                }
                Body::Vop3 { vdst, .. } => {
                    // VOP3 comparisons may name an SGPR pair, rather than VCC.
                    // It is the same per-lane predicate, not a user lane mask.
                    tag = i.name().starts_with("v_cmp");
                    dest = Some((
                        vdst,
                        if tag {
                            2
                        } else {
                            opgpu_gcn::disasm::widths::alu(i.name())[0] as usize
                        },
                    ));
                }
                Body::Sopc { ssrc0, ssrc1 }
                    if [ssrc0, ssrc1].into_iter().any(|o| {
                        matches!(o, Operand::ExecLo | Operand::ExecHi | Operand::Execz)
                    }) =>
                {
                    return Err(refusal(
                        "skipped_image_exec_observation",
                        "numeric EXEC observation",
                    ))
                }
                _ => (),
            }
            if let Some((dest, count)) = dest {
                let index = match dest {
                    Operand::Sgpr(n) => Some(n as usize),
                    Operand::VccLo => Some(106),
                    Operand::VccHi => Some(107),
                    _ => None,
                };
                if let Some(index) = index {
                    for word in index..(index + count).min(masks.len()) {
                        masks[word] = tag;
                    }
                }
            }
            if let Err(rule) = coverage.admit(i) {
                return Err(refusal("skipped_image_exec_coverage", rule));
            }
        }
        if coverage.unsupported_branch(block.term) {
            return Err(MaskRefusal {
                reason: "skipped_image_exec_coverage",
                instruction: p.insts[block.insts.end - 1].0,
                rule: "EXEC-derived branch has unrepresentable coverage",
            });
        }
        if matches!(block.term, opgpu_gcn::cfg::Terminator::Call { .. }) {
            // The callee may overwrite any tagged register with plain data.
            masks = [false; 108];
        }
        for next in block.term.successors() {
            if next <= index {
                if !*counted.get_or_insert_with(|| crate::draw::loops::counted_loops(p).is_ok()) {
                    return Err(MaskRefusal {
                        reason: "skipped_graphics_loop",
                        instruction: p.insts[block.insts.end - 1].0,
                        rule: "back edge",
                    });
                }
                let joined = match back[next] {
                    Some((old_masks, old_coverage)) => {
                        let mut joined = (old_masks, old_coverage);
                        for (a, b) in joined.0.iter_mut().zip(masks) {
                            *a &= b;
                        }
                        joined.1.join(coverage);
                        changed |= joined.0 != old_masks || !joined.1.same(&old_coverage);
                        joined
                    }
                    None => {
                        changed = true;
                        (masks, coverage)
                    }
                };
                back[next] = Some(joined);
                continue;
            }
            if let Some((old_masks, old_coverage)) = &mut incoming[next] {
                for (a, b) in old_masks.iter_mut().zip(masks) {
                    *a &= b;
                }
                old_coverage.join(coverage);
            } else {
                incoming[next] = Some((masks, coverage));
            }
        }
    }
    Ok(changed)
}

/// The callee side of the call contract in `MaskPatterns::admit`, for every
/// subroutine an image program calls (the GNM fetch shader). The caller has
/// no EXEC-derived scalar state live at the call, so the callee may read any
/// scalar register. It must not observe or change EXEC itself, including
/// through register ranges that reach EXEC. The only EXEC-derived state it may
/// write is a VOP2/VOP3b add/sub carry into VCC (GCN2 `v_add_i32` always writes
/// one, e.g. for a fetch base offset), and then it must not read that carry.
/// The caller treats VCC as such a carry after every call. Any other vector
/// write to scalar state (compares, other VOP3b destinations, readlane) is a
/// per-lane mask the caller cannot see, and refuses. Everything else the
/// callee computes is per-invocation or from independent inputs, like the
/// caller's own instructions. Byte-only and stage-independent.
pub(crate) fn coverage_callee_refusal(p: &Program) -> Option<MaskRefusal> {
    use opgpu_gcn::cfg::{exec::scalar_writes, Cond, Terminator};
    const VCC: u128 = 3 << 106;
    const EXEC: u128 = 3 << 126;
    let refusal = |instruction, rule| {
        Some(MaskRefusal {
            reason: "skipped_image_exec_coverage",
            instruction,
            rule,
        })
    };
    // A register range (operand code, width) that includes EXEC.
    let reaches_exec = |start: usize, width: usize| start < 128 && start + width > 126;
    let operand_reaches_exec = |o: Operand, width: usize| {
        MaskPatterns::pair(o).is_some_and(|start| reaches_exec(start, width))
    };
    // Per block: the VCC halves that may hold a carry on some path into it.
    let mut incoming = vec![None::<u128>; p.blocks.len()];
    incoming[0] = Some(0);
    for (index, block) in p.blocks.iter().enumerate() {
        let Some(mut carry) = incoming[index] else {
            continue;
        };
        for &(offset, ref i) in &p.insts[block.insts.clone()] {
            let name = i.name();
            let writes = scalar_writes(i).regs;
            let ranges_reach_exec = match i.body {
                Body::Smrd { sdst, sbase, .. } => {
                    reaches_exec(
                        usize::from(sbase),
                        if name.starts_with("s_buffer_") { 4 } else { 2 },
                    ) || operand_reaches_exec(
                        sdst,
                        opgpu_gcn::disasm::widths::mem_data(name) as usize,
                    )
                }
                Body::Buffer { srsrc, .. } => reaches_exec(usize::from(srsrc), 4),
                Body::Mimg { .. } => {
                    return refusal(
                        offset,
                        "image instruction in a subroutine of an image program",
                    )
                }
                _ => false,
            };
            if crate::draw::explicit_exec(i.body)
                || ["saveexec", "wqm", "cmpx", "cmpsx"]
                    .iter()
                    .any(|n| name.contains(n))
                || name.starts_with("s_movrel")
                || writes & EXEC != 0
                || ranges_reach_exec
            {
                return refusal(
                    offset,
                    "subroutine of an image program observes or writes EXEC",
                );
            }
            // Every numeric or per-lane read of a live carry refuses; before
            // any carry nothing in the callee is EXEC-derived.
            if carry != 0 {
                let state = MaskPatterns {
                    pairs: [CoverageSet::UNKNOWN; 128],
                    derived_halves: carry,
                    scc: CoverageSet::UNKNOWN,
                    live_lanes_only: false,
                    exec_select: None,
                };
                if !state.independent_reads(i) {
                    return refusal(offset, "subroutine of an image program reads its VCC carry");
                }
            }
            let vector = matches!(
                i.body,
                Body::Vop1 { .. }
                    | Body::Vop2 { .. }
                    | Body::Vopc { .. }
                    | Body::Vop3 { .. }
                    | Body::Vintrp { .. }
            );
            let carry_out = vector
                && writes == VCC
                && matches!(
                    name,
                    "v_add_i32"
                        | "v_sub_i32"
                        | "v_subrev_i32"
                        | "v_addc_u32"
                        | "v_subb_u32"
                        | "v_subbrev_u32"
                );
            if vector && writes != 0 && !carry_out {
                return refusal(
                    offset,
                    "subroutine of an image program writes a per-lane mask to scalar state",
                );
            }
            carry = (carry & !writes) | if carry_out { VCC } else { 0 };
        }
        if carry != 0
            && matches!(
                block.term,
                Terminator::Branch {
                    cond: Cond::Vccz | Cond::Vccnz,
                    ..
                }
            )
        {
            return refusal(
                p.insts[block.insts.end - 1].0,
                "subroutine of an image program branches on its VCC carry",
            );
        }
        for next in block.term.successors() {
            if next <= index {
                return refusal(p.insts[block.insts.end - 1].0, "back edge");
            }
            *incoming[next].get_or_insert(0) |= carry;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use opgpu_gcn::cfg::Kind;

    #[test]
    fn cached_discovery_rechecks_descriptor_bytes_pending_reads_aliases_and_permissions() {
        use crate::{Map, PageImages, GPU_READ};
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(
            1,
            Map {
                va: 0x10000,
                size: 4096,
                attr: GPU_READ,
                backing: 1,
                backing_offset: 0,
            },
        )
        .unwrap();
        let mut pages = PageImages::default();
        pages.insert(1, 0, vec![0; 4096]).unwrap();
        let program =
            Program::build(&[0xc0c00900, 0xf0000f00, 0, 0xbf810000], Kind::Shader).unwrap();
        let plan = crate::shader_analysis::Plan::new(&program);
        let shader = Shader {
            stage: opgpu_drawstate::state::Stage::Ps,
            addr: 0x400,
            rsrc1: 0x42,
            rsrc2: 10 << 1,
            user_data: vec![0, 0, 0, 0, 0, 0, 0, 0, 0x10000, 0],
        };
        for base in [0x1000u32, 0x2000, 0x1000] {
            let words = [
                base,
                10 << 20,
                63 | 63 << 14,
                0xfac | 8 << 20 | 9 << 28,
                63 << 13,
                0,
                0,
                0,
            ];
            pages
                .write(
                    1,
                    0,
                    &words
                        .into_iter()
                        .flat_map(u32::to_le_bytes)
                        .collect::<Vec<_>>(),
                )
                .unwrap();
            let bindings = discover_resident_plan(
                &maps,
                &pages,
                1,
                &shader,
                &plan,
                None,
                &[],
                false,
                &mut |_, _, _| {},
            )
            .unwrap();
            let resource = &bindings[&1].resources[0];
            assert_eq!(resource.words(), words);
            let range = resource.surface().range();
            assert!(matches!(
                discover_resident_plan(
                    &maps,
                    &pages,
                    1,
                    &shader,
                    &plan,
                    None,
                    &[(range.start, range.end)],
                    false,
                    &mut |_, _, _| {}
                ),
                Err(Error::Resident)
            ));
            assert!(discover_resident_plan(
                &maps,
                &pages,
                1,
                &shader,
                &plan,
                None,
                &[(range.start, range.end)],
                true,
                &mut |_, _, _| {}
            )
            .is_ok());
            let mut probes = Vec::new();
            assert!(needs_host_read_plan(
                &maps,
                &pages,
                1,
                &shader,
                &plan,
                None,
                &mut |va, len| {
                    probes.push((va, len));
                    true
                }
            ));
            assert_eq!(probes, [(0x10000, 4)]);
            assert!(!needs_host_read_plan(
                &maps,
                &pages,
                1,
                &shader,
                &plan,
                None,
                &mut |_, _| false
            ));
        }
        maps.unmap(1, 0x10000, 4096).unwrap();
        assert!(matches!(
            discover_resident_plan(
                &maps,
                &pages,
                1,
                &shader,
                &plan,
                None,
                &[],
                false,
                &mut |_, _, _| {}
            ),
            Err(Error::Memory(_))
        ));
    }

    #[test]
    fn discovery_crosses_a_fetch_call_and_forgets_only_what_the_callee_writes() {
        use opgpu_drawstate::state::Stage;
        // s_swappc_b64 s[6:7], s[4:5]; image_load v[0:3], v[0:1], s[8:15] dmask 0xf;
        // s_endpgm (an Orbis VS calling its fetch shader, S35 ln21).
        let main = Program::build(
            &[0xbe862104, 0xf0000f00, 0x0002_0000, 0xbf810000],
            Kind::Shader,
        )
        .unwrap();
        let plan = crate::shader_analysis::Plan::new(&main);
        assert!(plan.calls);
        let t = [
            0x1000,
            10 << 20,
            63 | 63 << 14,
            0xfac | 8 << 20 | 9 << 28,
            63 << 13,
            0,
            0,
            0,
        ];
        let mut user_data = vec![0; 16];
        user_data[4] = 0x2000;
        user_data[8..16].copy_from_slice(&t);
        let shader = Shader {
            stage: Stage::Vs,
            addr: 0,
            rsrc1: 0,
            rsrc2: 16 << 1,
            user_data,
        };
        // buffer_load_format_xyzw v[4:7], v0, s[0:3] idxen; s_setpc_b64 s[6:7]
        let fetch =
            Program::build(&[0xe00c2000, 0x80000400, 0xbe802006], Kind::Subroutine).unwrap();
        // s_mov_b32 s8, 0; s_setpc_b64 s[6:7]: overwrites T# word 0.
        let clobbering = Program::build(&[0xbe880380, 0xbe802006], Kind::Subroutine).unwrap();
        // image_load in the callee: its site belongs to no discovered program.
        let imaging =
            Program::build(&[0xf0000f00, 0x0002_0000, 0xbe802006], Kind::Subroutine).unwrap();
        assert_eq!(call_clobbers([&fetch]), Some(0));
        assert_eq!(call_clobbers([&clobbering]), Some(1 << 8));
        assert_eq!(call_clobbers([&fetch, &imaging]), None);
        let run = |calls| {
            discover_with_calls::<false>(
                &shader,
                &plan,
                calls,
                &[],
                false,
                &mut |_, _, _| {},
                &mut |_, _| Err(Fault::BadMessage("no memory read".into())),
                None,
                None,
            )
        };
        let bindings = run(call_clobbers([&fetch])).unwrap();
        assert_eq!(bindings[&1].resources[0].words(), &t[..]);
        assert!(matches!(
            run(call_clobbers([&clobbering])),
            Err(Error::Unresolved("skipped_image_resource_unresolved"))
        ));
        assert!(matches!(
            run(None),
            Err(Error::Unresolved("skipped_image_descriptor_call"))
        ));
        // A T# in the saved return pair is never trusted after the call.
        let mut shader = shader;
        shader.user_data[6..8].copy_from_slice(&t[..2]);
        let main = Program::build(
            &[0xbe862104, 0xf0000f00, 0x0001_0000, 0xbf810000],
            Kind::Shader,
        )
        .unwrap();
        let plan = crate::shader_analysis::Plan::new(&main);
        assert!(matches!(
            discover_with_calls::<false>(
                &shader,
                &plan,
                call_clobbers([&fetch]),
                &[],
                false,
                &mut |_, _, _| {},
                &mut |_, _| Err(Fault::BadMessage("no memory read".into())),
                None,
                None,
            ),
            Err(Error::Unresolved("skipped_image_resource_unresolved"))
        ));
    }

    #[test]
    fn scalar_load_proofs_stop_at_calls_and_at_joins_with_a_call_path() {
        use crate::{Map, PageImages, GPU_READ};
        use opgpu_drawstate::state::Stage;
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(
            1,
            Map {
                va: 0x10000,
                size: 4096,
                attr: GPU_READ,
                backing: 1,
                backing_offset: 0,
            },
        )
        .unwrap();
        let mut pages = PageImages::default();
        pages.insert(1, 0, vec![0; 4096]).unwrap();
        let t = [
            0x1000,
            10 << 20,
            63 | 63 << 14,
            0xfac | 8 << 20 | 9 << 28,
            63 << 13,
            0,
            0,
            0,
        ];
        let mut user_data = vec![0; 16];
        user_data[0] = 0x10000;
        user_data[4] = 0x2000;
        user_data[8..16].copy_from_slice(&t);
        let shader = Shader {
            stage: Stage::Vs,
            addr: 0,
            rsrc1: 0,
            rsrc2: 16 << 1,
            user_data,
        };
        let fetch =
            Program::build(&[0xe00c2000, 0x80000400, 0xbe802006], Kind::Subroutine).unwrap();
        // s_load_dword s20, s[0:1], 0, either side of a fetch call. A
        // conditional bypass of the call must not restore proofs at the join.
        for (code, image, expected) in [
            (
                vec![0xc00a0100, 0xc00a0100, 0xf0000f00, 0x00020000, 0xbf810000],
                2,
                vec![0, 1],
            ),
            (
                vec![
                    0xc00a0100, 0xbe862104, 0xc00a0100, 0xf0000f00, 0x00020000, 0xbf810000,
                ],
                3,
                vec![0],
            ),
            (
                vec![0xbe862104, 0xc00a0100, 0xf0000f00, 0x00020000, 0xbf810000],
                2,
                vec![],
            ),
            (
                vec![
                    0xc00a0100, 0xbf840002, 0xbe862104, 0xbf820000, 0xc00a0100, 0xf0000f00,
                    0x00020000, 0xbf810000,
                ],
                5,
                vec![0],
            ),
        ] {
            let program = Program::build(&code, Kind::Shader).unwrap();
            let plan = crate::shader_analysis::Plan::new(&program);
            let mut loads = std::collections::BTreeSet::new();
            let bindings = discover_resident_plan_loads(
                &maps,
                &pages,
                1,
                &shader,
                &plan,
                call_clobbers([&fetch]),
                &[],
                false,
                &mut |_, _, _| {},
                Some(&mut loads),
            )
            .unwrap();
            assert_eq!(bindings[&image].resources[0].words(), &t[..]);
            assert_eq!(loads, expected.into_iter().collect());
            // Combining the APIs must retain W3's pending-memory refusal.
            let mut loads = std::collections::BTreeSet::new();
            assert!(matches!(
                discover_resident_plan_loads(
                    &maps,
                    &pages,
                    1,
                    &shader,
                    &plan,
                    call_clobbers([&fetch]),
                    &[(0x10000, 0x10004)],
                    false,
                    &mut |_, _, _| {},
                    Some(&mut loads),
                ),
                Err(Error::Resident)
            ));
            assert!(loads.is_empty());
        }
    }

    #[test]
    fn scalar_load_audit_never_wraps_and_live_discovery_still_fails_at_first_read() {
        use opgpu_drawstate::state::Stage;
        use opgpu_gcn::cfg::{Kind, Program};
        let p =
            Program::build(&[0xc0c40100, 0xf0000100, 2 << 16, 0xbf810000], Kind::Shader).unwrap();
        let mut shader = Shader {
            stage: Stage::Ps,
            addr: 0,
            rsrc1: 0,
            rsrc2: 16 << 1,
            user_data: vec![0; 16],
        };
        shader.user_data[0] = 0xffff_fffc;
        shader.user_data[1] = u32::MAX;
        let plan = crate::shader_analysis::Plan::new(&p);
        let mut reads = Vec::new();
        let mut seen = Vec::new();
        discover_with_read::<true>(
            &shader,
            &plan,
            &[],
            false,
            &mut |_, _, _| {},
            &mut |at, word| {
                reads.push(at);
                // A wrapped read would return real-looking descriptor words.
                if at < 32 {
                    word.copy_from_slice(&0x1234u32.to_le_bytes());
                    Ok(())
                } else {
                    Err(Fault::BadMessage("unmapped".into()))
                }
            },
            Some(&mut |_, inst, regs| {
                if matches!(inst.body, Body::Mimg { .. }) {
                    seen.push(regs[8..16].to_vec());
                }
            }),
            None,
        )
        .unwrap();
        assert!(reads.is_empty());
        assert_eq!(seen, [vec![None; 8]]);
        let error = discover_with_read::<false>(
            &shader,
            &plan,
            &[],
            false,
            &mut |_, _, _| {},
            &mut |at, _| {
                reads.push(at);
                Err(Fault::BadMessage("first read".into()))
            },
            None,
            None,
        )
        .unwrap_err();
        assert!(
            matches!(error, Error::Memory(Fault::BadMessage(ref reason)) if reason == "first read")
        );
        assert_eq!(reads, [u64::MAX - 3]);
        // A non-overflowing first word can fail too; later words crossing
        // the end must remain unknown while independent instructions continue.
        shader.user_data[0] = 0xffff_fff8;
        reads.clear();
        discover_with_read::<true>(
            &shader,
            &plan,
            &[],
            false,
            &mut |_, _, _| {},
            &mut |at, _| {
                reads.push(at);
                Err(Fault::BadMessage("unmapped".into()))
            },
            None,
            None,
        )
        .unwrap();
        assert_eq!(reads, [u64::MAX - 7]);
    }

    #[test]
    fn resinfo_discovery_never_requires_or_snapshots_a_sampler() {
        let t = [
            0x100,
            35 << 20,
            127 | 63 << 14,
            0xfac | 13 << 20 | 2 << 16 | 1 << 25 | 9 << 28,
            127 << 13,
            0,
            0,
            0,
        ];
        let shader = Shader {
            stage: opgpu_drawstate::state::Stage::Ps,
            addr: 0x400,
            rsrc1: 0x42,
            rsrc2: 8 << 1,
            user_data: t.to_vec(),
        };
        let program = Program::build(&[0xf0380b00, 31 << 21, 0xbf810000], Kind::Shader).unwrap();
        let mut snapshots = Vec::new();
        let bindings = discover_inner(
            &Mappings::default(),
            &crate::PageImages::default(),
            2,
            &shader,
            &program,
            &[],
            &mut |site, t, s| snapshots.push((site, t.to_vec(), s)),
        )
        .unwrap();
        assert_eq!(snapshots, [(0, t.to_vec(), None)]);
        assert!(bindings[&0].samplers.is_empty());
        assert_eq!(bindings[&0].resources[0].words(), t);
    }

    #[test]
    fn admission_observer_keeps_each_raw_resource_sampler_pair_even_on_failure() {
        let t = [
            0x1000,
            10 << 20,
            63 | 63 << 14,
            0xfac | 8 << 20 | 9 << 28,
            63 << 13,
            0,
            0,
            0,
        ];
        let a = [2 | 2 << 3, 0, 0, 0];
        let b = [2 | 2 << 3 | 1 << 9, 0, 3 << 20, 0];
        let mut shader = Shader {
            stage: opgpu_drawstate::state::Stage::Ps,
            addr: 0x400,
            rsrc1: 0x42,
            rsrc2: 16 << 1,
            user_data: t.into_iter().chain(a).chain(b).collect(),
        };
        let program = Program::build(
            &[0xf0800f00, 2 << 21, 0xf0800f00, 3 << 21, 0xbf810000],
            Kind::Shader,
        )
        .unwrap();
        let mut snapshots = Vec::new();
        let result = discover_inner(
            &Mappings::default(),
            &crate::PageImages::default(),
            2,
            &shader,
            &program,
            &[],
            &mut |site, t, s| snapshots.push((site, t.to_vec(), s)),
        );
        assert!(
            matches!(result, Err(Error::Admission(e)) if e.reason() == "sampler mixed anisotropic/isotropic filters")
        );
        assert_eq!(
            snapshots,
            [(0, t.to_vec(), Some(a)), (2, t.to_vec(), Some(b))]
        );
        // A bad T# must retain the S# from that same instruction too.
        // BC1 with NUM_FORMAT USCALED is outside Mesa's BCn translation.
        shader.user_data[1] = 35 << 20 | 4 << 26;
        let mut snapshots = Vec::new();
        assert!(discover_inner(
            &Mappings::default(),
            &crate::PageImages::default(),
            2,
            &shader,
            &program,
            &[],
            &mut |_, t, s| snapshots.push((t.to_vec(), s))
        )
        .is_err());
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].0[1], 35 << 20 | 4 << 26);
        assert_eq!(snapshots[0].1, Some(a));
        // Four-word T# observations retain their actual length. An unknown
        // sampler is reported as unknown, never a stale/zero-filled S#.
        shader.user_data[1] = 10 << 20;
        let program = Program::build(&[0xf0808f00, 4 << 21, 0xbf810000], Kind::Shader).unwrap();
        let mut snapshots = Vec::new();
        assert!(matches!(
            discover_inner(
                &Mappings::default(),
                &crate::PageImages::default(),
                2,
                &shader,
                &program,
                &[],
                &mut |_, t, s| snapshots.push((t.to_vec(), s))
            ),
            Err(Error::Unresolved("skipped_image_sampler_unresolved"))
        ));
        assert_eq!(snapshots, [(t[..4].to_vec(), None)]);
    }
    fn mask_program(words: &[u32]) -> Program {
        let mut words = words.to_vec();
        words.push(0xbf810000);
        Program::build(&words, Kind::Shader).unwrap()
    }

    /// Chapter 09 amendment 2026-12-09 (S35 ln30, `s35-loops.md`): a counted
    /// uniform loop with a saveexec arm and an image sample (the GGX prefilter
    /// shape) is walked to a fixpoint; any other back edge keeps the refusal.
    /// Authored with LLVM `llvm-mc -mcpu=gfx701`.
    #[test]
    fn counted_loops_reach_a_mask_fixpoint_and_other_loops_refuse() {
        let looped = |cmp: u32| {
            mask_program(&[
                0xbe8e0380, // s_mov_b32 s14, 0
                cmp,        // HEAD: s_cmp_lt_i32 s14, 4 (or s15)
                0xbf840008, // s_cbranch_scc0 EXIT
                0x7d840080, // v_cmp_eq_u32 vcc, 0, v0
                0xbeb4246a, // s_and_saveexec_b64 s[52:53], vcc
                0xbf880002, // s_cbranch_execz SKIP
                0xf0800f00, 0x00400400, // image_sample v[4:7], v[0:1], s[0:7], s[8:11]
                0xbefe0434, // SKIP: s_mov_b64 exec, s[52:53]
                0x810e810e, // s_add_i32 s14, s14, 1
                0xbf82fff6, // s_branch HEAD
            ])
        };
        assert_eq!(validate_masks(&looped(0xbf04840e)), Ok(()));
        let why = validate_masks_detail(&looped(0xbf040f0e)).unwrap_err();
        assert_eq!(
            (why.reason, why.instruction, why.rule),
            ("skipped_graphics_loop", 10, "back edge")
        );
        // Without the restore, EXEC narrows on every iteration: the header
        // joins the launch EXEC with the narrowed one, and the arm's saveexec
        // still sees a bounded predicate.
        let narrowing = mask_program(&[
            0xbe8e0380, 0xbf04840e, 0xbf840006, 0x7d840080, 0xbeb4246a, 0xf0800f00, 0x00400400,
            0x810e810e, 0xbf82fff8,
        ]);
        assert_eq!(validate_masks(&narrowing), Ok(()));
        // The pass bound: every loop needs a second pass to see its header
        // unchanged, so one pass is the named non-convergence refusal.
        let one_pass = validate_masks_within(&looped(0xbf04840e), MaskPatterns::initial(), 1);
        assert_eq!(
            one_pass.map_err(|why| (why.reason, why.rule)),
            Err((
                "skipped_graphics_loop",
                "EXEC mask facts of a loop do not converge"
            ))
        );
        assert_eq!(
            validate_masks_within(&looped(0xbf04840e), MaskPatterns::initial(), 2),
            Ok(())
        );
    }

    /// The counted EXEC exit of the ln30 NOR loop tails (chapter 09 amendment
    /// 2026-12-10): `s_cselect_b64 vcc, exec, 0; s_orn2_b64 vcc, vcc, exec`
    /// is all ones or the complement of EXEC, so `s_and_b64 exec, exec, vcc`
    /// keeps EXEC or empties it. With EXEC written between the select and
    /// the `s_orn2_b64`, the complement is of another EXEC and refuses.
    /// Authored with LLVM `llvm-mc -mcpu=gfx701`.
    #[test]
    fn counted_exec_exit_chain_is_an_admitted_mask_pattern() {
        let nor = [
            0xbeb60380, // s_mov_b32 s54, 0
            0xbeba047e, // s_mov_b64 s[58:59], exec
            0xbf049036, // H: s_cmp_lt_i32 s54, 16
            0x85ea807e, // s_cselect_b64 vcc, exec, 0
            0x8bea7e6a, // s_orn2_b64 vcc, vcc, exec
            0x7e020280, // v_mov_b32 v1, 0
            0x87ba6a3a, // s_and_b64 s[58:59], s[58:59], vcc
            0x87fe6a7e, // s_and_b64 exec, exec, vcc
            0xbf880007, // s_cbranch_execz EXIT
            0x06000300, // v_add_f32 v0, v0, v1
            0x81368436, // s_add_i32 s54, s54, 4
            0xbefe043a, // s_mov_b64 exec, s[58:59]
            0x7dac0682, // v_cmpx_ge_u32 vcc, 2, v3
            0xbf860002, // s_cbranch_vccz EXIT
            0x7e060280, // v_mov_b32 v3, 0
            0xbf82fff2, // s_branch H
        ];
        assert_eq!(validate_masks(&mask_program(&nor)), Ok(()));
        let exec_between = [
            0xbeb60380, 0xbeba047e, 0xbf049036, 0x85ea807e, 0xbefe043a, 0x8bea7e6a, 0x87fe6a7e,
            0xbf880007, 0x06000300, 0x81368436, 0xbefe043a, 0x7dac0682, 0xbf860002, 0x7e060280,
            0xbf82fff3,
        ];
        let why = validate_masks_detail(&mask_program(&exec_between)).unwrap_err();
        assert_eq!(
            (why.instruction, why.rule),
            (
                5,
                "instruction is not an admitted use of EXEC-derived state"
            )
        );
    }

    #[test]
    fn coverage_review4_wide_vector_reads_refuse_at_the_first_unlisted_use() {
        let shift = [0xd2c40004, 16 | (191 << 9)]; // v_lshr_b64 v[4:5],s[16:17],63
        let p = mask_program(&[0xbe90087e, shift[0], shift[1], 0x7e080d04]);
        let why = validate_masks_detail(&p).unwrap_err();
        assert_eq!(
            (why.reason, why.instruction),
            ("skipped_image_exec_coverage", 0)
        );
        // An allowed save must not make the vector read safe. Check each
        // surviving half separately as well as an intact pair.
        for overwrite in [None, Some(0xbe900380), Some(0xbe910380)] {
            let mut words = vec![0xbe90047e];
            words.extend(overwrite);
            let at = words.len();
            words.extend(shift);
            let why = validate_masks_detail(&mask_program(&words)).unwrap_err();
            assert_eq!(
                (why.reason, why.instruction),
                ("skipped_image_exec_coverage", at)
            );
        }
        // Numeric reads at every explicit VOP3 source position and width.
        use opgpu_gcn::decode::{Format, Instruction};
        for (op, count) in [(354, 2), (332, 3), (374, 3), (33, 2)] {
            for k in 0..count {
                let mut src = [Operand::Vgpr(0); 3];
                src[k] = Operand::Sgpr(16);
                let i = Instruction {
                    format: Format::Vop3,
                    op,
                    dwords: 2,
                    body: Body::Vop3 {
                        vdst: Operand::Vgpr(4),
                        sdst: None,
                        src,
                        abs: 0,
                        neg: 0,
                        clamp: false,
                        omod: 0,
                    },
                };
                let mut state = MaskPatterns::initial();
                state
                    .admit(&opgpu_gcn::decode::decode(&[0xbe90047e]).unwrap())
                    .unwrap();
                assert!(state.admit(&i).is_err(), "{} src{k}", i.name());
            }
        }
    }

    #[test]
    fn coverage_calls_refuse_with_live_exec_derived_scalar_state() {
        for (words, at) in [
            (vec![0xbeea087e, 0xbe942102], 0), // review: NOT vcc,exec; call
            (vec![0xbe90047e, 0xbe942102], 1), // allowed save; call
            // Only SCC retains launch provenance at this call.
            (vec![0x87907e7e, 0xbe900480, 0xbefe0480, 0xbe942102], 3),
            // Only VCC retains launch provenance at this call.
            (vec![0xbeea047e, 0xbefe0480, 0xbe942102], 2),
        ] {
            let why = validate_masks_detail(&mask_program(&words)).unwrap_err();
            assert_eq!(
                (why.reason, why.instruction),
                ("skipped_image_exec_coverage", at)
            );
            if at != 0 {
                assert_eq!(why.rule, "call with EXEC-derived scalar state live");
            }
        }
        // This image-free callee has no local EXEC read to trigger the gate;
        // its numeric SCC read is safe only because of the caller-side rule.
        let sub = Program::build(&[0xbe9003fd, 0x7e080c10, 0xbe802014], Kind::Subroutine).unwrap();
        assert_eq!(crate::draw::DrawEngine::program_refusal(&sub), None);
        assert_eq!(coverage_callee_refusal(&sub), None);
    }

    /// S35 VS images after the fetch call: launch EXEC alone is closed to the
    /// callee, so the call is admitted. What the callee may write is unknown
    /// afterwards, including a constant mask the caller had proved.
    #[test]
    fn coverage_call_with_only_launch_exec_live_admits_and_forgets_scalar_facts() {
        assert_eq!(validate_masks(&mask_program(&[0xbe942102])), Ok(()));
        // s_swappc_b64 s[6:7],s[4:5]; v_mov_b32 v12,0; v_mov_b32 v13,0;
        // image_load v[8:11],v[12:13],s[8:15]: the instancing VS shape.
        let vs = [0xbe862104, 0x7e180280, 0x7e1a0280, 0xf0000f00, 0x0002080c];
        assert_eq!(validate_masks(&mask_program(&vs)), Ok(()));
        // s_mov_b64 s[16:17],-1; [call;] s_and_b64 exec,exec,s[16:17]
        let and = 0x87fe107e;
        let i = opgpu_gcn::decode::decode(&[and]).unwrap();
        assert_eq!(i.name(), "s_and_b64");
        assert_eq!(validate_masks(&mask_program(&[0xbe9004c1, and])), Ok(()));
        // The original mask tags end at the call, and so do the coverage facts.
        let why = validate_masks_detail(&mask_program(&[0xbe9004c1, 0xbe942102, and])).unwrap_err();
        assert_eq!(
            (why.reason, why.instruction),
            ("skipped_image_exec_mask", 2)
        );
        let mut state = MaskPatterns::initial();
        for word in [0xbe9004c1, 0xbe942102] {
            state
                .admit(&opgpu_gcn::decode::decode(&[word]).unwrap())
                .unwrap();
        }
        assert!(state.read(Operand::Sgpr(16)).unsupported());
        assert!(!state.read(Operand::Sgpr(16)).exec_derived());
        assert_eq!(
            state.admit(&i),
            Err("instruction is not an admitted use of EXEC-derived state")
        );
        // A constant SCC/VCC before the call is no longer known after it.
        let why = validate_masks_detail(&mask_program(&[
            0xbeea0480, // s_mov_b64 vcc,0
            0xbe942102, // call
            0xbf870001, // s_cbranch_vccz +1 (independent: admitted)
            0xbefe046a, // s_mov_b64 exec,vcc: unknown data is not a mask
        ]))
        .unwrap_err();
        assert_eq!(why.instruction, 3);
        // Indirect transfers keep their refusal.
        let p = Program::build(&[0xbe802006], Kind::Subroutine).unwrap();
        let mut state = MaskPatterns::initial();
        assert_eq!(
            state.admit(&p.insts[0].1),
            Err("indirect transfer in image program has no coverage contract")
        );
    }

    #[test]
    fn coverage_callee_contract_admits_fetch_shaders_and_refuses_exec_and_lane_masks() {
        let decode = |w: &[u32]| opgpu_gcn::decode::decode(w).unwrap().name();
        assert_eq!(decode(&[0x7d840080]), "v_cmp_eq_u32");
        assert_eq!(decode(&[0x4a000080]), "v_add_i32");
        assert_eq!(decode(&[0xd24a6a00, 0x20080]), "v_add_i32");
        assert_eq!(decode(&[0x00020480]), "v_cndmask_b32");
        assert_eq!(decode(&[0xbe802e01]), "s_movrels_b32");
        // buffer_load_format_xyzw x2, s_waitcnt, s_setpc_b64 s[6:7]
        let fetch = [
            0xe00c2000, 0x80000400, 0xe00c2010, 0x80000800, 0xbf8c0f70, 0xbe802006,
        ];
        let sub = |prefix: &[u32]| {
            let words: Vec<u32> = prefix.iter().chain(&fetch).copied().collect();
            coverage_callee_refusal(&Program::build(&words, Kind::Subroutine).unwrap())
                .map(|why| (why.reason, why.instruction, why.rule))
        };
        assert_eq!(sub(&[]), None);
        // s_load_dwordx4 s[8:11],s[2:3],0; s_mov_b32 s16,scc; s_mov_b32 m0,s16
        assert_eq!(sub(&[0xc0840300, 0xbe9003fd, 0xbefc0310]), None);
        // Fetch base offsets: v_add_i32 v0,vcc,0,v0 (VOP2) and its VOP3b form
        // with sdst=vcc, also twice (vertex and instance offsets).
        assert_eq!(sub(&[0x4a000080]), None);
        assert_eq!(sub(&[0xd24a6a00, 0x20080]), None);
        assert_eq!(sub(&[0x4a000080, 0x4a000080]), None);
        // A carry overwritten by independent scalar data is no longer a carry.
        assert_eq!(sub(&[0x4a000080, 0xbeea0480, 0xbe90046a]), None);
        let lane_mask = "subroutine of an image program writes a per-lane mask to scalar state";
        let exec = "subroutine of an image program observes or writes EXEC";
        let reads_carry = "subroutine of an image program reads its VCC carry";
        for (prefix, at, rule) in [
            (vec![0x7d840080], 0, lane_mask), // v_cmp_eq_u32 vcc,0,v0
            (vec![0xd1840010, 0x00020080], 0, lane_mask), // v_cmp_eq_u32 s[16:17],0,v0
            (vec![0xd24a1000, 0x20080], 0, lane_mask), // v_add_i32 v0,s[16:17],0,v0
            (vec![0x4a000080, 0x00020480], 1, reads_carry), // carry; v_cndmask_b32 v1,0,v2,vcc
            (vec![0x4a000080, 0xbe90046a], 1, reads_carry), // carry; s_mov_b64 s[16:17],vcc
            (vec![0xbe90047e], 0, exec),      // s_mov_b64 s[16:17],exec
            (vec![0xbe90246a], 0, exec),      // s_and_saveexec_b64 s[16:17],vcc
            (vec![0xc0407f00], 0, exec),      // s_load_dwordx2 s[0:1],s[126:127],0
            (vec![0xc0be0300], 0, exec),      // s_load_dwordx4 m0..exec_hi,s[2:3],0
            (vec![0xe00c2000, 0x801f0400], 0, exec), // buffer_load_format, s[124:127]
            (vec![0xbe802e01], 0, exec),      // s_movrels_b32 s0,s1
            (vec![0xc200047e], 0, exec),      // s_buffer_load_dword s0,s[4:7],exec_lo
            (vec![0xc000027e], 0, exec),      // s_load_dword s0,s[2:3],exec_lo
            (
                vec![0xf0000f00, 0x00020000], // image_load
                0,
                "image instruction in a subroutine of an image program",
            ),
        ] {
            assert_eq!(
                sub(&prefix),
                Some(("skipped_image_exec_coverage", at, rule)),
                "{prefix:x?}"
            );
        }
        // carry; s_cbranch_vccz +0: a branch on the carry.
        assert_eq!(
            sub(&[0x4a000080, 0xbf870000]),
            Some((
                "skipped_image_exec_coverage",
                1,
                "subroutine of an image program branches on its VCC carry"
            ))
        );
    }

    /// After every call VCC may hold the callee's carry: it stays derived, so a
    /// second call or a numeric use with it live refuses; an overwrite clears it.
    #[test]
    fn coverage_vcc_after_a_call_is_a_possible_carry() {
        let call = 0xbe942102;
        assert_eq!(validate_masks(&mask_program(&[call])), Ok(()));
        for (words, at) in [
            (vec![call, call], 1),
            (vec![call, 0xbe90046a], 1), // s_mov_b64 s[16:17],vcc
            (vec![call, 0x00020480], 1), // v_cndmask_b32 v1,0,v2,vcc
        ] {
            let why = validate_masks_detail(&mask_program(&words)).unwrap_err();
            assert_eq!(
                (why.reason, why.instruction),
                ("skipped_image_exec_coverage", at),
                "{words:x?}"
            );
        }
        let why = validate_masks_detail(&mask_program(&[call, call])).unwrap_err();
        assert_eq!(why.rule, "call with EXEC-derived scalar state live");
        // s_mov_b64 vcc,0 between the calls; a VCC branch after the call.
        assert_eq!(
            validate_masks(&mask_program(&[call, 0xbeea0480, call])),
            Ok(())
        );
        assert_eq!(validate_masks(&mask_program(&[call, 0xbf870000])), Ok(()));
    }

    #[test]
    fn coverage_review4_same_half_xor_has_a_constant_result_and_scc() {
        for source in [16, 17] {
            let xor = 0x89120000 | (source << 8) | source;
            let p = mask_program(&[0xbe90047e, xor, 0xbf850002, 0xf800180f, 0x07060504]);
            assert_eq!(validate_masks(&p), Ok(()));
            let mut state = MaskPatterns::initial();
            for (_, i) in &p.insts[..2] {
                state.admit(i).unwrap();
            }
            assert!(!state.depends(Operand::Sgpr(18), 1));
            assert!(!state.scc.exec_derived());
            assert_eq!(
                state.scc.members(),
                &[CoverageFact::known(CoverageValue::Const(0))]
            );
        }
        let different = mask_program(&[0xbe90047e, 0x89121110]);
        assert_eq!(
            validate_masks(&different),
            Err("skipped_image_exec_coverage")
        );
    }

    #[test]
    fn coverage_allowlist_rejects_dead_arithmetic_memory_and_special_destinations() {
        for (words, at) in [
            (vec![0xbe90047e, 0x80128010], 1), // s_add_u32 s18,s16,0 (dead)
            (vec![0xbe90047e, 0xbe920310], 1), // numeric copy (dead)
            (vec![0xbe90047e, 0xc0091100], 1), // s_load_dword s18,s[16:17],0
            (vec![0xbe90047e, 0xe0700000, 16 << 24], 1), // store with derived soffset
            (vec![0xbefc047e], 0),             // saved EXEC cannot configure M0
            (vec![0xbee8047e], 0),             // or flat_scratch
            // A saved EXEC is not a cndmask predicate once WQM widened EXEC.
            (vec![0xbeea047e, 0xbefe0a7e, 0x00020100], 2),
        ] {
            let why = validate_masks_detail(&mask_program(&words)).unwrap_err();
            assert_eq!(
                (why.reason, why.instruction),
                ("skipped_image_exec_coverage", at),
                "{words:x?}"
            );
        }
    }

    /// `s_cselect_b64 d, a, b` under an EXEC-independent SCC is the join of
    /// two copies (S35 exec reads): the LN26 uniform-condition lane mask.
    #[test]
    fn coverage_cselect_joins_whole_masks_under_independent_scc() {
        let cmp = 0xbf078008; // s_cmp_lg_u32 s8, 0
        let select = 0x858a807e; // s_cselect_b64 s[10:11], exec, 0
        let and = 0x87ea0a7e; // s_and_b64 vcc, exec, s[10:11]
        let vccz = 0xbf860001; // s_cbranch_vccz +1
        let mul = 0x100808f0; // v_mul_f32 v4, 0.5, v4
        let restore = 0xbefe040a; // s_mov_b64 exec, s[10:11]
        for words in [
            &[cmp, select, and, vccz, mul][..],
            &[cmp, select, 0xbeea040a, vccz, mul],
            // {EXEC, 0} as EXEC: the selected arm runs, or none does.
            &[cmp, select, restore, 0xbf880001, mul],
            // A per-lane read of {EXEC, 0} while EXEC stays within the launch
            // EXEC (S35 vcc-uniform launch-EXEC selects).
            &[cmp, select, 0xd2000004, 0x002a0b04],
        ] {
            assert_eq!(validate_masks(&mask_program(words)), Ok(()), "{words:x?}");
        }
        for (words, at, rule) in [
            // SCC computed from EXEC: host and guest may select differently.
            (
                &[0x878cc17e, select, and, vccz, mul][..],
                1,
                "instruction is not an admitted use of EXEC-derived state",
            ),
            // A user SGPR pair is not a mask.
            (&[cmp, 0x85ea087e], 1, "unsupported EXEC mask operand"),
            // A numeric use of the selected mask.
            (
                &[cmp, select, 0xbe8a100a],
                2,
                "instruction is not an admitted use of EXEC-derived state",
            ),
        ] {
            let why = validate_masks_detail(&mask_program(words)).unwrap_err();
            assert_eq!((why.instruction, why.rule), (at, rule), "{words:x?}");
        }
    }

    /// Buffer-only programs: EXEC may only shrink within the launch EXEC.
    #[test]
    fn live_lane_masks_keep_exec_within_the_launch_exec() {
        let restore_if_else = [
            0xbe98047e, // s_mov_b64 s[24:25], exec
            0x7c080880, // v_cmp_gt_f32 vcc, 0, v4
            0xbeea246a, // s_and_saveexec_b64 vcc, vcc
            0x8afe7e6a, // s_andn2_b64 exec, vcc, exec
            0xbefe0480, // s_mov_b64 exec, 0
            0xbefe0418, // s_mov_b64 exec, s[24:25]
        ];
        assert_eq!(
            validate_live_lane_masks(&mask_program(&restore_if_else)),
            Ok(())
        );
        for words in [&[0x88fec17e][..], &[0xbefe04c1], &[0xbe8c25c1]] {
            // s_or_b64 exec,exec,-1; s_mov_b64 exec,-1; s_or_saveexec_b64 s[12:13],-1
            let why = validate_live_lane_masks(&mask_program(words)).unwrap_err();
            assert_eq!(
                (why.instruction, why.rule),
                (0, "EXEC write may hold lanes outside the launch EXEC"),
                "{words:x?}"
            );
        }
    }

    /// S35 vcc-uniform: the launch EXEC read as a per-lane select mask is exact
    /// while EXEC stays within the launch EXEC (LN cube-face selects); once WQM or
    /// an all-ones write widens EXEC, it is refused at the read.
    #[test]
    fn coverage_launch_exec_selects_while_exec_stays_within_the_launch() {
        let decode = |w: &[u32]| opgpu_gcn::decode::decode(w).unwrap().name();
        let save = 0xbe90047e; // s_mov_b64 s[16:17], exec
        let select = [0xd2000001, 0x0042_0500]; // v_cndmask_b32_e64 v1, v0, v2, s[16:17]
        let select_vcc = 0x00020100; // v_cndmask_b32 v1, v0, v0, vcc
        let cmp = 0x7d840080; // v_cmp_eq_u32 vcc, 0, v0
        let narrow = 0xbe92246a; // s_and_saveexec_b64 s[18:19], vcc
        let restore = 0xbefe0412; // s_mov_b64 exec, s[18:19]
        assert_eq!(decode(&select), "v_cndmask_b32");
        assert_eq!(decode(&[narrow]), "s_and_saveexec_b64");
        for words in [
            vec![save, select[0], select[1]],
            vec![0xbeea047e, select_vcc], // s_mov_b64 vcc, exec
            vec![cmp, save, narrow, select[0], select[1], restore],
        ] {
            assert_eq!(validate_masks(&mask_program(&words)), Ok(()), "{words:x?}");
        }
        for (words, at) in [
            (vec![save, 0xbefe0a7e, select[0], select[1]], 2), // s_wqm_b64 exec, exec
            (vec![save, 0xbefe04c1, select[0], select[1]], 2), // s_mov_b64 exec, -1
        ] {
            let why = validate_masks_detail(&mask_program(&words)).unwrap_err();
            assert_eq!(
                (why.reason, why.instruction, why.rule),
                (
                    "skipped_image_exec_coverage",
                    at,
                    "instruction is not an admitted use of EXEC-derived state"
                ),
                "{words:x?}"
            );
        }
    }

    /// S35 ln30 (`docs/research/s35-io-loops.md`): the UE4 PS4 compiler's
    /// else-arm and NOR/NAND predicates. A complement is admitted only into
    /// an AND with a bounded mask; every other use refuses at that use.
    #[test]
    fn coverage_complemented_predicates_are_bounded_only_by_an_and() {
        let decode = |w: &[u32]| opgpu_gcn::decode::decode(w).unwrap().name();
        let cmp = 0x7d840080; // v_cmp_eq_u32 vcc, 0, v0
        let cmp12 = [0xd184000c, 0x00020280]; // v_cmp_eq_u32_e64 s[12:13], 0, v1
        let cmp34 = [0xd1840022, 0x00020080]; // v_cmp_eq_u32_e64 s[34:35], 0, v0
        let nor = 0x8dea0c6a; // s_nor_b64 vcc, vcc, s[12:13]
        let nand = 0x8cea0c6a; // s_nand_b64 vcc, vcc, s[12:13]
        let xnor = 0x8eea0c6a; // s_xnor_b64 vcc, vcc, s[12:13]
        let not = 0xbeea0822; // s_not_b64 vcc, s[34:35]
        let saveexec = 0xbeb4246a; // s_and_saveexec_b64 s[52:53], vcc
        let restore = 0xbefe0434; // s_mov_b64 exec, s[52:53]
        let and_exec = 0x87ea6a7e; // s_and_b64 vcc, exec, vcc
        let copy = 0xbe90046a; // s_mov_b64 s[16:17], vcc
        let not_vcc = 0xbeea086a; // s_not_b64 vcc, vcc
        let wqm_exec = 0xbefe0a7e; // s_wqm_b64 exec, exec
        let and_vcc_exec = 0x87ea7e6a; // s_and_b64 vcc, vcc, exec
        let skip = 0xbf880000; // s_cbranch_execz +0
        for (w, name) in [
            (nor, "s_nor_b64"),
            (nand, "s_nand_b64"),
            (xnor, "s_xnor_b64"),
            (not, "s_not_b64"),
            (saveexec, "s_and_saveexec_b64"),
            (and_exec, "s_and_b64"),
        ] {
            assert_eq!(decode(&[w]), name);
        }
        assert_eq!(decode(&cmp12), "v_cmp_eq_u32");
        let pair = [cmp, cmp12[0], cmp12[1]];
        for words in [
            [&pair[..], &[nor, saveexec, skip, restore]].concat(),
            [&pair[..], &[nand, saveexec, skip, restore]].concat(),
            [&pair[..], &[xnor, saveexec, skip, restore]].concat(),
            vec![cmp34[0], cmp34[1], not, saveexec, skip, restore],
            // A copy keeps the complement; the AND bounds it.
            vec![cmp34[0], cmp34[1], not, copy, 0xbeb42410, skip, restore],
            // `s_and_b64 vcc, exec, !P` is a bounded predicate again.
            vec![cmp34[0], cmp34[1], not, and_exec, 0xbf860000],
            // `exec & !!P` (s_andn2_b64 vcc, exec, vcc) is `exec & P`.
            vec![cmp34[0], cmp34[1], not, 0x8aea6a7e, saveexec, skip, restore],
            // P computed under the WQM EXEC, complemented and ANDed into the
            // same WQM EXEC: the bound of the AND is the bound of P.
            vec![wqm_exec, cmp, not_vcc, saveexec, skip, restore],
        ] {
            assert_eq!(validate_masks(&mask_program(&words)), Ok(()), "{words:x?}");
        }
        let not_p = [cmp34[0], cmp34[1], not];
        let branch = "EXEC-derived branch has unrepresentable coverage";
        let use_ = "instruction is not an admitted use of EXEC-derived state";
        for (words, at, rule) in [
            // The complement's own SCC and VCC see lanes outside EXEC.
            ([&pair[..], &[nor, 0xbf840000]].concat(), 4, branch), // s_cbranch_scc0
            ([&not_p[..], &[0xbf860000]].concat(), 3, branch),     // s_cbranch_vccz
            ([&not_p[..], &[0xbf870000]].concat(), 3, branch),     // s_cbranch_vccnz
            // EXEC itself must stay bounded.
            (
                [&not_p[..], &[0xbefe046a]].concat(), // s_mov_b64 exec, vcc
                3,
                "EXEC write of a complemented predicate not bounded by an AND",
            ),
            (
                [&not_p[..], &[0xbeb4256a]].concat(), // s_or_saveexec_b64 s[52:53], vcc
                3,
                "EXEC write of a complemented predicate not bounded by an AND",
            ),
            (
                // The all-ones constant does not bound an AND.
                [&not_p[..], &[0x87eac16a, 0xbefe046a]].concat(), // s_and_b64 vcc, vcc, -1
                4,
                "EXEC write of a complemented predicate not bounded by an AND",
            ),
            // No per-lane read, WQM or numeric read of a complement.
            ([&not_p[..], &[0x00020100]].concat(), 3, use_), // v_cndmask_b32 v1, v0, v0, vcc
            ([&not_p[..], &[0xbeea0a6a]].concat(), 3, use_), // s_wqm_b64 vcc, vcc
            ([&not_p[..], &[0xbe90036a]].concat(), 3, use_), // s_mov_b32 s16, vcc_lo
            // A copy keeps the mark.
            (
                [&not_p[..], &[copy, 0xbefe0410]].concat(), // s_mov_b64 exec, s[16:17]
                4,
                "EXEC write of a complemented predicate not bounded by an AND",
            ),
            // `!P & !exec` (s_andn2_b64 vcc, vcc, exec) is `!(P | exec)`.
            ([&not_p[..], &[0x8aea7e6a, 0xbf860000]].concat(), 4, branch),
            (
                [&not_p[..], &[0x8aea7e6a, 0xbefe046a]].concat(),
                4,
                "EXEC write of a complemented predicate not bounded by an AND",
            ),
            // Review 1 (A, C, D): P under the exact launch EXEC is 0 on the
            // guest's helper lanes, so `!P & WQM(exec)` enables every guest
            // helper, while a host helper computes the real `P`. It has the
            // `andn2(wqm, P)` bound: none.
            (
                vec![cmp, not_vcc, wqm_exec, saveexec, skip, restore],
                3,
                "saveexec operands have no admitted coverage pattern",
            ),
            (
                vec![cmp, not_vcc, wqm_exec, and_vcc_exec, 0x00020100],
                3,
                use_,
            ),
            (
                vec![cmp, not_vcc, wqm_exec, and_vcc_exec, 0xbefe046a],
                3,
                use_,
            ),
            // NOT of EXEC is the dead-lane set, not a predicate.
            (vec![0xbeea087e, 0xbeb4246a], 0, use_), // s_not_b64 vcc, exec
        ] {
            let why = validate_masks_detail(&mask_program(&words)).unwrap_err();
            assert_eq!(
                (why.reason, why.instruction, why.rule),
                ("skipped_image_exec_coverage", at, rule),
                "{words:x?}"
            );
        }
    }

    #[test]
    fn coverage_review3_scc_copy_refuses() {
        let unsafe_code = mask_program(&[
            0xbeea087e, // s_not_b64 vcc,exec
            0xbe9003fd, // s_mov_b32 s16,scc
            0xbf068010, // s_cmp_eq_u32 s16,0
            0xbf850002, // s_cbranch_scc1 EXIT
            0xf800180f, 0x07060504,
        ]);
        assert_eq!(
            validate_masks(&unsafe_code),
            Err("skipped_image_exec_coverage")
        );
    }

    #[test]
    fn coverage_review3_annihilated_half_read_validates() {
        let safe_code = mask_program(&[
            0xbe90047e, // s_mov_b64 s[16:17],exec
            0x87128011, // s_and_b32 s18,s17,0
            0xf800180f, 0x07060504,
        ]);
        assert_eq!(validate_masks(&safe_code), Ok(()));
    }

    #[test]
    fn coverage_salu_audit_preserves_each_explicit_operand_provenance() {
        use opgpu_gcn::decode::{Format, Instruction};
        let aliases = [
            Operand::Sgpr(16),
            Operand::Sgpr(17),
            Operand::VccLo,
            Operand::VccHi,
            Operand::M0,
            Operand::ExecLo,
            Operand::ExecHi,
            Operand::Scc,
            Operand::Vccz,
            Operand::Execz,
        ];
        for format in [Format::Sop1, Format::Sop2, Format::Sopk, Format::Sopc] {
            for &(op, name) in format.table() {
                // No data input: immediates, PC and MODE reads. The CFG
                // separately handles indirect PC transfers and fork/join.
                if matches!(
                    name,
                    "s_movk_i32" | "s_getreg_b32" | "s_setreg_imm32_b32" | "s_getpc_b64"
                ) {
                    continue;
                }
                for source in 0..if matches!(format, Format::Sop2 | Format::Sopc) {
                    2
                } else {
                    1
                } {
                    for alias in aliases {
                        let (a, b) = if source == 0 {
                            (alias, Operand::Sgpr(24))
                        } else {
                            (Operand::Sgpr(24), alias)
                        };
                        let body = match format {
                            Format::Sop1 => Body::Sop1 {
                                sdst: Operand::Sgpr(32),
                                ssrc0: a,
                            },
                            Format::Sop2 => Body::Sop2 {
                                sdst: Operand::Sgpr(32),
                                ssrc0: a,
                                ssrc1: b,
                            },
                            Format::Sopc => Body::Sopc { ssrc0: a, ssrc1: b },
                            // SOPK reads its destination rather than a source
                            // field; use each alias there to audit that read.
                            Format::Sopk => Body::Sopk {
                                sdst: a,
                                simm16: 7,
                                imm32: None,
                            },
                            _ => unreachable!(),
                        };
                        let i = Instruction {
                            format,
                            op,
                            body,
                            dwords: 1,
                        };
                        let mut state = MaskPatterns {
                            pairs: [CoverageSet::UNKNOWN; 128],
                            derived_halves: 0,
                            scc: CoverageSet::UNKNOWN,
                            live_lanes_only: false,
                            exec_select: None,
                        };
                        match alias {
                            Operand::Scc => state.scc = CoverageSet::unknown(true),
                            _ => {
                                let alias = match alias {
                                    Operand::Vccz => Operand::VccLo,
                                    Operand::Execz => Operand::ExecLo,
                                    a => a,
                                };
                                let n = MaskPatterns::pair(alias).unwrap();
                                state.derived_halves |= MaskPatterns::pair_bits(n);
                                state.pairs[n] = CoverageSet::unknown(true);
                            }
                        }
                        assert!(
                            state.admit(&i).is_err(),
                            "unlisted {name} src{source}={alias:?} must refuse immediately"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn coverage_salu_audit_implicit_scc_m0_and_old_destination_reads() {
        use opgpu_gcn::decode::decode;
        for word in [
            0xbe900580, // s_cmov_b32 s16,0
            0xbe900680, // s_cmov_b64 s[16:17],0
            0xb1100007, // s_cmovk_i32 s16,7
            0x85108180, // s_cselect_b32 s16,0,1
            0x85908180, // s_cselect_b64 s[16:17],0,1
            0x82108180, // s_addc_u32 s16,0,1
            0x82908180, // s_subb_u32 s16,0,1
        ] {
            let i = decode(&[word]).unwrap();
            let mut state = MaskPatterns::initial();
            state.scc = CoverageSet::unknown(true);
            assert!(state.admit(&i).is_err(), "{}", i.name());
        }
        for op in [46, 47, 48, 49] {
            let i = decode(&[0xbe900010 | (op << 8)]).unwrap();
            for input in [Operand::M0, Operand::Sgpr(80)] {
                let mut state = MaskPatterns::initial();
                state.derived_halves |= MaskPatterns::reg_bits(input, 1);
                assert!(state.admit(&i).is_err(), "{} {input:?}", i.name());
            }
        }
        for word in [0xbe901b80, 0xbe901c80, 0xbe900580, 0xbe900680, 0xb1100007] {
            let i = decode(&[word]).unwrap();
            let mut state = MaskPatterns::initial();
            state.derived_halves |= 3 << 16;
            assert!(state.admit(&i).is_err(), "{}", i.name());
        }
        // A mask-test SCC may be safe to branch on while its numeric copy,
        // or a value selected by it, has no exact coverage interpretation.
        for fact in [
            CoverageSet::known(CoverageValue::Exec0),
            CoverageSet::unknown(true),
        ] {
            let mut state = MaskPatterns::initial();
            state.scc = fact;
            assert!(state.read(Operand::Scc).unsupported_branch());
        }
    }

    #[test]
    fn coverage_half_read_folding_and_dead_temporaries_are_operation_specific() {
        // All of these 32-bit bitwise operations have constant results despite
        // reading a tainted high half. Their SCC branches are uniform too.
        for (op, immediate) in [
            (14, 128),
            (16, 193),
            (20, 193),
            (22, 128),
            (24, 128),
            (26, 193),
        ] {
            let word = 0x80000000 | (op << 23) | (18 << 16) | (immediate << 8) | 17;
            assert_eq!(
                validate_masks(&mask_program(&[0xbe90047e, word, 0xbf850000])),
                Ok(())
            );
        }
        // Dead numeric copies are outside the allow-list too.
        for code in [
            vec![0xbe90047e, 0xbe920311], // dead half copy
            vec![0xbeea087e, 0xbe9003fd], // dead SCC copy
            vec![0xbeea087e, 0xbe9003fd, 0xbe900380, 0xbf068010, 0xbf850000], // overwrite
        ] {
            assert_eq!(
                validate_masks(&mask_program(&code)),
                Err("skipped_image_exec_coverage")
            );
        }
        // A 32-bit inline float is its f32 encoding, not the low word of
        // its f64 encoding (which would incorrectly fold these ANDs to zero).
        for inline in 240..=247 {
            let and = 0x87110000 | (inline << 8) | 16;
            assert_eq!(
                validate_masks(&mask_program(&[0xbe90047e, and, 0xbf850000])),
                Err("skipped_image_exec_coverage")
            );
        }
        // SETVSKIP and MULK preserve SCC in the interpreter and lowering,
        // even though scalar_writes conservatively lists them as may-writes.
        for word in [0xbf108080, 0xb8100007] {
            assert_eq!(
                validate_masks(&mask_program(&[0xbeea087e, word, 0xbf850000])),
                Err("skipped_image_exec_coverage")
            );
        }
        // MODE is an observable consumer: tainted register writes must not
        // launder provenance through a later GETREG.
        for code in [vec![0xbe90047e, 0xb9900001], vec![0xbe90047e, 0xbf108010]] {
            assert_eq!(
                validate_masks(&mask_program(&code)),
                Err("skipped_image_exec_coverage")
            );
        }
    }

    #[test]
    fn coverage_sets_bound_joins_and_require_every_alternative_to_be_safe() {
        use CoverageValue::*;
        let mut masks = CoverageSet::known(Const(0));
        masks.join(CoverageSet::known(Const(u64::MAX)));
        masks.join(CoverageSet::known(Const(0)));
        assert_eq!(masks.len, 2);
        assert!(masks.constant_mask());
        let exec = CoverageSet::known(Exec0);
        let safe = CoverageSet::binary("and", exec, masks);
        assert_eq!(safe.len, 2);
        assert!(!safe.unsupported());
        assert!(safe.members().contains(&CoverageFact::known(Exec0)));
        assert!(safe.members().contains(&CoverageFact::known(Const(0))));
        assert!(!safe.unsupported_branch());
        // One arm computing !launch_EXEC remains unsafe despite the clear arm.
        let unsafe_mask = CoverageSet::binary("andn2", masks, exec);
        assert!(unsafe_mask.unsupported());
        assert!(unsafe_mask.unsupported_branch());
        assert!(safe.not().unsupported());
        assert!(!safe.wqm().unsupported());
        assert!(!safe.predicate().unsupported());

        // A uniform unknown on one arm must not acquire another arm's
        // EXEC provenance merely because the register halves join by union.
        let mut uniform = MaskPatterns::initial();
        let mut rooted = uniform;
        rooted.pairs[106] = exec;
        rooted.derived_halves |= 3 << 106;
        uniform.join(rooted);
        assert!(!uniform.read(Operand::VccLo).unsupported_branch());

        let mut bounded = exec;
        for c in 0..3 {
            bounded.join(CoverageSet::known(Const(c)));
        }
        assert_eq!(bounded.len, 4);
        assert!(!bounded.unsupported());
        bounded.join(CoverageSet::known(WqmExec0));
        assert!(bounded.len <= 4);
        assert!(bounded.unsupported());
        assert!(bounded.exec_derived());
        // Further joins must retain the overflow's conservative provenance.
        bounded.join(masks);
        assert!(bounded.len <= 4);
        assert!(bounded.unsupported_branch());
        assert!(!CoverageSet::binary("and", bounded, CoverageSet::known(Const(0))).unsupported());
    }

    #[test]
    fn coverage_review2_retains_each_half_across_partial_reads_and_writes() {
        for (prefix, compare) in [
            (vec![0xbeea087e, 0xbe90036b], Some(0xbf068010)), // MOV s16,vcc_hi
            (vec![0xbe90087e, 0xbe920311], Some(0xbf068012)), // MOV s18,s17
            (vec![0xbe90047e, 0xbe910380, 0xbe920310], Some(0xbf068012)), // surviving low
            (vec![0xbeea047e, 0xbeea0380, 0xbe90036b], Some(0xbf068010)), // surviving high
            (vec![0xbe90047e, 0xbe920310], Some(0xbf068012)), // low-half copy
            (vec![0xbe90047e, 0xbf061110], None),             // CMP reads both halves
            (vec![0xbe90047e, 0xbe911b80], Some(0xbf068011)), // BITSET old destination
            (vec![0xbe90047e, 0xbe910580], Some(0xbf068011)), // CMOV old destination
        ] {
            let mut words = prefix;
            words.extend(compare);
            words.extend([
                0xbf850002, // s_cbranch_scc1 EXIT
                0xf800180f, 0x07060504,
            ]);
            let why = validate_masks_detail(&mask_program(&words)).unwrap_err();
            assert_eq!(why.reason, "skipped_image_exec_coverage", "{words:x?}");
            assert!(why.instruction < words.len() - 3, "{words:x?}");
            assert_eq!(
                why.rule,
                "instruction is not an admitted use of EXEC-derived state"
            );
        }
        // The unlisted NOT now refuses before its numeric vector consumer.
        let p = mask_program(&[0xbeea087e, 0x7e00026b]);
        assert_eq!(validate_masks_detail(&p).unwrap_err().instruction, 0);
        // Reusing an overwritten half is safe; the other half may remain dead.
        for code in [
            vec![0xbe90047e, 0xbe910380, 0xbe920311, 0xbf068012, 0xbf850000],
            vec![0xbeea047e, 0xbeea0380, 0xbe90036a, 0xbf068010, 0xbf850000],
            vec![0xbe90047e, 0xb0100000, 0xbe920310, 0xbf068012, 0xbf850000],
        ] {
            assert_eq!(validate_masks(&mask_program(&code)), Ok(()));
        }
        // A whole-pair overwrite removes provenance before partial access.
        assert_eq!(
            validate_masks(&mask_program(&[
                0xbe90047e, 0xbe900480, 0xbe920311, 0xbf068012, 0xbf850000,
            ])),
            Ok(())
        );
    }

    #[test]
    fn coverage_numeric_half_reads_do_not_include_whole_lane_mask_consumers() {
        // VOP3 cndmask's third source consumes a whole predicate, even with
        // the b32 numeric suffix. It must not be mistaken for a low-half read.
        let p = mask_program(&[0x7c020300, 0xd2000000, 256 | (257 << 9) | (106 << 18)]);
        assert_eq!(validate_masks(&p), Ok(()));
    }

    #[test]
    fn coverage_review2_admits_every_safe_conditional_mask_alternative() {
        for mask in [0xbe900480, 0xbe9004c1] {
            let p = mask_program(&[
                0xbf068080, 0xbf850002, mask, 0xbf820001, 0xbe9004c1, 0x87fe107e, 0xf800180f,
                0x07060504,
            ]);
            assert_eq!(validate_masks(&p), Ok(()));
        }
    }

    #[test]
    fn coverage_tracks_reviewer_aliases_in_place_wqm_and_saveexec_identity() {
        // All five unsafe examples include EXECZ, restore and export, rather
        // than merely producing an unused wave value. The sixth is the safe
        // AND-saveexec replacement for the existing SCC-guarded export.
        for (prefix, at) in [
            (vec![0xbe900a7e, 0x8afe7e10], 1), // original op-pm5 WQM
            (vec![0xbe9027c1], 0),             // original op-pm5 saveexec
            (vec![0x87907e7e, 0xbe920a10, 0x8afe7e12], 2), // AND alias
            (vec![0xbe90047e, 0xbefe0a7e, 0x89fe107e], 2), // in-place WQM
            (vec![0xbe90047e, 0x8afe10c1], 1), // complement alias
        ] {
            let mut words = prefix;
            words.extend([0xbf880003, 0xbefe0410, 0xf800180f, 0x07060504]);
            let why = validate_masks_detail(&mask_program(&words)).unwrap_err();
            assert_eq!(why.reason, "skipped_image_exec_coverage", "{words:x?}");
            assert_eq!(why.instruction, at);
        }
        assert_eq!(
            validate_masks(&mask_program(&[
                0xbe9024c1, 0xbf840002, 0xf800180f, 0x07060504,
            ])),
            Ok(())
        );
    }

    #[test]
    fn coverage_folds_identities_restores_constants_and_wqm_idempotence() {
        for code in [
            vec![0xbe900a7e],                         // unused WQM
            vec![0xbefe0a7e, 0xbefe0a7e],             // WQM(WQM(EXEC))
            vec![0xbe900a7e, 0xbefe0410],             // WQM alias restore
            vec![0xbe90047e, 0xbefe0a10],             // WQM saved EXEC
            vec![0x87907e7e, 0xbefe0410],             // x & x = x
            vec![0x8790c17e, 0xbefe0410],             // x & -1 = x
            vec![0x8890807e, 0xbefe0410],             // x | 0 = x
            vec![0xbe900a7e, 0x87fe107e],             // EXEC & WQM(EXEC)
            vec![0xbe900a7e, 0x88fe107e],             // EXEC | WQM(EXEC)
            vec![0xbe90047e, 0x89fe107e],             // EXEC ^ saved EXEC = 0
            vec![0xbe900a7e, 0xbe90047e, 0xbefe0410], // overwrite kills WQM
            vec![0xbefe0480],                         // explicit kill
            vec![0xbe902480],                         // AND-saveexec zero
            vec![0xbe9024c1],                         // AND-saveexec -1
            vec![0xbe9008c1, 0xbefe0410],             // NOT -1 = 0
            vec![0x8b9080c1, 0xbefe0410],             // -1 OR NOT 0 = -1
            vec![0xbe900481, 0x87908010, 0xbefe0410], // fold untagged constant & 0
            vec![0x7c020300, 0xbefe0a6a],             // predicate WQM
        ] {
            assert_eq!(validate_masks(&mask_program(&code)), Ok(()), "{code:x?}");
        }
    }

    #[test]
    fn coverage_refuses_unlisted_uses_even_when_dead_or_overwritten() {
        // The allow-list refuses the operation itself, including dead results.
        for code in [vec![0xbe90087e], vec![0xbe90087e, 0xbe90047e, 0xbefe0410]] {
            let why = validate_masks_detail(&mask_program(&code)).unwrap_err();
            assert_eq!(
                (why.reason, why.instruction),
                ("skipped_image_exec_coverage", 0)
            );
        }
        for (code, at) in [
            (vec![0x7c020300, 0xbe900a6a, 0x8afe7e10], 2), // predicate keeps WQM bound
            (vec![0xbe90087e, 0xbefe0410], 0),             // NOT alias -> EXEC
            (vec![0xbe900a7e, 0x89907e10, 0xbf840000], 1), // XOR -> SCC0
            (vec![0xbe900a7e, 0x8aea7e10, 0xbf870000], 1), // ANDN2 -> VCCNZ
            (vec![0xbe90047e, 0xbe910380, 0x89908010, 0xbf850000], 2), // partial overwrite -> SCC1
        ] {
            let why = validate_masks_detail(&mask_program(&code)).unwrap_err();
            assert_eq!(why.reason, "skipped_image_exec_coverage", "{code:x?}");
            assert_eq!(why.instruction, at);
        }
        // Replacing SCC later cannot make an earlier unlisted operation legal.
        assert_eq!(
            validate_masks(&mask_program(&[
                0xbe900a7e, 0x89907e10, 0xbe92047e, 0xbf068080, 0xbf850000,
            ])),
            Err("skipped_image_exec_coverage")
        );
    }

    #[test]
    fn coverage_known_transfers_match_concrete_masks() {
        use CoverageValue::*;
        let concretize = |v, exec: u64| match v {
            Exec0 => exec,
            WqmExec0 => (0..16).fold(0, |r, q| {
                r | if exec & (15 << (q * 4)) != 0 {
                    15 << (q * 4)
                } else {
                    0
                }
            }),
            Const(c) => c,
            Unknown => panic!("cannot concretize unknown"),
        };
        let values = [
            Exec0,
            WqmExec0,
            Const(0),
            Const(u64::MAX),
            Const(1),
            Const(0x1234),
            Const(0x8000000000000000),
        ];
        for a in values {
            for b in values {
                for op in ["and", "or", "andn2", "orn2", "xor", "nand", "nor", "xnor"] {
                    let result =
                        CoverageFact::binary(op, CoverageFact::known(a), CoverageFact::known(b));
                    if let Some(v) = result.value.filter(|v| *v != Unknown) {
                        for exec in [0, 1, 0x10, 0x8421, 0x1234567887654321, u64::MAX] {
                            let (a, b) = (concretize(a, exec), concretize(b, exec));
                            let expected = match op {
                                "and" => a & b,
                                "or" => a | b,
                                "andn2" => a & !b,
                                "orn2" => a | !b,
                                "xor" => a ^ b,
                                "nand" => !(a & b),
                                "nor" => !(a | b),
                                "xnor" => !(a ^ b),
                                _ => unreachable!(),
                            };
                            assert_eq!(concretize(v, exec), expected, "{op}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn coverage_provenance_joins_without_changing_predicate_mask_joins() {
        // Either WQM or initial EXEC reaches the join. ANDN2 is unsupported
        // for one alternative, so retaining both still refuses the write.
        let p = Program::build(
            &[
                0xbe90047e, 0xbf068080, 0xbf850002, 0xbe900a7e, 0xbf820001, 0xbe90047e, 0x8afe7e10,
                0xbf810000,
            ],
            Kind::Shader,
        )
        .unwrap();
        let why = validate_masks_detail(&p).unwrap_err();
        assert_eq!(
            (why.reason, why.instruction),
            ("skipped_image_exec_coverage", 6)
        );
        // Both constant alternatives are safe: preserve coverage or kill all.
        let p = Program::build(
            &[
                0xbf068080, 0xbf850002, 0xbe900480, 0xbf820001, 0xbe9004c1, 0x87fe107e, 0xbf810000,
            ],
            Kind::Shader,
        )
        .unwrap();
        assert_eq!(validate_masks(&p), Ok(()));
        // Equal identities arriving from both paths retain the exact value.
        let p = mask_program(&[
            0xbf068080, 0xbf850002, 0x8790c17e, 0xbf820001, 0x8890807e, 0xbefe0410,
        ]);
        assert_eq!(validate_masks(&p), Ok(()));
        // EXEC itself is mutable state at merges, including constant kills.
        let p = mask_program(&[
            0xbf068080, 0xbf850002, 0xbefe0480, 0xbf820001, 0xbefe04c1, 0xbf880000,
        ]);
        assert_eq!(validate_masks(&p), Ok(()));
    }

    #[test]
    fn predicate_masks_admit_saved_exec_but_refuse_literal_lane_selection() {
        let saved = Program::build(&[0xbe8c047e, 0x87fe0c7e, 0xbf810000], Kind::Shader).unwrap();
        assert!(validate_masks(&saved).is_ok());
        let literal = Program::build(&[0xbefe0481, 0xbf810000], Kind::Shader).unwrap();
        assert_eq!(validate_masks(&literal), Err("skipped_image_exec_mask"));
        let user = Program::build(&[0x87fe007e, 0xbf810000], Kind::Shader).unwrap();
        assert_eq!(validate_masks(&user), Err("skipped_image_exec_mask"));
        let half_overwrite = Program::build(
            &[0xbe8c047e, 0xbe8d0381, 0x87fe0c7e, 0xbf810000],
            Kind::Shader,
        )
        .unwrap();
        assert_eq!(
            validate_masks(&half_overwrite),
            Err("skipped_image_exec_mask")
        );
        let vcc_literal = Program::build(
            &[0xbeea047e, 0xbeeb0381, 0xbefe046a, 0xbf810000],
            Kind::Shader,
        )
        .unwrap();
        assert_eq!(validate_masks(&vcc_literal), Err("skipped_image_exec_mask"));
    }
}

/// Run the existing conservative scalar discovery without stopping on resource
/// admission. Missing scalar-load memory poisons its destination, never supplies
/// a descriptor. CFG loops/calls/relative registers remain explicit unresolveds.
/// The census caches `plan` with its program (Plan::new of that program).
pub(crate) fn inspect_descriptors(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    plan: &crate::shader_analysis::Plan,
    observer: &mut dyn FnMut(usize, &opgpu_gcn::Instruction, &[Option<u32>; 104]),
) -> Result<(), Error> {
    discover_with_read::<true>(
        shader,
        plan,
        &[],
        false,
        &mut |_, _, _| {},
        &mut |at, word| maps.read(backing, ctx, at, word),
        Some(observer),
        None,
    )
    .map(|_| ())
}
