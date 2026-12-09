// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The SPIR-V counterpart of gcn::interp::texture. Integer log2 and quantized
//! weights avoid host transcendental differences; filtering uses the existing
//! RTE/FTZ/NaN-correct float path. Published rules/assumptions: port-8e-images.md.

use super::*;
use crate::valu::fp;
use opgpu_gcn::interp::texture::{Sampler as Modes, LOG_STEPS, WEIGHT_BITS};

pub(super) fn arithmetic(s: &mut Spv, a: Word, b: Word, multiply: bool) -> R<Word> {
    s.pure_u32_helper(
        if multiply { "image_mul" } else { "image_add" },
        &[a, b],
        |s, p| arithmetic_body(s, p[0], p[1], multiply),
    )
}
fn arithmetic_body(s: &mut Spv, a: Word, b: Word, multiply: bool) -> R<Word> {
    let e = fp::Env {
        m: fp::Mode::of(0xc0),
        nan: crate::NanMode::Gcn,
    };
    // The complete binary core already repairs/flushes native results. Using
    // out() again here used to duplicate the result flush at every image tap.
    fp::binary(s, e, if multiply { "v_mul_f32" } else { "v_add_f32" }, a, b)
}
pub(super) fn sub(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let sign = s.u32c(0x8000_0000);
    let b = s.xor(s.t.u32, b, sign)?;
    arithmetic(s, a, b, false)
}
pub(super) fn lerp(s: &mut Spv, a: Word, b: Word, w: Word) -> R<Word> {
    // The complement depends on the coordinate weight, not the sampled channel.
    // Hoist it outside the per-channel helper, before drivers inline that helper.
    let inv = s.pure_u32_helper("image_weight_complement", &[w], |s, p| {
        let one = s.u32c(1f32.to_bits());
        sub(s, one, p[0])
    })?;
    s.pure_u32_helper("image_lerp", &[a, b, w, inv], |s, p| {
        lerp_body(s, p[0], p[1], p[2], p[3])
    })
}
fn lerp_body(s: &mut Spv, a: Word, b: Word, w: Word, inv: Word) -> R<Word> {
    let t = s.t.u32;
    let (one, zero) = (s.u32c(1f32.to_bits()), s.u32c(0));
    // All callers supply quantized fractions in [0, 1]; interior weights and
    // their complements are positive normals. Flush sample inputs and each
    // product, retain two separately rounded multiplications and an addition,
    // but select NaN payloads only once. An interior invalid result can only
    // come from opposing infinities, or a sample NaN (a before b). At endpoints
    // the raw sample below wins, even for an unquieted signalling NaN.
    let e = fp::Env {
        m: fp::Mode::of(0xc0),
        nan: crate::NanMode::Gcn,
    };
    let (a_in, b_in) = (fp::input(s, e, a)?, fp::input(s, e, b)?);
    let x = fp::mul_flushed(s, a_in, inv)?;
    let y = fp::mul_flushed(s, b_in, w)?;
    let r = fp::add_flushed(s, x, y)?;
    let v = fp::nan_out(s, e, r, r, &[a, b])?;
    let wz = s.cmp(Op::IEqual, w, zero)?;
    let wo = s.cmp(Op::IEqual, w, one)?;
    let v = s.select(t, wz, a, v)?;
    s.select(t, wo, b, v)
}
pub(super) fn weight(s: &mut Spv, frac: Word, disable_ceil: bool) -> R<Word> {
    let scale = fc(s, (1 << WEIGHT_BITS) as f32);
    let scaled = fop(s, Op::FMul, frac, scale)?;
    let round = if disable_ceil {
        crate::spv::glsl::ROUND_EVEN
    } else {
        crate::spv::glsl::CEIL
    };
    let rounded = s.ext(s.t.f32, round, &[scaled])?;
    let inv = fc(s, 1.0 / (1 << WEIGHT_BITS) as f32);
    let w = fop(s, Op::FMul, rounded, inv)?;
    s.op1(Op::Bitcast, s.t.u32, w)
}
fn float(s: &mut Spv, bits: Word) -> R<Word> {
    s.op1(Op::Bitcast, s.t.f32, bits)
}

