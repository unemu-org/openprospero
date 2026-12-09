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
    let mut incoming: Vec<Option<[bool; 108]>> = vec![None; p.blocks.len()];
    incoming[0] = Some([false; 108]);
    for (index, block) in p.blocks.iter().enumerate() {
        let Some(mut masks) = incoming[index] else {
            continue;
        };
        for (_, i) in &p.insts[block.insts.clone()] {
            if crate::draw::explicit_exec(i.body)
                && !matches!(i.body, Body::Sop1 { .. } | Body::Sop2 { .. })
            {
                return Err("skipped_image_exec_observation");
            }
            let is_mask = |o: Operand| match o {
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
                        && matches!(i.name(), "s_mov_b64" | "s_wqm_b64" | "s_and_saveexec_b64");
                    if (matches!(sdst, Operand::ExecLo | Operand::ExecHi | Operand::Execz)
                        || matches!(ssrc0, Operand::ExecLo | Operand::ExecHi | Operand::Execz)
                        || i.name().contains("saveexec")
                        || i.name().contains("wqm"))
                        && !tag
                    {
                        return Err("skipped_image_exec_mask");
                    }
                }
                Body::Sop2 { sdst, ssrc0, ssrc1 } => {
                    dest = Some((sdst, if i.name().ends_with("b64") { 2 } else { 1 }));
                    tag = is_mask(ssrc0)
                        && is_mask(ssrc1)
                        && matches!(
                            i.name(),
                            "s_and_b64" | "s_andn2_b64" | "s_or_b64" | "s_xor_b64"
                        );
                    if [sdst, ssrc0, ssrc1]
                        .into_iter()
                        .any(|o| matches!(o, Operand::ExecLo | Operand::ExecHi | Operand::Execz))
                        && !tag
                    {
                        return Err("skipped_image_exec_mask");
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
                    return Err("skipped_image_exec_observation")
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
                    for item in masks.iter_mut().skip(index).take(count) {
                        *item = tag;
                    }
                }
            }
        }
        for next in block.term.successors() {
            if next <= index {
                return Err("skipped_graphics_loop");
            }
            if let Some(old) = &mut incoming[next] {
                for (a, b) in old.iter_mut().zip(masks) {
                    *a &= b;
                }
            } else {
                incoming[next] = Some(masks);
            }
        }
    }
    Ok(())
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
