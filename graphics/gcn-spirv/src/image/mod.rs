// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! MIMG software texture unit over the port-8d guest mirror. No host image or
//! sampler silently replaces T#/S#: admitted descriptors are compared word for
//! word with the SGPR data at each instruction. Unknown descriptors fault.
//!
//! The admitted profile is documented in `port-8e-images.md`: 2D unpacked
//! point/bilinear/trilinear filtering, general quad LOD, wrap/clamp/fixed border.
//! Precision choices not fixed by published GFX7 sources are explicitly ASSUMED.

mod address;
mod advanced;
mod host;
mod info;
mod native;
mod reason;
mod resource;
mod sampling;
mod shaped;
pub use host::{host_sampler_levels, HostFormat};
pub use native::{
    hardware_sampling_reason, native_format, native_format_reason, NativeFormat, SampleType,
};
pub use reason::{NativeReason, ReasonCounts};
pub use resource::{AdmissionError, Bindings, Resource, Sampler};
pub use shaped::{depth16_cube_compare, view_image_type, view_shape, ViewDim, ViewShape};

use crate::{
    abi::{Diagnostic, Fault, StateReg},
    mem,
    regs::{abi, unsupported, CResult, Ctx},
    spv::Spv,
};
use opgpu_gcn::decode::{Body, Instruction};
use rspirv::spirv::{Op, Word};

type R<T> = Result<T, rspirv::dr::Error>;
/// Arrays, cubes, volumes and BASE_LEVEL views have no software unit (S35 batch 5).
/// Where the planner gave a reason the refusal names it
/// ([`NativeReason::shaped_refusal`]).
const SHAPED_ONLY: &str =
    "array, cube, volume or BASE_LEVEL view has no native hardware route; no software sampling";
pub(super) fn format(d: u32) -> Option<(u32, u32)> {
    mem::dfmt_bits(d)
}

#[derive(Clone, Copy, Debug)]
struct Operation {
    load: bool,
    query: bool,
    offset: bool,
    compare: bool,
    bias: bool,
    lod: bool,
    zero: bool,
    gather: bool,
    gradient: bool,
    coarse: bool,
    clamp: bool,
    component: usize,
}
impl Operation {
    fn parse(name: &str) -> Option<Self> {
        let mut op = Self {
            load: false,
            query: false,
            offset: false,
            compare: false,
            bias: false,
            lod: false,
            zero: false,
            gather: false,
            gradient: false,
            coarse: false,
            clamp: false,
            component: 0,
        };
        match name {
            "image_load" | "image_load_mip" => {
                op.load = true;
                op.lod = name.ends_with("mip");
            }
            "image_get_lod" => op.query = true,
            _ => {
                let suffix = if let Some(s) = name.strip_prefix("image_gather4") {
                    op.gather = true;
                    s
                } else {
                    name.strip_prefix("image_sample")?
                };
                let suffix = if let Some(s) = suffix.strip_suffix("_o") {
                    op.offset = true;
                    s
                } else {
                    suffix
                };
                let suffix = if let Some(s) = suffix.strip_suffix("_cl") {
                    op.clamp = true;
                    s
                } else {
                    suffix
                };
                // `_cd` denotes coarse explicit gradients; it is not `_c`.
                let suffix = if suffix == "_c" || suffix.starts_with("_c_") {
                    op.compare = true;
                    &suffix[2..]
                } else {
                    suffix
                };
                match suffix {
                    "" => {}
                    "_b" => op.bias = true,
                    "_l" => op.lod = true,
                    "_lz" => op.zero = true,
                    "_d" | "_cd" if !op.gather => {
                        op.gradient = true;
                        op.coarse = suffix == "_cd";
                    }
                    _ => return None,
                }
                if op.clamp && (op.lod || op.zero) {
                    return None;
                }
            }
        }
        Some(op)
    }
    /// Table 8.8/8.9 body length, keyed by the T# TYPE (the MIMG word has no
    /// dimension). DA adds the array index register for every type except the
    /// volume, whose third register is `z` under either DA (8.2.5: DA gates the
    /// array index only; Mesa ac_get_image_dim sends three registers for 3D).
    /// A non-indexed T# ignores a supplied index (8.2.5); an indexed one without
    /// DA reads index zero. Cubes always carry face_id: tables 8.8/8.9 list the
    /// cube row without a DA condition, and radeonsi sampled one-cube views with
    /// DA clear and (sc, tc, face[, lod]) on GFX6-8 (see [`cube_without_da`]).
    fn body_count(r: &Resource, da: bool) -> usize {
        match r.desc.rsrc_type() {
            8 | 12 => 1 + usize::from(da),
            10 | 11 => 3,
            _ => 2 + usize::from(da),
        }
    }
    fn axes(r: &Resource) -> usize {
        match r.desc.rsrc_type() {
            8 | 12 => 1,
            10 => 3,
            _ => 2,
        }
    }
    fn prefix(self) -> usize {
        usize::from(self.offset) + usize::from(self.bias) + usize::from(self.compare)
    }
    fn body(self, r: &Resource) -> usize {
        self.prefix() + if self.gradient { 2 * Self::axes(r) } else { 0 }
    }
    fn advanced(self) -> bool {
        self.gather || self.gradient || self.clamp
    }
    fn addr_count(self, r: &Resource, da: bool) -> usize {
        self.body(r) + Self::body_count(r, da) + usize::from(self.lod) + usize::from(self.clamp)
    }
    fn needs_derivatives(self, r: &Resource, s: &Sampler) -> bool {
        let modes = opgpu_gcn::interp::texture::Sampler::decode_native(s.words())
            .expect("admitted sampler");
        let anisotropy =
            opgpu_gcn::interp::texture::Sampler::anisotropy(s.words()).expect("admitted sampler");
        self.query
            || (!self.load
                && !self.gradient
                && !self.lod
                && !self.zero
                && (anisotropy != 0
                    || (!self.gather && modes.xy[0] != modes.xy[1])
                    || (modes.mip != 0 && r.desc.last_level() != r.desc.base_level())))
    }
}