pub(super) fn log_lod(s: &mut Spv, rho: Word) -> R<Word> {
    let (t, wide) = (s.t.u32, s.u64());
    let (sh, mask, hidden) = (s.u32c(23), s.u32c(0x7f_ffff), s.u32c(0x80_0000));
    let exponent = s.shr(t, rho, sh)?;
    let bias = s.u32c(127);
    let exponent = s.sub(t, exponent, bias)?;
    let mant = s.and(t, rho, mask)?;
    let mant = s.or(t, mant, hidden)?;
    let mut x = s.op1(Op::UConvert, wide, mant)?;
    let sh8 = s.u32c(8);
    x = s.shl(wide, x, sh8)?;
    let mut fraction = s.u32c(0);
    for _ in 0..LOG_STEPS {
        let sq = s.op2(Op::IMul, wide, x, x)?;
        let sh63 = s.u32c(63);
        let bit64 = s.shr(wide, sq, sh63)?;
        let bit = s.op1(Op::UConvert, t, bit64)?;
        let sh31 = s.u32c(31);
        let shift = s.add(t, sh31, bit)?;
        x = s.shr(wide, sq, shift)?;
        let one = s.u32c(1);
        fraction = s.shl(t, fraction, one)?;
        fraction = s.or(t, fraction, bit)?;
    }
    let (one, seven) = (s.u32c(1), s.u32c(7));
    let e = s.shl(t, exponent, seven)?;
    let f = s.add(t, fraction, one)?;
    let f = s.shr(t, f, one)?;
    let units = s.add(t, e, f)?;
    let units = s.as_i32(units)?;
    let v = s.op1(Op::ConvertSToF, s.t.f32, units)?;
    let scale = fc(s, 1.0 / 256.0);
    let v = fop(s, Op::FMul, v, scale)?;
    let v = s.op1(Op::Bitcast, t, v)?;
    let z = s.u32c(0);
    let iszero = s.cmp(Op::IEqual, rho, z)?;
    let neginf = s.u32c(f32::NEG_INFINITY.to_bits());
    s.select(t, iszero, neginf, v)
}

