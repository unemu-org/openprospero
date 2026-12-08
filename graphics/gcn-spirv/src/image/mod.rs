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
mod host;
mod info;
mod native;
mod reason;
mod resource;
mod sampling;
mod shaped;
pub use native::{
    hardware_sampling_reason, native_format, native_format_reason, NativeFormat, SampleType,
};
pub use host::{host_sampler_levels, HostFormat};
pub use reason::{NativeReason, ReasonCounts};
pub use resource::{AdmissionError, Bindings, Resource, Sampler};
pub use shaped::{view_image_type, view_shape, ViewDim, ViewShape};

use crate::{
    abi::{Diagnostic, Fault, StateReg},
    mem,
    regs::{abi, unsupported, CResult, Ctx},
    spv::Spv,
};
use opgpu_gcn::decode::{Body, Instruction};
use rspirv::spirv::{Op, Word};

type R<T> = Result<T, rspirv::dr::Error>;
/// Host-decoded formats have no software decoder (S35 batches 4a-4c).
const HOST_ONLY: &str =
    "host-decoded image (BCn/2_10_10_10) has no native host route; no software decode";
/// Arrays, cubes, volumes and BASE_LEVEL views have no software unit (S35 batch 5).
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
        };
        match name {
            "image_load" | "image_load_mip" => {
                op.load = true;
                op.lod = name.ends_with("mip");
            }
            "image_get_lod" => op.query = true,
            _ => {
                let suffix = name.strip_prefix("image_sample")?;
                let suffix = if let Some(s) = suffix.strip_suffix("_o") {
                    op.offset = true;
                    s
                } else {
                    suffix
                };
                let suffix = if let Some(s) = suffix.strip_prefix("_c") {
                    op.compare = true;
                    s
                } else {
                    suffix
                };
                match suffix {
                    "" => {}
                    "_b" => op.bias = true,
                    "_l" => op.lod = true,
                    "_lz" => op.zero = true,
                    _ => return None,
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
    /// DA reads index zero. Cubes always carry face_id (admitted with DA only).
    fn body_count(r: &Resource, da: bool) -> usize {
        match r.desc.rsrc_type() {
            8 | 12 => 1 + usize::from(da),
            10 | 11 => 3,
            _ => 2 + usize::from(da),
        }
    }
    fn addr_count(self, r: &Resource, da: bool) -> usize {
        Self::body_count(r, da)
            + usize::from(self.offset)
            + usize::from(self.compare)
            + usize::from(self.bias)
            + usize::from(self.lod)
    }
    fn needs_derivatives(self, r: &Resource, s: &Sampler) -> bool {
        let modes = opgpu_gcn::interp::texture::Sampler::decode_native(s.words())
            .expect("admitted sampler");
        let anisotropy =
            opgpu_gcn::interp::texture::Sampler::anisotropy(s.words()).expect("admitted sampler");
        self.query
            || (!self.load
                && !self.lod
                && !self.zero
                && (anisotropy != 0
                    || modes.xy[0] != modes.xy[1]
                    || (modes.mip != 0 && r.desc.last_level() != r.desc.base_level())))
    }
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
    let op = Operation::parse(i.name()).ok_or_else(|| {
        unsupported(
            o,
            i,
            "MIMG opcode (gather, derivatives, clamp, stores and atomics are not admitted)",
        )
    })?;
    if tfe || lwe {
        return Err(unsupported(o, i, "MIMG TFE/LWE"));
    }
    if dmask == 0 || (op.query && dmask & !3 != 0) || (op.compare && dmask != 1) {
        return Err(unsupported(
            o,
            i,
            "MIMG DMASK (query: XY; compare: X; nonzero)",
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
    if !da && bindings.resources.iter().any(|r| r.desc.rsrc_type() == 11) {
        return Err(unsupported(o, i, "MIMG cube T# without DA (face_id unmeasured)"));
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
    for k in 0..dmask.count_ones() as usize {
        c.check(StateReg::Vgpr(register(vdata, k, o, i)?))?;
    }
    let live = c.live(o)?;
    let body = usize::from(op.offset) + usize::from(op.bias) + usize::from(op.compare);
    let need_deriv = bindings.resources.iter().any(|r| {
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
    let mut thirds = Vec::new();
    for r in &bindings.resources {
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
        let addr = &addr[..op.addr_count(r, da)];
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
                    return Err(unsupported(o, i, SHAPED_ONLY));
                }
                if r.host.is_some() {
                    return Err(unsupported(o, i, HOST_ONLY));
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
                let q = quad.filter(|_| op.needs_derivatives(r, s));
                let image = c
                    .abi
                    .native_image(&mut c.s, o, ri, si)
                    .map_err(abi(Some(o)))?;
                let got = if let Some(image) = image {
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
                            return Err(unsupported(o, i, SHAPED_ONLY));
                        }
                        shaped::sample(c, o, op, r, s, image, addr, xy, third, q, unorm, go)?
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
                        return Err(unsupported(o, i, SHAPED_ONLY));
                    }
                    // LOD is descriptor/sampler arithmetic, independent of
                    // texel encoding and host format support. Keep the existing
                    // query calculation, including bias, clamps and quad faults.
                    if r.host.is_some() && !op.query {
                        return Err(unsupported(o, i, HOST_ONLY));
                    }
                    if opgpu_gcn::interp::texture::Sampler::anisotropy(s.words())
                        .map_err(|why| unsupported(o, i, why))?
                        != 0
                    {
                        return Err(unsupported(
                            o,
                            i,
                            "sampler anisotropy requires a supported native route",
                        ));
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
    for (dst, k) in (0..4).filter(|k| dmask >> k & 1 != 0).enumerate() {
        let r = StateReg::Vgpr(register(vdata, dst, o, i)?);
        let val = if c.proven_active() && !c.vskip_possible {
            result[k]
        } else {
            let old = c.get(r)?;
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