/// Static admission of a cube T# (TYPE 11) at an MIMG instruction with DA clear
/// (docs/research/s35-cube-no-da.md). Other TYPEs pass unchanged.
///
/// Sources: Sea Islands ISA 8.2.2/8.2.3, tables 8.8 and 8.9, list the cube row
/// as `x, y, face_id` (then `lod`, `clamp` or `mipid`) with no DA condition;
/// 8.2.5 makes DA gate the *array index*. Mesa radeonsi sampled
/// `TGSI_TEXTURE_CUBE`/`SHADOWCUBE` with DA clear (`tgsi_is_array_sampler`
/// excludes them) and address `(sc, tc, face[, lod])` from `ac_prepare_cube_coords`
/// on GFX6-8 from 2176b3b09f4 (2014-07-03) until f931583828f (2018-02-16), when
/// LLVM's dim intrinsics started to set DA for cubes. That establishes: the third
/// register is the face of the single cube and the fourth is the LOD, for sampler
/// forms, with faces 0..5 as V_CUBEID produces. It does not establish image
/// loads (radeonsi set DA for cube image operations), cube arrays (radeonsi set DA
/// for them), views starting past slice 0, or a face_id outside 0..5 (the run
/// time check in `shaped::sample`).
/// Only explicit-LOD and LOD-zero samples are admitted: shaped::implicit_lod
/// differences projected coordinates without transforming neighboring cube faces.
fn cube_without_da(op: Operation, r: &Resource) -> Result<(), &'static str> {
    if r.desc.rsrc_type() != 11 {
        return Ok(());
    }
    if op.load {
        return Err("MIMG cube image_load without DA (face_id without DA is established for sampler forms only)");
    }
    if !r.cube_without_da_view() {
        return Err("MIMG cube T# without DA on a view other than one cube at slices 0..5 (slice part unmeasured)");
    }
    if !op.lod && !op.zero {
        return Err("MIMG cube T# without DA: implicit LOD across faces");
    }
    Ok(())
}

fn and(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    s.op2(Op::LogicalAnd, s.t.bool, a, b)
}
fn or(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    s.op2(Op::LogicalOr, s.t.bool, a, b)
}
fn not(s: &mut Spv, a: Word) -> R<Word> {
    s.op1(Op::LogicalNot, s.t.bool, a)
}
fn fc(s: &mut Spv, v: f32) -> Word {
    s.f32c(v.to_bits())
}
fn fop(s: &mut Spv, op: Op, a: Word, b: Word) -> R<Word> {
    let v = s.op2(op, s.t.f32, a, b)?;
    s.b.decorate(v, rspirv::spirv::Decoration::NoContraction, []);
    Ok(v)
}
fn matches(s: &mut Spv, values: &[Word], words: &[Word]) -> R<Word> {
    let mut yes = s.boolc(values.len() == words.len());
    for (&v, &w) in values.iter().zip(words) {
        let eq = s.cmp(Op::IEqual, v, w)?;
        yes = and(s, yes, eq)?;
    }
    Ok(yes)
}
fn register(first: u8, k: usize, o: usize, i: &Instruction) -> CResult<u8> {
    first
        .checked_add(k as u8)
        .ok_or_else(|| unsupported(o, i, "MIMG register span exceeds the allocation"))
}