pub(super) fn implicit_lod(
    c: &mut Ctx,
    o: usize,
    r: &Resource,
    q: [[Word; 4]; 2],
    unnorm: bool,
    go: Word,
) -> CResult<Word> {
    // Broadcasts are already captured. Only the live, matched descriptor pair
    // executes gradient validation and LOD arithmetic.
    let head = c.s.label();
    let (then, merge) = (c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(go, then, merge, [])?;
    c.s.b.begin_block(Some(then))?;
    let t = c.s.t.u32;
    let lane = c.lane(o)?;
    let (one, two) = (c.s.u32c(1), c.s.u32c(2));
    let row = c.s.and(t, lane, two)?;
    let row = c.s.nz(row)?;
    let col = c.s.and(t, lane, one)?;
    let col = c.s.nz(col)?;
    let mut length = [c.s.u32c(0); 2];
    for (k, source) in q.iter().enumerate() {
        let mut v = [0; 4];
        for m in 0..4 {
            let f = finite(c, o, source[m], go)?;
            v[m] = c.s.op1(Op::Bitcast, t, f)?;
        }
        let x0 = c.s.select(t, row, v[2], v[0])?;
        let x1 = c.s.select(t, row, v[3], v[1])?;
        let y0 = c.s.select(t, col, v[1], v[0])?;
        let y1 = c.s.select(t, col, v[3], v[2])?;
        for (axis, (a, b)) in [(x0, x1), (y0, y1)].into_iter().enumerate() {
            let mut d = sub(&mut c.s, b, a)?;
            if !unnorm {
                let size = r.parameter(c, o, r.raw.len() + k)?;
                let scale = c.s.op1(Op::ConvertUToF, c.s.t.f32, size)?;
                let scale = c.s.op1(Op::Bitcast, t, scale)?;
                d = arithmetic(&mut c.s, d, scale, true)?;
            }
            let square = arithmetic(&mut c.s, d, d, true)?;
            length[axis] = arithmetic(&mut c.s, length[axis], square, false)?;
        }
    }
    let rho = c.s.ext(t, crate::spv::glsl::U_MAX, &length)?;
    let bits = log_lod(&mut c.s, rho)?;
    let lod = float(&mut c.s, bits)?;
    let tail = c.s.label();
    c.s.b.branch(merge)?;
    c.s.b.begin_block(Some(merge))?;
    let zero = fc(&mut c.s, 0.0);
    Ok(c.s.b.phi(c.s.t.f32, None, [(lod, tail), (zero, head)])?)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn evaluate(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    sampler: Option<&Sampler>,
    addr: &[Word],
    xy: [Word; 2],
    q: Option<Quad>,
    unorm: bool,
    go: Word,
) -> CResult<[Word; 4]> {
    evaluate_backend(c, o, op, r, sampler, addr, xy, q, unorm, go, None)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn evaluate_native(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    sampler: Option<&Sampler>,
    addr: &[Word],
    xy: [Word; 2],
    q: Option<Quad>,
    unorm: bool,
    go: Word,
    image: native::FetchImage,
) -> CResult<[Word; 4]> {
    // Native admission guarantees that every selected texel is in mip zero;
    // other guest levels may exist, but are never fetched by this operation.
    evaluate_backend(c, o, op, r, sampler, addr, xy, q, unorm, go, Some(image))
}

#[allow(clippy::too_many_arguments)]
fn evaluate_backend(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    sampler: Option<&Sampler>,
    addr: &[Word],
    xy: [Word; 2],
    q: Option<Quad>,
    unorm: bool,
    go: Word,
    image: Option<native::FetchImage>,
) -> CResult<[Word; 4]> {
    if image.is_some() {
        c.s.shape.hybrid_samples += 1;
    } else {
        c.s.shape.software_samples += 1;
    }
    let t = c.s.t.u32;
    let zero = c.s.u32c(0);
    let s = sampler
        .map(|s| Modes::decode(s.words()))
        .transpose()
        .map_err(|why| crate::CompileError::Abi {
            offset: Some(o),
            error: crate::AbiError::Unsupported(why),
        })?;
    let integer = matches!(r.desc.num_format(), 4 | 5);
    if let Some(s) = s {
        if integer && ((!op.gather && (s.xy.contains(&1) || s.mip == 2)) || op.compare) {
            return Err(crate::CompileError::Abi {
                offset: Some(o),
                error: crate::AbiError::Unsupported(
                    "linear/comparison sampling of an integer image",
                ),
            });
        }
    }
    let mut raw = fc(&mut c.s, 0.0);
    if !op.load {
        for v in xy {
            finite(c, o, v, go)?;
        }
        if let Some(q) = q {
            let partial = not(&mut c.s, q.complete)?;
            let bad = and(&mut c.s, go, partial)?;
            c.fault_stop(Fault::ImageQuad, o, bad)?;
            raw = implicit_lod(c, o, r, q.xy, unorm || s.unwrap().unnormalized, go)?;
        }
        if op.gradient {
            raw = advanced::gradient_lod(c, o, op, r, addr, unorm || s.unwrap().unnormalized, go)?;
        }
        if op.bias {
            let b = finite(c, o, addr[usize::from(op.offset)], go)?;
            raw = fop(&mut c.s, Op::FAdd, raw, b)?;
        }
        if op.lod {
            raw = finite(c, o, *addr.last().unwrap(), go)?;
        }
        if !op.lod && !op.zero {
            let b = sampler.unwrap().parameter(c, o, 6)?;
            let b = float(&mut c.s, b)?;
            raw = fop(&mut c.s, Op::FAdd, raw, b)?;
        }
    }
    if op.clamp {
        let min = finite(c, o, *addr.last().unwrap(), go)?;
        raw = c.s.ext(c.s.t.f32, 40, &[raw, min])?;
    }
    let clamped = if s.is_some() {
        clamp(c, o, r, sampler.unwrap(), raw)?
    } else {
        raw
    };
    if op.query {
        return Ok([
            c.s.op1(Op::Bitcast, t, clamped)?,
            c.s.op1(Op::Bitcast, t, raw)?,
            zero,
            zero,
        ]);
    }
    let single_level = (!op.load && (op.zero || s.unwrap().mip == 0)) || r.desc.last_level() == 0;
    let interpolate_mips = !op.load && !op.gather && !single_level && s.unwrap().mip == 2;
    let (l0, l1, mw) = if op.load {
        let l = if op.lod { *addr.last().unwrap() } else { zero };
        (l, l, zero)
    } else {
        let s = s.unwrap();
        if op.zero || s.mip == 0 {
            (zero, zero, zero)
        } else if s.mip == 1 || op.gather {
            let half = fc(&mut c.s, 0.5);
            let round = if s.preclamp {
                let v = fop(&mut c.s, Op::FAdd, raw, half)?;
                clamp(c, o, r, sampler.unwrap(), v)?
            } else {
                fop(&mut c.s, Op::FAdd, clamped, half)?
            };
            let l = c.s.op1(Op::ConvertFToU, t, round)?;
            (l, l, zero)
        } else {
            let floor = c.s.ext(c.s.t.f32, crate::spv::glsl::FLOOR, &[clamped])?;
            let l = c.s.op1(Op::ConvertFToU, t, floor)?;
            let one = c.s.u32c(1);
            let next = c.s.add(t, l, one)?;
            let last = c.s.u32c(r.desc.last_level());
            let next = c.s.ext(t, crate::spv::glsl::U_MIN, &[next, last])?;
            let frac = fop(&mut c.s, Op::FSub, clamped, floor)?;
            let w = weight(&mut c.s, frac, s.disable_lsb_ceil)?;
            (l, next, w)
        }
    };
    let linear = if let Some(s) = s {
        if s.xy[0] == s.xy[1] {
            c.s.boolc(s.xy[0] == 1)
        } else {
            let z = fc(&mut c.s, 0.0);
            let min = c.s.cmp(Op::FOrdGreaterThan, clamped, z)?;
            let (a, b) = (c.s.boolc(s.xy[1] == 1), c.s.boolc(s.xy[0] == 1));
            c.s.select(c.s.t.bool, min, a, b)?
        }
    } else {
        c.s.boolc(false)
    };
    let (one, z) = (c.s.u32c(1f32.to_bits()), c.s.u32c(0));
    let w0 = c.s.cmp(Op::INotEqual, mw, one)?;
    let w1 = c.s.cmp(Op::INotEqual, mw, z)?;
    // Only levels l0 and l1 are ever selected. Each selected slot runs the same
    // body with its level as data: a static level when the image has only one.
    let top = if single_level { 0 } else { r.desc.last_level() };
    let top_c = c.s.u32c(top);
    let slots: &[(Word, Word)] = if interpolate_mips {
        &[(l0, w0), (l1, w1)]
    } else {
        &[(l0, w0)]
    };
    let mut selected = Vec::new();
    let mut levels = Vec::new();
    for &(l, w) in slots {
        let within = c.s.cmp(Op::ULessThanEqual, l, top_c)?;
        selected.push(and(&mut c.s, within, w)?);
        levels.push(if top == 0 {
            Level::Static(0)
        } else {
            // Unselected slots still read their level record: keep it in range.
            Level::Dynamic(c.s.ext(t, crate::spv::glsl::U_MIN, &[l, top_c])?)
        });
    }
    let got = sample_levels(
        c, o, op, r, s, &levels, &selected, addr, xy, unorm, linear, go, image,
    )?;
    let mut values = [[zero; 4]; 2];
    for (j, got) in got.iter().enumerate() {
        for k in 0..4 {
            values[j][k] = c.s.select(t, selected[j], got[k], zero)?;
        }
    }
    if !interpolate_mips {
        return Ok(values[0]);
    }
    let mut result = [zero; 4];
    for k in 0..4 {
        result[k] = lerp(&mut c.s, values[0][k], values[1][k], mw)?;
    }
    Ok(result)
}

/// The mip level whose record a texel access reads.
#[derive(Clone, Copy, Debug)]
pub(super) enum Level {
    /// A level known at translation time.
    Static(u32),
    /// A level index (u32) at most the resource's LAST_LEVEL, read at run time.
    Dynamic(Word),
}

/// Word `k` of `level`'s parameter record (`Resource::level_parameter`).
pub(super) fn level_word(
    c: &mut Ctx,
    o: usize,
    r: &Resource,
    level: Level,
    k: usize,
) -> CResult<Word> {
    match level {
        Level::Static(l) => r.parameter(c, o, r.level_parameter(l) + k),
        Level::Dynamic(index) => {
            let values: Vec<u32> = (0..=r.desc.last_level())
                .map(|l| r.parameters[r.level_parameter(l) + k])
                .collect();
            c.image_parameter_indexed(
                o,
                r.parameter_base + r.level_parameter(0) + k,
                index,
                r.level_parameter(1) - r.level_parameter(0),
                &values,
            )
        }
    }
}

/// Words `k` and `k + 1` of `level`'s record as a u64.
pub(super) fn level_word64(
    c: &mut Ctx,
    o: usize,
    r: &Resource,
    level: Level,
    k: usize,
) -> CResult<Word> {
    let lo = level_word(c, o, r, level, k)?;
    let hi = level_word(c, o, r, level, k + 1)?;
    Ok(c.s.pack(lo, hi)?)
}

/// Run `body` for iterations 0..n (u32 index) in one structured loop that is not
/// unrolled, so the body is emitted once; a single iteration is emitted inline.
fn counted_loop(
    c: &mut Ctx,
    n: u32,
    mut body: impl FnMut(&mut Ctx, Word) -> CResult<()>,
) -> CResult<()> {
    let t = c.s.t.u32;
    let zero = c.s.u32c(0);
    if n == 1 {
        return body(c, zero);
    }
    let pre = c.s.label();
    let (header, inner, cont, done, next) =
        (c.s.b.id(), c.s.b.id(), c.s.b.id(), c.s.b.id(), c.s.b.id());
    c.s.b.branch(header)?;
    c.s.b.begin_block(Some(header))?;
    let it = c.s.b.phi(t, None, [(zero, pre), (next, cont)])?;
    let count = c.s.u32c(n);
    let more = c.s.cmp(Op::ULessThan, it, count)?;
    c.s.b
        .loop_merge(done, cont, rspirv::spirv::LoopControl::DONT_UNROLL, [])?;
    c.s.b.branch_conditional(more, inner, done, [])?;
    c.s.b.begin_block(Some(inner))?;
    body(c, it)?;
    c.s.b.branch(cont)?;
    c.s.b.begin_block(Some(cont))?;
    let one = c.s.u32c(1);
    c.s.b.i_add(t, Some(next), it, one)?;
    c.s.b.branch(header)?;
    c.s.b.begin_block(Some(done))?;
    Ok(())
}

/// Whether a level reads its 2x2 (or 1x2) footprint: bilinear sampling, and
/// every gather, which returns the four texels unweighted.
fn may_linear(op: Operation, s: Option<Modes>) -> bool {
    op.gather || (!op.load && s.is_some_and(|s| s.xy.contains(&1)))
}

/// Every tap of every level slot: one body, run in a loop over (slot, tap) in the
/// order the taps were read before (slot 0 = l0 first, taps 0..3), so the first
/// memory fault and every reported value are the same. Returns each slot's
/// filtered (or point) value.
#[allow(clippy::too_many_arguments)]
fn sample_levels(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    s: Option<Modes>,
    levels: &[Level],
    selected: &[Word],
    addr: &[Word],
    xy: [Word; 2],
    unorm: bool,
    linear: Word,
    go: Word,
    image: Option<native::FetchImage>,
) -> CResult<Vec<[Word; 4]>> {
    let t = c.s.t.u32;
    let may_linear = may_linear(op, s);
    let dimensions = if r.desc.rsrc_type() == 8 { 1 } else { 2 };
    let taps: u32 = if may_linear { 1 << dimensions } else { 1 };
    let n = levels.len() as u32 * taps;
    if image.is_none() {
        c.s.shape.software_levels += levels.len();
        c.s.shape.software_taps += 1;
    }
    let body = |c: &mut Ctx, it: Word| -> CResult<([Word; 4], [Word; 2])> {
        let (level, chosen) = if levels.len() == 1 {
            (levels[0], selected[0])
        } else {
            let sh = c.s.u32c(taps.trailing_zeros());
            let slot = c.s.shr(t, it, sh)?;
            let zero = c.s.u32c(0);
            let second = c.s.cmp(Op::INotEqual, slot, zero)?;
            let level = match (levels[0], levels[1]) {
                (Level::Dynamic(a), Level::Dynamic(b)) => {
                    Level::Dynamic(c.s.select(t, second, b, a)?)
                }
                _ => unreachable!("two level slots are dynamic"),
            };
            (
                level,
                c.s.select(c.s.t.bool, second, selected[1], selected[0])?,
            )
        };
        let lg = and(&mut c.s, go, chosen)?;
        let tap = if n == 1 {
            Tap::Const(0)
        } else {
            let mask = c.s.u32c(taps - 1);
            Tap::Dynamic(c.s.and(t, it, mask)?)
        };
        level_sample(
            c, o, op, r, s, level, tap, addr, xy, unorm, linear, lg, image,
        )
    };
    if n == 1 {
        let zero = c.s.u32c(0);
        let (got, _) = body(c, zero)?;
        return Ok(vec![got]);
    }
    // Each iteration's texel (4 words) and its slot's weights (2 words, after the
    // texels), in a private array: values computed in the loop do not dominate after it.
    let words = n * 4 + levels.len() as u32 * 2;
    let length = c.s.u32c(words);
    let array = c.s.b.type_array(t, length);
    let results = c.s.global(array, rspirv::spirv::StorageClass::Private);
    let ptr =
        c.s.b
            .type_pointer(None, rspirv::spirv::StorageClass::Private, t);
    counted_loop(c, n, |c, it| {
        let (got, weights) = body(c, it)?;
        let four = c.s.u32c(4);
        let first = c.s.op2(Op::IMul, t, it, four)?;
        for (k, v) in got.into_iter().enumerate() {
            let kc = c.s.u32c(k as u32);
            let at = c.s.add(t, first, kc)?;
            let p = c.s.b.access_chain(ptr, None, results, [at])?;
            c.s.store(p, v)?;
        }
        let sh = c.s.u32c(taps.trailing_zeros());
        let slot = c.s.shr(t, it, sh)?;
        let two = c.s.u32c(2);
        let slot = c.s.op2(Op::IMul, t, slot, two)?;
        let base = c.s.u32c(n * 4);
        let slot = c.s.add(t, slot, base)?;
        for (k, w) in weights.into_iter().enumerate() {
            let kc = c.s.u32c(k as u32);
            let at = c.s.add(t, slot, kc)?;
            let p = c.s.b.access_chain(ptr, None, results, [at])?;
            c.s.store(p, w)?;
        }
        Ok(())
    })?;
    let load = |c: &mut Ctx, at: u32| -> CResult<Word> {
        let at = c.s.u32c(at);
        let p = c.s.b.access_chain(ptr, None, results, [at])?;
        Ok(c.s.load(t, p)?)
    };
    let mut out = Vec::new();
    for j in 0..levels.len() as u32 {
        let mut texels = [[0; 4]; 4];
        for tap in 0..taps {
            for k in 0..4 {
                texels[tap as usize][k] = load(c, ((j * taps + tap) * 4) + k as u32)?;
            }
        }
        let weights = [load(c, n * 4 + j * 2)?, load(c, n * 4 + j * 2 + 1)?];
        out.push(filter(c, op, texels, weights, may_linear, dimensions)?);
    }
    Ok(out)
}

/// The bilinear (or point) combination of a level's taps, as the hardware orders it.
/// A gather returns its component of the four taps instead.
fn filter(
    c: &mut Ctx,
    op: Operation,
    taps: [[Word; 4]; 4],
    weights: [Word; 2],
    may_linear: bool,
    dimensions: usize,
) -> CResult<[Word; 4]> {
    if op.gather {
        // GFX7 / Vulkan gather order: (x,y+1), (x+1,y+1), (x+1,y), (x,y).
        // Gathers are admitted only for 2D resources, so all four taps exist.
        debug_assert_eq!(dimensions, 2, "gather reads a 2D footprint");
        let component = if op.compare { 0 } else { op.component };
        return Ok([
            taps[2][component],
            taps[3][component],
            taps[1][component],
            taps[0][component],
        ]);
    }
    if !may_linear {
        return Ok(taps[0]);
    }
    let mut out = [0; 4];
    for (k, v) in out.iter_mut().enumerate() {
        let a = lerp(&mut c.s, taps[0][k], taps[1][k], weights[0])?;
        if dimensions == 1 {
            *v = a;
            continue;
        }
        let b = lerp(&mut c.s, taps[2][k], taps[3][k], weights[0])?;
        *v = lerp(&mut c.s, a, b, weights[1])?;
    }
    Ok(out)
}

/// Which tap of a level a body reads.
#[derive(Clone, Copy)]
enum Tap {
    Const(u32),
    Dynamic(Word),
}

pub(super) fn clamp(
    c: &mut Ctx,
    o: usize,
    r: &Resource,
    sampler: &Sampler,
    v: Word,
) -> CResult<Word> {
    let tmin = r.parameter(c, o, r.raw.len() + 2)?;
    let min = sampler.parameter(c, o, 4)?;
    let max = sampler.parameter(c, o, 5)?;
    let tmin = float(&mut c.s, tmin)?;
    let min = float(&mut c.s, min)?;
    let max = float(&mut c.s, max)?;
    let lo =
        c.s.ext(c.s.t.f32, crate::spv::glsl::FCLAMP, &[tmin, min, max])?;
    let v =
        c.s.ext(c.s.t.f32, crate::spv::glsl::FCLAMP, &[v, lo, max])?;
    let z = fc(&mut c.s, 0.0);
    let last = fc(&mut c.s, r.desc.last_level() as f32);
    Ok(c.s.ext(c.s.t.f32, crate::spv::glsl::FCLAMP, &[v, z, last])?)
}

pub(super) fn map_texel(s: &mut Spv, x: Word, size: Word, mode: u32) -> R<(Word, Word)> {
    let z = s.i32c(0);
    let n = s.as_i32(size)?;
    let one = s.i32c(1);
    let last = s.sub(s.t.i32, n, one)?;
    let t = s.t.i32;
    let low = s.cmp(Op::SGreaterThanEqual, x, z)?;
    let high = s.cmp(Op::SLessThan, x, n)?;
    let inside = and(s, low, high)?;
    let v = match mode {
        0 => s.op2(Op::SMod, t, x, n)?,
        1 => {
            let two = s.i32c(2);
            let nn = s.op2(Op::IMul, t, n, two)?;
            let a = s.op2(Op::SMod, t, x, nn)?;
            let first = s.cmp(Op::SLessThan, a, n)?;
            let last = s.sub(t, nn, one)?;
            let flip = s.sub(t, last, a)?;
            s.select(t, first, a, flip)?
        }
        _ => {
            let a = s.select(t, low, x, z)?;
            s.select(t, high, a, last)?
        }
    };
    let inside = if matches!(mode, 0..=3) {
        s.boolc(true)
    } else {
        inside
    };
    Ok((s.as_u32(v)?, inside))
}

/// One tap of `level`: its coordinate set-up (scaled, wrapped and weighted as
/// before) and texel. Returns the tap's value and the level's two weights.
#[allow(clippy::too_many_arguments)]
fn level_sample(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    s: Option<Modes>,
    level: Level,
    tap: Tap,
    addr: &[Word],
    xy: [Word; 2],
    unorm: bool,
    linear: Word,
    go: Word,
    image: Option<native::FetchImage>,
) -> CResult<([Word; 4], [Word; 2])> {
    let linear = if op.gather { c.s.boolc(true) } else { linear };
    let t = c.s.t.u32;
    let may_linear = may_linear(op, s);
    let size = [
        level_word(c, o, r, level, 0)?,
        level_word(c, o, r, level, 1)?,
    ];
    let dimensions = if r.desc.rsrc_type() == 8 { 1 } else { 2 };
    let mut base = [c.s.i32c(0); 2];
    let mut weights = [c.s.u32c(0); 2];
    for k in 0..dimensions {
        if op.load {
            base[k] = c.s.as_i32(xy[k])?;
            continue;
        }
        let s = s.unwrap();
        let mode = s.clamp[k];
        let mut v = finite(c, o, xy[k], go)?;
        if !(unorm || s.unnormalized) {
            let scale = c.s.op1(Op::ConvertUToF, c.s.t.f32, size[k])?;
            v = fop(&mut c.s, Op::FMul, v, scale)?;
        }
        let bits = c.s.op1(Op::Bitcast, t, v)?;
        v = finite(c, o, bits, go)?;
        if op.offset {
            let sh = c.s.u32c((26 - 8 * k) as u32);
            let shifted = c.s.shl(t, addr[0], sh)?;
            let signed = c.s.as_i32(shifted)?;
            let sh26 = c.s.u32c(26);
            let off = c.s.sar(c.s.t.i32, signed, sh26)?;
            let off = c.s.op1(Op::ConvertSToF, c.s.t.f32, off)?;
            v = fop(&mut c.s, Op::FAdd, v, off)?;
        }
        if matches!(mode, 3 | 5 | 7) {
            let bits = c.s.op1(Op::Bitcast, t, v)?;
            let mask = c.s.u32c(0x7fff_ffff);
            let abs = c.s.and(t, bits, mask)?;
            v = float(&mut c.s, abs)?;
        }
        if matches!(mode, 4 | 5) {
            let z = fc(&mut c.s, 0.0);
            let n = c.s.op1(Op::ConvertUToF, c.s.t.f32, size[k])?;
            v = c.s.ext(c.s.t.f32, crate::spv::glsl::FCLAMP, &[v, z, n])?;
        }
        // GFX6/7 integer gather forces point coordinate selection. Mesa's
        // lower_gather4_integer subtracts half a texel when translating API
        // gathers to GCN; here the GCN input is already the hardware input.
        if may_linear && !(op.gather && matches!(r.desc.num_format(), 4 | 5)) {
            let half = fc(&mut c.s, 0.5);
            let shifted = fop(&mut c.s, Op::FSub, v, half)?;
            v = c.s.select(c.s.t.f32, linear, shifted, v)?;
        }
        let floor = c.s.ext(c.s.t.f32, crate::spv::glsl::FLOOR, &[v])?;
        base[k] = c.s.op1(Op::ConvertFToS, c.s.t.i32, floor)?;
        if may_linear {
            let frac = fop(&mut c.s, Op::FSub, v, floor)?;
            let w = weight(&mut c.s, frac, s.disable_lsb_ceil)?;
            let zero = c.s.u32c(0);
            weights[k] = c.s.select(t, linear, w, zero)?;
        }
    }
    let mut active = go;
    let mut inside = c.s.boolc(true);
    let mut coord = [0; 2];
    for k in 0..2 {
        // Tap bit k selects the second texel along axis k; its weight must not
        // make that texel's contribution vanish.
        let (step, unwanted) = match tap {
            Tap::Const(tap) => {
                let step = (tap >> k) & 1;
                (
                    c.s.i32c(step as i32),
                    c.s.u32c(if step == 0 { 1f32.to_bits() } else { 0 }),
                )
            }
            Tap::Dynamic(tap) => {
                let sh = c.s.u32c(k as u32);
                let bit = c.s.shr(t, tap, sh)?;
                let one = c.s.u32c(1);
                let bit = c.s.and(t, bit, one)?;
                let zero = c.s.u32c(0);
                let first = c.s.cmp(Op::IEqual, bit, zero)?;
                let unit = c.s.u32c(1f32.to_bits());
                (c.s.as_i32(bit)?, c.s.select(t, first, unit, zero)?)
            }
        };
        let weight_nonzero = c.s.cmp(Op::INotEqual, weights[k], unwanted)?;
        // A gather returns every tap, whatever its filter weight.
        if !op.gather {
            active = and(&mut c.s, active, weight_nonzero)?;
        }
        let x = c.s.add(c.s.t.i32, base[k], step)?;
        let mode = if k == 1 && r.desc.rsrc_type() == 8 {
            2
        } else {
            s.map_or(6, |s| s.clamp[k])
        };
        let (x, mut inrange) = map_texel(&mut c.s, x, size[k], mode)?;
        if !op.load && matches!(mode, 4 | 5) {
            let yes = c.s.boolc(true);
            inrange = c.s.select(c.s.t.bool, linear, inrange, yes)?;
        }
        coord[k] = x;
        inside = and(&mut c.s, inside, inrange)?;
    }
    let mut got = texel(
        c,
        o,
        r,
        level,
        coord,
        inside,
        s.map_or(0, |s| s.border),
        active,
        op.load,
        image,
    )?;
    if op.compare {
        let reference = finite(
            c,
            o,
            addr[usize::from(op.offset) + usize::from(op.bias)],
            active,
        )?;
        let depth = float(&mut c.s, got[if op.gather { op.component } else { 0 }])?;
        let func = s.unwrap().compare;
        let pass = match func {
            0 => c.s.boolc(false),
            7 => c.s.boolc(true),
            f => c.s.cmp(
                [
                    Op::FOrdLessThan,
                    Op::FOrdEqual,
                    Op::FOrdLessThanEqual,
                    Op::FOrdGreaterThan,
                    Op::FUnordNotEqual,
                    Op::FOrdGreaterThanEqual,
                ][(f - 1) as usize],
                reference,
                depth,
            )?,
        };
        let (one, zero) = (c.s.u32c(1f32.to_bits()), c.s.u32c(0));
        got[0] = c.s.select(t, pass, one, zero)?;
    }
    Ok((got, weights))
}

#[allow(clippy::too_many_arguments)]
fn texel(
    c: &mut Ctx,
    o: usize,
    r: &Resource,
    level: Level,
    xy: [Word; 2],
    inside: Word,
    border: u32,
    go: Word,
    load: bool,
    image: Option<native::FetchImage>,
) -> CResult<[Word; 4]> {
    let t = c.s.t.u32;
    let z = c.s.u32c(0);
    let integer = matches!(r.desc.num_format(), 4 | 5);
    let one = c.s.u32c(if integer { 1 } else { 1f32.to_bits() });
    let read = and(&mut c.s, go, inside)?;
    let mut raw = if let Some(image) = image {
        native::fetch(c, r, image, xy, read)?
    } else {
        let offset = address::Plan::emit(c, o, r, level, xy[0], xy[1])?;
        let wide = c.s.u64();
        let base = level_word64(c, o, r, level, 2)?;
        let va = c.s.add(wide, base, offset)?;
        mem::image_components(c, o, va, r.bits, r.components, r.desc.num_format(), read)?
    };
    for (k, v) in raw.iter_mut().enumerate() {
        let b = if border == 2 || (border == 1 && k == 3) {
            one
        } else {
            z
        };
        *v = c.s.select(t, inside, *v, b)?;
    }
    let mut got = [z; 4];
    for (k, sel) in r.desc.dst_sel().into_iter().enumerate() {
        got[k] = match sel {
            0 => z,
            1 => one,
            v => raw[(v - 4) as usize],
        };
        if load {
            got[k] = c.s.select(t, inside, got[k], z)?;
        }
    }
    Ok(got)
}