/// MIMG operand order (Sea Islands 8.2.4): offset, bias, compare, body (x,y,lod).
/// All source registers are read before a destination is written, including aliases.
pub(crate) fn emit(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    // Parameter words are loaded once per instruction, in the block it starts in.
    c.begin_image_site();
    let r = emit_site(c, o, i);
    c.end_image_site();
    r
}

fn emit_site(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    let Body::Mimg {
        dmask,
        unorm,
        da,
        r128,
        tfe,
        lwe,
        vaddr,
        vdata,
        srsrc,
        ssamp,
        ..
    } = i.body
    else {
        unreachable!()
    };
    if i.name() == "image_get_resinfo" {
        return info::emit(c, o, i);
    }
    let mut op = Operation::parse(i.name())
        .ok_or_else(|| unsupported(o, i, "MIMG opcode (stores and atomics are not admitted)"))?;
    if tfe || lwe {
        return Err(unsupported(o, i, "MIMG TFE/LWE"));
    }
    if op.gather {
        op.component = dmask.trailing_zeros() as usize;
    }
    if dmask == 0
        || (op.query && dmask & !3 != 0)
        || (op.gather && !dmask.is_power_of_two())
        || (op.compare && !op.gather && dmask != 1)
    {
        return Err(unsupported(
            o,
            i,
            "MIMG DMASK (query: XY; sample compare: X; gather: one component; nonzero)",
        ));
    }
    mem::no_load_after_store(c, o, i)?;
    if c.divergent() != 0 && op.query {
        return Err(unsupported(
            o,
            i,
            "image derivatives under per-lane control flow",
        ));
    }
    let mut bindings = c.abi.images(o).map_err(abi(Some(o)))?;
    bindings.assign_parameters();
    if bindings.resources.is_empty() || (!op.load && bindings.samplers.is_empty()) {
        return Err(unsupported(o, i, "empty image descriptor catalogue"));
    }
    if !da {
        for r in &bindings.resources {
            cube_without_da(op, r).map_err(|why| unsupported(o, i, why))?;
        }
    }
    if op.clamp && !c.abi.shader_resource_min_lod() {
        return Err(unsupported(o, i, "shaderResourceMinLod is unavailable"));
    }
    if bindings.resources.len() * bindings.samplers.len().max(1) > 32 {
        return Err(unsupported(
            o,
            i,
            "image descriptor catalogue exceeds 32 combinations",
        ));
    }
    let mut res = Vec::new();
    for k in 0..if r128 { 4 } else { 8 } {
        res.push(c.get(StateReg::Sgpr(register(srsrc, k, o, i)?))?);
    }
    let mut samp = Vec::new();
    if !op.load {
        for k in 0..4 {
            samp.push(c.get(StateReg::Sgpr(register(ssamp, k, o, i)?))?);
        }
    }
    let mut addr = Vec::new();
    for k in 0..bindings
        .resources
        .iter()
        .map(|r| op.addr_count(r, da))
        .max()
        .unwrap()
    {
        addr.push(c.get(StateReg::Vgpr(register(vaddr, k, o, i)?))?);
    }
    // Check the complete destination allocation even when launch EXEC is empty.
    for k in 0..if op.gather {
        4
    } else {
        dmask.count_ones() as usize
    } {
        c.check(StateReg::Vgpr(register(vdata, k, o, i)?))?;
    }
    let live = c.live(o)?;
    let need_deriv = op.coarse
        || bindings.resources.iter().any(|r| {
            r.raw.len() == res.len() && bindings.samplers.iter().any(|s| op.needs_derivatives(r, s))
        });
    if need_deriv && c.divergent() != 0 {
        return Err(unsupported(
            o,
            i,
            "image derivatives under per-lane control flow",
        ));
    }
    // A 1D T# consumes one coordinate, including for load_mip and explicit
    // LOD forms. Never read a fictitious Y (which may alias the LOD or data).
    // Snapshot derivative inputs before any descriptor/fault control flow.
    let zero = c.s.u32c(0);
    let mut inputs = Vec::new();
    let mut addresses = Vec::new();
    let mut coarse_uniform = Vec::new();
    let mut thirds = Vec::new();
    for r in &bindings.resources {
        // The gradient span depends on T# TYPE. Keep the coordinate body of a
        // 1D candidate out of a 2D candidate's coarse-gradient broadcast.
        let mut candidate = addr[..op.addr_count(r, da)].to_vec();
        let mut equal = None;
        if op.coarse {
            let mut same = c.s.boolc(true);
            for value in &mut candidate[op.prefix()..op.body(r)] {
                let first = c
                    .abi
                    .quad_broadcast(&mut c.s, *value, 0)
                    .map_err(abi(Some(o)))?;
                for member in 1..4 {
                    let other = c
                        .abi
                        .quad_broadcast(&mut c.s, *value, member)
                        .map_err(abi(Some(o)))?;
                    let eq = c.s.cmp(Op::IEqual, first, other)?;
                    same = and(&mut c.s, same, eq)?;
                }
                *value = first;
            }
            // CD shares one LOD per quad. The public guide does not establish
            // how conflicting per-lane supplied slopes are chosen: refuse those
            // values rather than inventing a lane-selection rule.
            equal = Some(same);
        }
        coarse_uniform.push(equal);
        addresses.push(candidate);
        let body = op.body(r);
        let xy = [
            addr[body],
            if matches!(r.desc.rsrc_type(), 8 | 12) {
                zero
            } else {
                addr[body + 1]
            },
        ];
        // The slice, face_id or volume z register (shaped.rs), if the row has one.
        let third = match r.desc.rsrc_type() {
            12 if da => Some(addr[body + 1]),
            13 if da => Some(addr[body + 2]),
            10 | 11 => Some(addr[body + 2]),
            _ => None,
        };
        thirds.push(third);
        let q = if need_deriv {
            let z = third.filter(|_| r.desc.rsrc_type() == 10);
            Some(quad(c, o, xy, z, live)?)
        } else {
            None
        };
        inputs.push((xy, q));
    }
    let u32 = c.s.t.u32;
    let z = c.s.u32c(0);
    let mut result = [z; 4];
    let mut found = c.s.boolc(false);
    for (ri, (r, (xy, quad))) in bindings.resources.iter().zip(inputs).enumerate() {
        let third = thirds[ri];
        let addr = &addresses[ri];
        if r.raw.len() != res.len() {
            continue;
        }
        let expected: Vec<_> = (0..r.raw.len())
            .map(|k| r.parameter(c, o, k))
            .collect::<CResult<_>>()?;
        let rm = matches(&mut c.s, &res, &expected)?;
        if op.load {
            found = or(&mut c.s, found, rm)?;
            let go = and(&mut c.s, live, rm)?;
            let image = c
                .abi
                .native_image(&mut c.s, o, ri, 0)
                .map_err(abi(Some(o)))?;
            let got = if let (Some(image), true) = (image, r.shaped()) {
                shaped::load(c, o, op, r, image, addr, xy, third, go)?
            } else if let Some(image) = image {
                c.s.shape.hybrid_reasons.record(NativeReason::Load);
                let image = native::FetchImage {
                    handle: image,
                    raw: c.abi.native_image_raw(o, ri, 0),
                };
                sampling::evaluate_native(c, o, op, r, None, addr, xy, quad, unorm, go, image)?
            } else {
                let reason = c.abi.native_image_reason(o, ri, 0);
                c.s.shape.software_reasons.record(reason);
                if r.shaped() {
                    return Err(unsupported(o, i, reason.shaped_refusal()));
                }
                // Host-decoded formats have no software decoder (S35 batches 4a-4c).
                if r.host.is_some() {
                    return Err(unsupported(o, i, reason.host_refusal()));
                }
                sampling::evaluate(c, o, op, r, None, addr, xy, quad, unorm, go)?
            };
            for k in 0..4 {
                result[k] = c.s.select(u32, rm, got[k], result[k])?;
            }
        } else {
            for (si, s) in bindings.samplers.iter().enumerate() {
                let expected: Vec<_> = (0..4)
                    .map(|k| s.parameter(c, o, k))
                    .collect::<CResult<_>>()?;
                let sm = matches(&mut c.s, &samp, &expected)?;
                let both = and(&mut c.s, rm, sm)?;
                found = or(&mut c.s, found, both)?;
                let go = and(&mut c.s, live, both)?;
                let q = quad.filter(|_| op.coarse || op.needs_derivatives(r, s));
                let image = c
                    .abi
                    .native_image(&mut c.s, o, ri, si)
                    .map_err(abi(Some(o)))?;
                let got = if op.advanced() {
                    if let Some(equal) = coarse_uniform[ri] {
                        let different = not(&mut c.s, equal)?;
                        let bad = and(&mut c.s, go, different)?;
                        c.fault_stop(Fault::ImageLod, o, bad)?;
                    }
                    advanced::evaluate(c, o, op, r, s, image, ri, si, addr, xy, q, unorm, go)?
                } else if let Some(image) = image {
                    let bounded = c.abi.native_image_bounded(o, ri, si);
                    let raw = c.abi.native_image_raw(o, ri, si);
                    let hardware = c.abi.native_image_hardware(o, ri, si);
                    if hardware && c.abi.native_image_compact(o, ri, si) {
                        c.s.shape.compact_native_sites += 1;
                    }
                    let reason = c.abi.native_image_reason(o, ri, si);
                    let reason = (reason != NativeReason::HostUnavailable).then_some(reason);
                    if r.shaped() {
                        if !hardware {
                            return Err(unsupported(
                                o,
                                i,
                                reason.map_or(SHAPED_ONLY, NativeReason::shaped_refusal),
                            ));
                        }
                        shaped::sample(c, o, op, r, s, image, addr, xy, third, da, q, unorm, go)?
                    } else {
                        native::evaluate(
                            c, o, op, r, s, image, bounded, raw, hardware, reason, addr, xy, q,
                            unorm, go,
                        )?
                    }
                } else {
                    let reason = c.abi.native_image_reason(o, ri, si);
                    c.s.shape.software_reasons.record(reason);
                    if r.shaped() {
                        return Err(unsupported(o, i, reason.shaped_refusal()));
                    }
                    // LOD is descriptor/sampler arithmetic, independent of
                    // texel encoding and host format support. Keep the existing
                    // query calculation, including bias, clamps and quad faults.
                    if r.host.is_some() && !op.query {
                        return Err(unsupported(o, i, reason.host_refusal()));
                    }
                    if opgpu_gcn::interp::texture::Sampler::anisotropy(s.words())
                        .map_err(|why| unsupported(o, i, why))?
                        != 0
                    {
                        return Err(unsupported(o, i, reason.anisotropy_refusal()));
                    }
                    sampling::evaluate(c, o, op, r, Some(s), addr, xy, q, unorm, go)?
                };
                for k in 0..4 {
                    result[k] = c.s.select(u32, both, got[k], result[k])?;
                }
            }
        }
    }
    let missing = not(&mut c.s, found)?;
    let bad = and(&mut c.s, live, missing)?;
    c.fault_stop(Fault::ImageDescriptor, o, bad)?;
    for (dst, k) in (0..4)
        .filter(|k| op.gather || dmask >> k & 1 != 0)
        .enumerate()
    {
        let r = StateReg::Vgpr(register(vdata, dst, o, i)?);
        let val = if c.proven_active() && !c.vskip_possible {
            result[k]
        } else {
            let old = c.kept(r)?;
            c.s.select(u32, live, result[k], old)?
        };
        c.set(r, val)?;
    }
    c.flow.lane_fault = true;
    Ok(())
}

/// Quad address snapshot in u32 bit patterns and whether all four members execute.
/// Sampling checks completeness when the selected descriptor pair needs gradients.
#[derive(Clone, Copy)]
struct Quad {
    xy: [[Word; 4]; 2],
    /// A volume's `z` (shaped.rs implicit LOD); None for every other view.
    z: Option<[Word; 4]>,
    complete: Word,
}

fn quad(c: &mut Ctx, o: usize, xy: [Word; 2], z: Option<Word>, live: Word) -> CResult<Quad> {
    let mut q = [[0; 4]; 2];
    let mut qz = [0; 4];
    let b = c.s.bit(live)?;
    let mut all = c.s.boolc(true);
    for member in 0..4 {
        let l = c
            .abi
            .quad_broadcast(&mut c.s, b, member)
            .map_err(abi(Some(o)))?;
        let l = c.s.nz(l)?;
        all = and(&mut c.s, all, l)?;
        for k in 0..2 {
            q[k][member as usize] = c
                .abi
                .quad_broadcast(&mut c.s, xy[k], member)
                .map_err(abi(Some(o)))?;
        }
        if let Some(z) = z {
            qz[member as usize] = c
                .abi
                .quad_broadcast(&mut c.s, z, member)
                .map_err(abi(Some(o)))?;
        }
    }
    Ok(Quad {
        xy: q,
        z: z.map(|_| qz),
        complete: all,
    })
}

/// The texture unit's float-to-fixed conversion of a coordinate, LOD, bias,
/// derivative input or depth reference (`opgpu_gcn::interp::texture::coordinate`,
/// ASSUMED, `docs/research/s35-image-coordinates.md`): NaN becomes +0, a denormal
/// zero of its sign, an infinity or a magnitude of at least 2^20 saturates to the
/// largest f32 below 2^20 with its sign. The result is always in the exact small
/// domain, so every later float-to-int conversion is defined, in unselected
/// descriptors and inactive invocations as well. A converted value in a live
/// invocation (`go`) is reported as [`Diagnostic::ImageCoordinate`]; the program goes on.
fn finite(c: &mut Ctx, o: usize, v: Word, go: Word) -> CResult<Word> {
    let t = c.s.t.u32;
    let mask = c.s.u32c(0x7fff_ffff);
    let abs = c.s.and(t, v, mask)?;
    let sign_mask = c.s.u32c(0x8000_0000);
    let sign = c.s.and(t, v, sign_mask)?;
    let lo = c.s.u32c(0x0080_0000);
    let small = c.s.cmp(Op::ULessThan, abs, lo)?;
    let hi = c.s.u32c((1_048_576f32).to_bits());
    let big = c.s.cmp(Op::UGreaterThanEqual, abs, hi)?;
    let inf = c.s.u32c(0x7f80_0000);
    let nan = c.s.cmp(Op::UGreaterThan, abs, inf)?;
    let limit = c.s.u32c(opgpu_gcn::interp::texture::COORDINATE_LIMIT);
    let saturated = c.s.or(t, sign, limit)?;
    let value = c.s.select(t, big, saturated, v)?;
    let value = c.s.select(t, small, sign, value)?;
    let z = c.s.u32c(0);
    let value = c.s.select(t, nan, z, value)?;
    // Zeros are unchanged; every other small or big input is converted.
    let nz = c.s.cmp(Op::INotEqual, abs, z)?;
    let denorm = and(&mut c.s, small, nz)?;
    let bad = or(&mut c.s, denorm, big)?;
    let bad = and(&mut c.s, bad, go)?;
    c.abi
        .diagnostic(&mut c.s, Diagnostic::ImageCoordinate, o, bad)
        .map_err(abi(Some(o)))?;
    Ok(c.s.op1(Op::Bitcast, c.s.t.f32, value)?)
}

/// Why a numeric native image cannot use explicit Grad sampling.
pub fn native_gradient_reason(
    i: &Instruction,
    r: &Resource,
    s: Option<&Sampler>,
) -> Option<NativeReason> {
    let Some(op) = Operation::parse(i.name()) else {
        return Some(NativeReason::Opcode);
    };
    let Some(s) = s else {
        return Some(NativeReason::SamplerFeature);
    };
    advanced::native_grad_reason(op, r, s)
}

/// The comparison gather route uses an exact D32 snapshot of scalar FLOAT.
/// Colour and compressed formats keep shader comparison; they are not depth views.
pub fn native_depth_sampling(i: &Instruction, r: &Resource, sampler: Option<&Sampler>) -> bool {
    let Some(op) = Operation::parse(i.name()) else {
        return false;
    };
    let Body::Mimg { dmask, .. } = i.body else {
        return false;
    };
    let Some(sampler) = sampler else {
        return false;
    };
    let Ok(s) = opgpu_gcn::interp::texture::Sampler::decode_native(sampler.words()) else {
        return false;
    };
    (op.gather
        || ((op.gradient || op.clamp)
            && !op.offset
            && advanced::native_grad_reason(op, r, sampler).is_none()))
        && op.compare
        && dmask.is_power_of_two()
        && r.desc.rsrc_type() == 9
        && !r.shaped()
        && r.desc.last_level() == 0
        && r.bits == 32
        && r.components == 1
        && r.desc.num_format() == 7
        && r.desc.dst_sel()[dmask.trailing_zeros() as usize] == 4
        && s.clamp[..2].iter().all(|m| matches!(m, 0 | 1 | 2 | 6))
        && opgpu_gcn::interp::texture::Sampler::anisotropy(sampler.words()) == Ok(0)
}
