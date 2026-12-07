// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Floating-point building blocks on `u32` bit patterns (chapter 09, "Host
//! floating-point arithmetic"; `docs/research/s21-metal-float.md`).
//!
//! The host (MEASURED on M5 Pro / MoltenVK 1.4.2, S21) flushes f32 denormals on input and
//! output whatever the module declares, returns a canonical NaN from arithmetic, and gives
//! `0 * -1 = +0`. So nothing here relies on host float behaviour where GCN differs:
//!
//! * MODE input flushing, output flushing and the NaN rule are applied on bits around
//!   every native operation ([`out`]); the NaN rule is `gcn::interp`'s (`interp/fp.rs`):
//!   the first NaN operand, quieted, else [`DEFAULT_NAN`]. With [`NanMode::Host`] the NaN
//!   rule is skipped: a named deviation.
//! * The sign of a zero or flushed result of a multiplication or an addition is set from
//!   the operands ([`mul`], [`add`]).
//! * Compares, minimum and maximum, half-precision conversions, `ldexp` and `frexp` are
//!   integer code: exact by construction.
//! * Where MODE keeps f32 denormals, addition and multiplication go through an integer
//!   IEEE implementation ([`soft_mul`], [`soft_add`], ported from S21's `soft.glsl`, which
//!   was bit-exact against the CPU on 262 144 random pairs), behind a guard that takes it
//!   only for denormal operands or tiny results.

use rspirv::spirv::{Decoration, Op, Word};

use crate::spv::{glsl, Spv};
use crate::NanMode;

#[cfg(test)]
#[path = "fp_tests.rs"]
mod tests;

type R<T> = Result<T, rspirv::dr::Error>;

/// The NaN `gcn::interp` produces from non-NaN operands (`V_DIV_FIXUP_F32`'s `0/0`).
pub(crate) const DEFAULT_NAN: u32 = 0xffc0_0000;
const SIGN: u32 = 0x8000_0000;
const ABS: u32 = 0x7fff_ffff;
const INF: u32 = 0x7f80_0000;

/// The single-precision fields of MODE (guide table 3.3), as `gcn::interp::fp::Mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mode {
    /// FP_ROUND[1:0].
    pub round: u32,
    /// Flush denormal inputs (FP_DENORM[1:0] = 0 or 2).
    pub flush_in: bool,
    /// Flush denormal outputs (FP_DENORM[1:0] = 0 or 1).
    pub flush_out: bool,
    /// DX10_CLAMP.
    pub dx10_clamp: bool,
    /// IEEE.
    pub ieee: bool,
}

impl Mode {
    pub fn of(mode: u32) -> Mode {
        let d = mode >> 4 & 3;
        Mode {
            round: mode & 3,
            flush_in: d == 0 || d == 2,
            flush_out: d == 0 || d == 1,
            dx10_clamp: mode >> 8 & 1 == 1,
            ieee: mode >> 9 & 1 == 1,
        }
    }

    /// Both directions flush: the host's own behaviour, so native operations are used.
    pub fn native(&self) -> bool {
        self.flush_in && self.flush_out
    }
}

/// The float environment of one instruction.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Env {
    pub m: Mode,
    pub nan: NanMode,
}

fn k(s: &mut Spv, v: u32) -> Word {
    s.u32c(v)
}

fn and(s: &mut Spv, a: Word, v: u32) -> R<Word> {
    let (t, c) = (s.t.u32, k(s, v));
    s.and(t, a, c)
}

fn eqk(s: &mut Spv, a: Word, v: u32) -> R<Word> {
    let c = k(s, v);
    s.cmp(Op::IEqual, a, c)
}

fn band(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let t = s.t.bool;
    s.op2(Op::LogicalAnd, t, a, b)
}

fn bor(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let t = s.t.bool;
    s.op2(Op::LogicalOr, t, a, b)
}

fn bnot(s: &mut Spv, a: Word) -> R<Word> {
    let t = s.t.bool;
    s.op1(Op::LogicalNot, t, a)
}

fn sel(s: &mut Spv, c: Word, a: Word, b: Word) -> R<Word> {
    let t = s.t.u32;
    s.select(t, c, a, b)
}

pub(crate) fn is_nan(s: &mut Spv, x: Word) -> R<Word> {
    let a = and(s, x, ABS)?;
    let c = k(s, INF);
    s.cmp(Op::UGreaterThan, a, c)
}

pub(crate) fn is_snan(s: &mut Spv, x: Word) -> R<Word> {
    let n = is_nan(s, x)?;
    let q = and(s, x, 0x0040_0000)?;
    let z = eqk(s, q, 0)?;
    band(s, n, z)
}

pub(crate) fn is_inf(s: &mut Spv, x: Word) -> R<Word> {
    let a = and(s, x, ABS)?;
    eqk(s, a, INF)
}

pub(crate) fn is_zero(s: &mut Spv, x: Word) -> R<Word> {
    let a = and(s, x, ABS)?;
    eqk(s, a, 0)
}

/// Zero or denormal.
pub(crate) fn is_tiny(s: &mut Spv, x: Word) -> R<Word> {
    let e = and(s, x, INF)?;
    eqk(s, e, 0)
}

pub(crate) fn is_denorm(s: &mut Spv, x: Word) -> R<Word> {
    let t = is_tiny(s, x)?;
    let z = is_zero(s, x)?;
    let nz = bnot(s, z)?;
    band(s, t, nz)
}

/// Negative and not NaN (including -0).
pub(crate) fn is_neg(s: &mut Spv, x: Word) -> R<Word> {
    let sg = and(s, x, SIGN)?;
    let z = eqk(s, sg, 0)?;
    let neg = bnot(s, z)?;
    let n = is_nan(s, x)?;
    let nn = bnot(s, n)?;
    band(s, neg, nn)
}

pub(crate) fn sign(s: &mut Spv, x: Word) -> R<Word> {
    and(s, x, SIGN)
}

pub(crate) fn quiet(s: &mut Spv, x: Word) -> R<Word> {
    let (t, c) = (s.t.u32, k(s, 0x0040_0000));
    s.or(t, x, c)
}

/// A denormal becomes a zero of the same sign (`interp::fp::flush`).
pub(crate) fn flush(s: &mut Spv, x: Word) -> R<Word> {
    // Zero is already exactly its sign bit. Including it in this test removes
    // the redundant mantissa/nonzero test at every flushed input and output.
    let d = is_tiny(s, x)?;
    let sg = sign(s, x)?;
    sel(s, d, sg, x)
}

/// An input as the ALU sees it (`Mode::input`, as bits).
pub(crate) fn input(s: &mut Spv, e: Env, x: Word) -> R<Word> {
    if e.m.flush_in {
        flush(s, x)
    } else {
        Ok(x)
    }
}

/// Output flushing for a result that is not NaN-processed (`Mode::output_exact`).
pub(crate) fn output_exact(s: &mut Spv, e: Env, x: Word) -> R<Word> {
    if e.m.flush_out {
        flush(s, x)
    } else {
        Ok(x)
    }
}

/// The NaN rule and output flushing for a result `r` computed from `inputs` (bits as
/// the instruction gave them, after ABS/NEG): `Mode::output`.
pub(crate) fn out(s: &mut Spv, e: Env, r: Word, inputs: &[Word]) -> R<Word> {
    let f = output_exact(s, e, r)?;
    nan_out(s, e, r, f, inputs)
}

/// NaN selection with a separately established result for the non-NaN branch.
/// Native add/mul cores already flush with the correct zero sign, so their
/// callers can omit a redundant output flush.
pub(crate) fn nan_out(s: &mut Spv, e: Env, r: Word, f: Word, inputs: &[Word]) -> R<Word> {
    if e.nan == NanMode::Host {
        return Ok(f);
    }
    let mut pick = k(s, DEFAULT_NAN);
    for &x in inputs.iter().rev() {
        let n = is_nan(s, x)?;
        let q = quiet(s, x)?;
        pick = sel(s, n, q, pick)?;
    }
    let n = is_nan(s, r)?;
    sel(s, n, pick, f)
}

pub(crate) fn to_f(s: &mut Spv, x: Word) -> R<Word> {
    let t = s.t.f32;
    s.op1(Op::Bitcast, t, x)
}

pub(crate) fn to_u(s: &mut Spv, x: Word) -> R<Word> {
    let t = s.t.u32;
    s.op1(Op::Bitcast, t, x)
}

/// A native binary float operation on bits, not contracted with its neighbours.
pub(crate) fn native2(s: &mut Spv, op: Op, a: Word, b: Word) -> R<Word> {
    let (fa, fb) = (to_f(s, a)?, to_f(s, b)?);
    let t = s.t.f32;
    let r = s.op2(op, t, fa, fb)?;
    s.b.decorate(r, Decoration::NoContraction, []);
    to_u(s, r)
}

/// A native GLSL.std.450 float function on bits.
pub(crate) fn native_ext(s: &mut Spv, inst: u32, args: &[Word]) -> R<Word> {
    let mut fs = Vec::new();
    for &a in args {
        fs.push(to_f(s, a)?);
    }
    let t = s.t.f32;
    let r = s.ext(t, inst, &fs)?;
    s.b.decorate(r, Decoration::NoContraction, []);
    to_u(s, r)
}

/// `a * b` on operands that are not denormal (MODE flushes them): the host's product,
/// with a zero or tiny result given the sign of the exact product (the host returns +0
/// for `0 * -1`, S21) and flushed.
pub(crate) fn mul_flushed(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let r = native2(s, Op::FMul, a, b)?;
    let t = is_tiny(s, r)?;
    let ab = {
        let ty = s.t.u32;
        s.xor(ty, a, b)?
    };
    let sg = sign(s, ab)?;
    sel(s, t, sg, r)
}

/// `a + b` on operands that are not denormal: the host's sum, with a zero or tiny result
/// given IEEE's sign (`x + -x = +0` in round-to-nearest, `-0 + -0 = -0`, an underflow the
/// sign of the larger operand) and flushed.
pub(crate) fn add_flushed(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let (fa, fb) = (to_f(s, a)?, to_f(s, b)?);
    let sum = s.op2(Op::FAdd, s.t.f32, fa, fb)?;
    s.b.decorate(sum, Decoration::NoContraction, []);
    let r = to_u(s, sum)?;
    let t = is_tiny(s, r)?;
    // Both operands are normal or zero. Comparing a with -b determines the
    // exact sum's sign even when host FTZ loses it. Equal opposite magnitudes
    // cancel to +0; a&b supplies the remaining -0 + -0 case. No denormal or
    // NaN ordering is inferred from host comparisons. NaN results are repaired
    // by the caller, including opposite infinities.
    let neg_b = s.op1(Op::FNegate, s.t.f32, fb)?;
    let negative = s.op2(Op::FOrdLessThan, s.t.bool, fa, neg_b)?;
    let (sg, zero) = (s.u32c(SIGN), s.u32c(0));
    let sg = sel(s, negative, sg, zero)?;
    let ab = s.and(s.t.u32, a, b)?;
    let both_negative = sign(s, ab)?;
    let v = s.or(s.t.u32, sg, both_negative)?;
    sel(s, t, v, r)
}

/// Complete binary instruction, shared including input/output and NaN policy.
/// MODE 192 matches host denormal flushing, but S21 measured different NaN bits
/// and signed zero: these repairs cannot be removed merely because MODE flushes.
pub(crate) fn binary(s: &mut Spv, e: Env, name: &str, a: Word, b: Word) -> R<Word> {
    if s.float_mode == crate::FloatMode::Fast {
        return match name {
            "v_mul_f32" => native2(s, Op::FMul, a, b),
            "v_add_f32" => native2(s, Op::FAdd, a, b),
            "v_sub_f32" => native2(s, Op::FSub, a, b),
            "v_subrev_f32" => native2(s, Op::FSub, b, a),
            _ => unreachable!(),
        };
    }
    s.u32_helper(&format!("fp_{name}_{e:?}"), &[a, b], |s, p| {
        let (a, b) = (input(s, e, p[0])?, input(s, e, p[1])?);
        let r = match name {
            "v_mul_f32" => mul_body(s, e, a, b)?,
            "v_add_f32" => add_body(s, e, a, b)?,
            "v_sub_f32" => {
                let sign = s.u32c(SIGN);
                let b = s.xor(s.t.u32, b, sign)?;
                add_body(s, e, a, b)?
            }
            "v_subrev_f32" => {
                let sign = s.u32c(SIGN);
                let a = s.xor(s.t.u32, a, sign)?;
                add_body(s, e, b, a)?
            }
            _ => unreachable!(),
        };
        if e.m.native() {
            nan_out(s, e, r, r, p)
        } else {
            out(s, e, r, p)
        }
    })
}

/// `v_mad_f32` (`interp::valu`): `a * b` rounded and input-flushed, plus `c`; the NaN
/// rule over the three.
pub(crate) fn mad(s: &mut Spv, e: Env, a: Word, b: Word, c: Word) -> R<Word> {
    if s.float_mode == crate::FloatMode::Fast {
        // One native fused instruction is cheaper than two repaired roundings.
        return native_ext(s, glsl::FMA, &[a, b, c]);
    }
    if e.m.native() && s.positive_range(b).is_some() && s.positive_range(c).is_some() {
        if let Some(range) = positive_mad_range(s, a, b, c) {
            // Every operand, product and sum is positive normal and finite.
            // Neither host FTZ, zero signs nor NaN selection can change them.
            let r = s.u32_helper("fp_mad_positive_normal", &[a, b, c], |s, p| {
                let (x, y, z) = (to_f(s, p[0])?, to_f(s, p[1])?, to_f(s, p[2])?);
                let product = s.op2(Op::FMul, s.t.f32, x, y)?;
                s.b.decorate(product, Decoration::NoContraction, []);
                let r = s.op2(Op::FAdd, s.t.f32, product, z)?;
                s.b.decorate(r, Decoration::NoContraction, []);
                to_u(s, r)
            })?;
            s.record_positive_range(r, range);
            return Ok(r);
        }
        return s.u32_helper(&format!("fp_mad_positive_bc_{e:?}"), &[a, b, c], |s, p| {
            // b and c are finite positive normals, not merely uniform values.
            // Invalid inf*0 / inf+-inf cannot arise. Only a can supply a NaN.
            let x = input(s, e, p[0])?;
            let product = mul_flushed(s, x, p[1])?;
            let r = native2(s, Op::FAdd, product, p[2])?;
            let tiny = is_tiny(s, r)?;
            // A tiny sum requires a negative normal product cancelling c.
            // Equality cancels to +0; otherwise the larger magnitude wins.
            let magnitude = and(s, product, ABS)?;
            let negative = s.cmp(Op::UGreaterThan, magnitude, p[2])?;
            let (sign, zero) = (s.u32c(SIGN), s.u32c(0));
            let sign = sel(s, negative, sign, zero)?;
            let repaired = sel(s, tiny, sign, r)?;
            if e.nan == NanMode::Host {
                Ok(repaired)
            } else {
                let nan = is_nan(s, p[0])?;
                let quiet = quiet(s, p[0])?;
                sel(s, nan, quiet, repaired)
            }
        });
    }
    if e.m.native()
        && (s.known_u32(a) == Some(1f32.to_bits()) || s.known_u32(b) == Some(1f32.to_bits()))
    {
        // Multiplication by +1 is exact for every flushed input, including
        // signed zero and infinity. Keep the original order of NaN operands:
        // the omitted operand is a non-NaN constant, never a runtime assumption.
        let x = if s.known_u32(b) == Some(1f32.to_bits()) {
            a
        } else {
            b
        };
        return s.u32_helper(&format!("fp_mad_unit_{e:?}"), &[x, c], |s, p| {
            let (x, z) = (input(s, e, p[0])?, input(s, e, p[1])?);
            let r = add_flushed(s, x, z)?;
            nan_out(s, e, r, r, p)
        });
    }
    s.u32_helper(&format!("fp_mad_{e:?}"), &[a, b, c], |s, p| {
        mad_body(s, e, p[0], p[1], p[2])
    })
}

/// Outward-rounded bounds, including the separately rounded product. These are
/// proof bounds only, never replacement arithmetic or a fused evaluation.
fn positive_mad_range(s: &Spv, a: Word, b: Word, c: Word) -> Option<(f32, f32)> {
    fn outward(lo: f64, hi: f64) -> Option<(f32, f32)> {
        if lo < f32::MIN_POSITIVE as f64 || hi > f32::MAX as f64 {
            return None;
        }
        let (l, h) = (lo as f32, hi as f32);
        let l = if l as f64 > lo {
            f32::from_bits(l.to_bits() - 1)
        } else {
            l
        };
        let h = if (h as f64) < hi {
            f32::from_bits(h.to_bits() + 1)
        } else {
            h
        };
        Some((l, h))
    }
    let ((al, ah), (bl, bh), (cl, ch)) = (
        s.positive_range(a)?,
        s.positive_range(b)?,
        s.positive_range(c)?,
    );
    let (pl, ph) = outward(al as f64 * bl as f64, ah as f64 * bh as f64)?;
    outward(pl as f64 + cl as f64, ph as f64 + ch as f64)
}

fn mad_body(s: &mut Spv, e: Env, a: Word, b: Word, c: Word) -> R<Word> {
    if e.m.native() {
        // Classify all three arbitrary inputs together. Vector integer selects
        // express FTZ exactly while sharing the absolute values with NaN repair.
        let ty = s.b.type_vector(s.t.u32, 3);
        let bt = s.b.type_vector(s.t.bool, 3);
        let splat = |s: &mut Spv, x| {
            let x = s.u32c(x);
            s.b.constant_composite(ty, [x; 3])
        };
        let raw = s.b.composite_construct(ty, None, [a, b, c])?;
        let abs = splat(s, ABS);
        let abs = s.and(ty, raw, abs)?;
        let minimum = splat(s, 0x0080_0000);
        let tiny = s.op2(Op::ULessThan, bt, abs, minimum)?;
        let sign = splat(s, SIGN);
        let sign = s.and(ty, raw, sign)?;
        let flushed = s.select(ty, tiny, sign, raw)?;
        let mut inputs = [0; 3];
        for (k, x) in inputs.iter_mut().enumerate() {
            *x = s.b.composite_extract(s.t.u32, None, flushed, [k as u32])?;
        }
        let product = mul_flushed(s, inputs[0], inputs[1])?;
        let r = add_flushed(s, product, inputs[2])?;
        if e.nan == NanMode::Host {
            return Ok(r);
        }
        let infinity = splat(s, INF);
        let nan = s.op2(Op::UGreaterThan, bt, abs, infinity)?;
        let rn = is_nan(s, r)?;
        let default = s.u32c(DEFAULT_NAN);
        let mut result = sel(s, rn, default, r)?;
        for (k, x) in [a, b, c].into_iter().enumerate().rev() {
            let n = s.b.composite_extract(s.t.bool, None, nan, [k as u32])?;
            let q = quiet(s, x)?;
            result = sel(s, n, q, result)?;
        }
        return Ok(result);
    }
    let (x, y, z) = (input(s, e, a)?, input(s, e, b)?, input(s, e, c)?);
    let p = mul_body(s, e, x, y)?;
    // The native core already flushes its result with the correct sign.
    let p = if e.m.native() { p } else { input(s, e, p)? };
    let r = add_body(s, e, p, z)?;
    if e.m.native() {
        nan_out(s, e, r, r, &[a, b, c])
    } else {
        out(s, e, r, &[a, b, c])
    }
}

/// `a * b` of flushed inputs: native where MODE flushes, else integer IEEE behind a
/// guard (denormal operand or tiny result).
pub(crate) fn mul(s: &mut Spv, e: Env, a: Word, b: Word) -> R<Word> {
    // Only native() selects this core calculation. Input/output flushing and
    // NaN policy are applied by callers, or by mad's fully keyed environment.
    s.u32_helper(
        if e.m.native() {
            "fp_mul_native"
        } else {
            "fp_mul_soft"
        },
        &[a, b],
        |s, p| mul_body(s, e, p[0], p[1]),
    )
}

fn mul_body(s: &mut Spv, e: Env, a: Word, b: Word) -> R<Word> {
    if e.m.native() {
        return mul_flushed(s, a, b);
    }
    let fast = native2(s, Op::FMul, a, b)?;
    let slow_needed = slow_case(s, &[a, b], fast)?;
    let u32 = s.t.u32;
    s.guarded(u32, slow_needed, fast, |s| soft_mul(s, a, b))
}

fn add_body(s: &mut Spv, e: Env, a: Word, b: Word) -> R<Word> {
    if e.m.native() {
        return add_flushed(s, a, b);
    }
    let fast = native2(s, Op::FAdd, a, b)?;
    let slow_needed = slow_case(s, &[a, b], fast)?;
    let u32 = s.t.u32;
    s.guarded(u32, slow_needed, fast, |s| soft_add(s, a, b))
}

/// Whether the host's result `fast` of `ops` may be wrong where denormals are kept: an
/// operand is denormal or the result is zero or denormal.
pub(crate) fn slow_case(s: &mut Spv, ops: &[Word], fast: Word) -> R<Word> {
    let mut c = is_tiny(s, fast)?;
    for &x in ops {
        let d = is_denorm(s, x)?;
        c = bor(s, c, d)?;
    }
    Ok(c)
}

/// `fma(a, b, c)` on operands that are not denormal (MODE flushes them): the host's fused
/// result, with a zero or tiny result given IEEE's sign and flushed. A tiny result means
/// the exact `a*b + c` is below the normal range, and its sign is decided exactly on
/// integers, never from another host float operation (which would flush again):
///
/// * a product that is exactly zero (an operand is zero) plus a zero `c`: `-0` only if
///   both are `-0` (round to nearest);
/// * `c` zero: the product's sign;
/// * product and `c` of the same sign: that sign;
/// * otherwise the sign of the larger magnitude, comparing `|a*b|` (a 48-bit integer
///   times a power of two) with `|c|` exactly; equal magnitudes cancel to `+0`.
pub(crate) fn fma_flushed(s: &mut Spv, a: Word, b: Word, c: Word) -> R<Word> {
    let u32 = s.t.u32;
    let r = native_ext(s, glsl::FMA, &[a, b, c])?;
    let tiny = is_tiny(s, r)?;
    let za = is_zero(s, a)?;
    let zb = is_zero(s, b)?;
    let pz = bor(s, za, zb)?;
    let zc = is_zero(s, c)?;
    let ab = s.xor(u32, a, b)?;
    let ps = sign(s, ab)?; // the product's sign
    let cs = sign(s, c)?;
    let both = s.and(u32, ps, cs)?; // -0 + -0
    let same = s.cmp(Op::IEqual, ps, cs)?;
    let (ab_gt, eq) = product_vs(s, a, b, c)?;
    let zero = k(s, 0);
    let larger = sel(s, ab_gt, ps, cs)?;
    let diff = sel(s, eq, zero, larger)?;
    let v = sel(s, same, cs, diff)?;
    let v = sel(s, zc, ps, v)?;
    let v = sel(s, pz, both, v)?;
    sel(s, tiny, v, r)
}

/// For non-zero normal `a`, `b`, `c`: whether `|a*b| > |c|` and whether they are equal,
/// exactly. With significands of 24 bits (leading 1 at bit 23) and biased exponents,
/// `|a*b| = ma*mb * 2^(ea+eb-300)` and `|c| = mc * 2^(ec-150)`; `ma*mb` lies in
/// `[2^46, 2^48)`. With `d = ec + 150 - ea - eb` the comparison is `ma*mb` against
/// `mc * 2^d`: for `d <= 22`, `mc * 2^d < 2^46` and the product is larger; for `d >= 25`,
/// `mc * 2^d >= 2^48` and `c` is larger; for `d` 23 or 24 both fit in 64 bits and are
/// compared as integers.
fn product_vs(s: &mut Spv, a: Word, b: Word, c: Word) -> R<(Word, Word)> {
    let u32 = s.t.u32;
    let i32 = s.t.i32;
    let (ea, ma) = unpack(s, a)?;
    let (eb, mb) = unpack(s, b)?;
    let (ec, mc) = unpack(s, c)?;
    let c150 = s.i32c(150);
    let d = s.op2(Op::IAdd, i32, ec, c150)?;
    let d = s.op2(Op::ISub, i32, d, ea)?;
    let d = s.op2(Op::ISub, i32, d, eb)?;
    let c22 = s.i32c(22);
    let c25 = s.i32c(25);
    let ab_big = s.cmp(Op::SLessThanEqual, d, c22)?;
    let c_big = s.cmp(Op::SGreaterThanEqual, d, c25)?;
    let st = s.b.type_struct([u32, u32]);
    let prod = s.op2(Op::UMulExtended, st, ma, mb)?;
    let lo = s.b.composite_extract(u32, None, prod, [0])?;
    let hi = s.b.composite_extract(u32, None, prod, [1])?;
    let p = s.pack(lo, hi)?;
    let u64 = s.u64();
    let c23 = s.i32c(23);
    let c24 = s.i32c(24);
    let dm = s.ext(i32, 45 /* SClamp */, &[d, c23, c24])?;
    let dm = s.as_u32(dm)?;
    let mc64 = s.op1(Op::UConvert, u64, mc)?;
    let dm64 = s.op1(Op::UConvert, u64, dm)?;
    let q = s.shl(u64, mc64, dm64)?;
    let gt = s.cmp(Op::UGreaterThan, p, q)?;
    let e = s.cmp(Op::IEqual, p, q)?;
    let mid = {
        let x = bor(s, ab_big, c_big)?;
        bnot(s, x)?
    };
    let gt = band(s, mid, gt)?;
    let ab_gt = bor(s, ab_big, gt)?;
    let eq = band(s, mid, e)?;
    Ok((ab_gt, eq))
}

// ---- IEEE order on bits ---------------------------------------------------------------

/// `a < b` as IEEE single precision (false with a NaN; `-0 == +0`), on integers.
pub(crate) fn lt(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let ka = key(s, a)?;
    let kb = key(s, b)?;
    let l = s.cmp(Op::ULessThan, ka, kb)?;
    let o = ordered_nonzero_pair(s, a, b)?;
    band(s, l, o)
}

/// `a == b` as IEEE single precision.
pub(crate) fn eq(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let e = s.cmp(Op::IEqual, a, b)?;
    let za = is_zero(s, a)?;
    let zb = is_zero(s, b)?;
    let z = band(s, za, zb)?;
    let e = bor(s, e, z)?;
    let na = is_nan(s, a)?;
    let nb = is_nan(s, b)?;
    let n = bor(s, na, nb)?;
    let nn = bnot(s, n)?;
    band(s, e, nn)
}

/// Neither is NaN and not both are zero.
fn ordered_nonzero_pair(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let na = is_nan(s, a)?;
    let nb = is_nan(s, b)?;
    let za = is_zero(s, a)?;
    let zb = is_zero(s, b)?;
    let z = band(s, za, zb)?;
    let x = bor(s, na, nb)?;
    let x = bor(s, x, z)?;
    bnot(s, x)
}

/// A key whose unsigned order is the order of the floats (for non-NaN, `-0 < +0`).
fn key(s: &mut Spv, x: Word) -> R<Word> {
    let u32 = s.t.u32;
    let neg = {
        let sg = sign(s, x)?;
        let z = eqk(s, sg, 0)?;
        bnot(s, z)?
    };
    let inv = s.not(u32, x)?;
    let c = k(s, SIGN);
    let pos = s.or(u32, x, c)?;
    sel(s, neg, inv, pos)
}

/// Whether either is NaN.
pub(crate) fn unordered(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let na = is_nan(s, a)?;
    let nb = is_nan(s, b)?;
    bor(s, na, nb)
}

/// `V_MIN_F32` without IEEE (`interp::fp::min`): a NaN operand gives the other one.
pub(crate) fn min(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let l = lt(s, a, b)?;
    let r = sel(s, l, a, b)?;
    let nb = is_nan(s, b)?;
    let r = sel(s, nb, a, r)?;
    let na = is_nan(s, a)?;
    sel(s, na, b, r)
}

/// `V_MAX_F32` without IEEE: `a >= b` picks `a`.
pub(crate) fn max(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let g = lt(s, b, a)?;
    let e = eq(s, a, b)?;
    let ge = bor(s, g, e)?;
    let r = sel(s, ge, a, b)?;
    let nb = is_nan(s, b)?;
    let r = sel(s, nb, a, r)?;
    let na = is_nan(s, a)?;
    sel(s, na, b, r)
}

/// The CLAMP output modifier (`interp::fp::clamp`): `[0, 1]`; NaN becomes 0 with
/// DX10_CLAMP, else stays.
pub(crate) fn clamp(s: &mut Spv, x: Word, dx10: bool) -> R<Word> {
    let n = is_nan(s, x)?;
    let neg = is_neg(s, x)?;
    let one = k(s, 0x3f80_0000);
    let big = s.cmp(Op::UGreaterThan, x, one)?;
    let sg = sign(s, x)?;
    let pos = eqk(s, sg, 0)?;
    let big = band(s, big, pos)?;
    let zero = k(s, 0);
    let r = sel(s, big, one, x)?;
    let r = sel(s, neg, zero, r)?;
    let nanv = if dx10 { zero } else { x };
    sel(s, n, nanv, r)
}

// ---- half precision (`interp::fp::f32_to_f16`, `f16_to_f32`) -----------------------

/// f32 bits to binary16 (low 16 bits of the result), nearest even or toward zero.
pub(crate) fn f32_to_f16(s: &mut Spv, x: Word, rtz: bool) -> R<Word> {
    let u32 = s.t.u32;
    let k16 = k(s, 16);
    let sh = s.shr(u32, x, k16)?;
    let sign16 = and(s, sh, 0x8000)?;
    let k23 = k(s, 23);
    let ex = s.shr(u32, x, k23)?;
    let exp = and(s, ex, 0xff)?;
    let man = and(s, x, 0x007f_ffff)?;
    // inf / NaN
    let k13 = k(s, 13);
    let mtop = s.shr(u32, man, k13)?;
    let c7e = k(s, 0x7e00);
    let nan16 = s.or(u32, c7e, mtop)?;
    let nan16 = s.or(u32, sign16, nan16)?;
    let c7c = k(s, 0x7c00);
    let inf16 = s.or(u32, sign16, c7c)?;
    let man0 = eqk(s, man, 0)?;
    let special = sel(s, man0, inf16, nan16)?;
    let is_special = eqk(s, exp, 0xff)?;
    // e = exp - 112 (as i32)
    let i32 = s.t.i32;
    let expi = s.as_i32(exp)?;
    let c112 = s.i32c(112);
    let e = s.op2(Op::ISub, i32, expi, c112)?;
    let c80 = k(s, 0x0080_0000);
    let full = s.or(u32, man, c80)?;
    let zero_exp = eqk(s, exp, 0)?;
    let k1f = s.i32c(0x1f);
    let over = s.cmp(Op::SGreaterThanEqual, e, k1f)?;
    let ovv = if rtz {
        let c = k(s, 0x7bff);
        s.or(u32, sign16, c)?
    } else {
        inf16
    };
    // shift = e <= 0 ? 14 - e : 13
    let z = s.i32c(0);
    let sub = s.cmp(Op::SLessThanEqual, e, z)?;
    let c14 = s.i32c(14);
    let sh_d = s.op2(Op::ISub, i32, c14, e)?;
    let c13 = s.i32c(13);
    let shift = s.select(i32, sub, sh_d, c13)?;
    let c24 = s.i32c(24);
    let too_far = s.cmp(Op::SGreaterThan, shift, c24)?;
    // safe shift in 1..=24
    let one_i = s.i32c(1);
    let shs = s.select(i32, too_far, c24, shift)?;
    let shs = s.ext(i32, 42 /* SMax */, &[shs, one_i])?;
    let shu = s.as_u32(shs)?;
    let q = s.shr(u32, full, shu)?;
    let one = k(s, 1);
    let bit = s.shl(u32, one, shu)?;
    let mask = s.sub(u32, bit, one)?;
    let rem = s.and(u32, full, mask)?;
    let half = s.shr(u32, bit, one)?;
    let q = if rtz {
        q
    } else {
        let gt = s.cmp(Op::UGreaterThan, rem, half)?;
        let eqh = s.cmp(Op::IEqual, rem, half)?;
        let qo = s.and(u32, q, one)?;
        let odd = s.nz(qo)?;
        let tie = band(s, eqh, odd)?;
        let up = bor(s, gt, tie)?;
        let q1 = s.add(u32, q, one)?;
        sel(s, up, q1, q)?
    };
    // e <= 0: sign | q; else sign | ((e << 10) + (q - 0x400))
    let den = s.or(u32, sign16, q)?;
    let eu = s.as_u32(e)?;
    let k10 = k(s, 10);
    let eh = s.shl(u32, eu, k10)?;
    let c400 = k(s, 0x400);
    let qm = s.sub(u32, q, c400)?;
    let nm = s.add(u32, eh, qm)?;
    let nm = s.or(u32, sign16, nm)?;
    let r = sel(s, sub, den, nm)?;
    let r = sel(s, too_far, sign16, r)?;
    let r = sel(s, over, ovv, r)?;
    let r = sel(s, zero_exp, sign16, r)?;
    sel(s, is_special, special, r)
}

/// binary16 (low 16 bits of `h`) to f32 bits, exactly.
pub(crate) fn f16_to_f32(s: &mut Spv, h: Word) -> R<Word> {
    let u32 = s.t.u32;
    let s16 = and(s, h, 0x8000)?;
    let k16 = k(s, 16);
    let sign = s.shl(u32, s16, k16)?;
    let k10 = k(s, 10);
    let e = s.shr(u32, h, k10)?;
    let exp = and(s, e, 0x1f)?;
    let man = and(s, h, 0x3ff)?;
    let k13 = k(s, 13);
    let m13 = s.shl(u32, man, k13)?;
    let c = k(s, INF);
    let special = s.or(u32, c, m13)?;
    let special = s.or(u32, sign, special)?;
    let c112 = k(s, 112);
    let e2 = s.add(u32, exp, c112)?;
    let k23 = k(s, 23);
    let e2 = s.shl(u32, e2, k23)?;
    let normal = s.or(u32, e2, m13)?;
    let normal = s.or(u32, sign, normal)?;
    // denormal: man * 2^-24 = 2^(msb-24) * (man / 2^msb): normalise.
    let msb = s.ext(u32, glsl::FIND_U_MSB, &[man])?;
    let ten = k(s, 10);
    let msb_safe = s.ext(u32, 38 /* UMin */, &[msb, ten])?;
    let k23b = k(s, 23);
    let shl = s.sub(u32, k23b, msb_safe)?;
    let mm = s.shl(u32, man, shl)?;
    let frac = and(s, mm, 0x007f_ffff)?;
    // biased exponent = 127 + msb - 24 = 103 + msb
    let c103 = k(s, 103);
    let de = s.add(u32, c103, msb_safe)?;
    let de = s.shl(u32, de, k23)?;
    let den = s.or(u32, de, frac)?;
    let den = s.or(u32, sign, den)?;
    let man0 = eqk(s, man, 0)?;
    let den = sel(s, man0, sign, den)?;
    let e0 = eqk(s, exp, 0)?;
    let r = sel(s, e0, den, normal)?;
    let e1f = eqk(s, exp, 0x1f)?;
    sel(s, e1f, special, r)
}

// ---- integer IEEE single precision (S21 soft.glsl) ---------------------------------

/// Exponent (biased, as i32; denormals normalised below 1) and significand with the
/// leading 1 at bit 23 of a non-zero finite `x`.
pub(crate) fn unpack(s: &mut Spv, x: Word) -> R<(Word, Word)> {
    let u32 = s.t.u32;
    let i32 = s.t.i32;
    let k23 = k(s, 23);
    let e = s.shr(u32, x, k23)?;
    let e = and(s, e, 0xff)?;
    let m = and(s, x, 0x007f_ffff)?;
    let ei = s.as_i32(e)?;
    let c80 = k(s, 0x0080_0000);
    let mn = s.or(u32, m, c80)?;
    // denormal: msb = FindUMsb(m); m <<= 23 - msb; e = 1 - (23 - msb)
    let msb = s.ext(u32, glsl::FIND_U_MSB, &[m])?;
    let k22 = k(s, 22);
    let msb = s.ext(u32, 38 /* UMin */, &[msb, k22])?; // m == 0 is not used
    let sh = s.sub(u32, k23, msb)?;
    let md = s.shl(u32, m, sh)?;
    let shi = s.as_i32(sh)?;
    let one = s.i32c(1);
    let ed = s.op2(Op::ISub, i32, one, shi)?;
    let den = eqk(s, e, 0)?;
    let m = sel(s, den, md, mn)?;
    let e = s.select(i32, den, ed, ei)?;
    Ok((e, m))
}

/// Round to nearest even and pack: sign `sg` (bit 31), biased exponent `e` (i32, may
/// be <= 0), significand `m` with the leading 1 at bit 26 and a sticky bit 0.
pub(crate) fn pack(s: &mut Spv, sg: Word, e: Word, m: Word) -> R<Word> {
    let u32 = s.t.u32;
    let i32 = s.t.i32;
    let zero_i = s.i32c(0);
    let low = s.cmp(Op::SLessThanEqual, e, zero_i)?;
    let one_i = s.i32c(1);
    let sh = s.op2(Op::ISub, i32, one_i, e)?;
    let c31 = s.i32c(31);
    let far = s.cmp(Op::SGreaterThan, sh, c31)?;
    let shc = s.ext(i32, 39 /* SMin */, &[sh, c31])?;
    let shc = s.ext(i32, 42 /* SMax */, &[shc, zero_i])?;
    let shu = s.as_u32(shc)?;
    let one = k(s, 1);
    let bit = s.shl(u32, one, shu)?;
    let mask = s.sub(u32, bit, one)?;
    let lost = s.and(u32, m, mask)?;
    let lnz = s.nz(lost)?;
    let st = s.bit(lnz)?;
    let mshift = s.shr(u32, m, shu)?;
    let msh = s.or(u32, mshift, st)?;
    let mnz = s.nz(m)?;
    let mfar = s.bit(mnz)?;
    let md = sel(s, far, mfar, msh)?;
    let m = sel(s, low, md, m)?;
    let e = s.select(i32, low, zero_i, e)?;
    let g = and(s, m, 7)?;
    let three = k(s, 3);
    let m = s.shr(u32, m, three)?;
    let four = k(s, 4);
    let gt = s.cmp(Op::UGreaterThan, g, four)?;
    let g4 = s.cmp(Op::IEqual, g, four)?;
    let mo = s.and(u32, m, one)?;
    let odd = s.nz(mo)?;
    let tie = band(s, g4, odd)?;
    let up = bor(s, gt, tie)?;
    let m1 = s.add(u32, m, one)?;
    let m = sel(s, up, m1, m)?;
    // e == 0: sign | m (a denormal, or the smallest normal after a carry)
    let r0 = s.or(u32, sg, m)?;
    let carry = {
        let c = k(s, 0x0100_0000);
        s.cmp(Op::UGreaterThanEqual, m, c)?
    };
    let mh = s.shr(u32, m, one)?;
    let m = sel(s, carry, mh, m)?;
    let e1 = s.op2(Op::IAdd, i32, e, one_i)?;
    let e = s.select(i32, carry, e1, e)?;
    let c255 = s.i32c(255);
    let ovf = s.cmp(Op::SGreaterThanEqual, e, c255)?;
    let infv = {
        let c = k(s, INF);
        s.or(u32, sg, c)?
    };
    let eu = s.as_u32(e)?;
    let k23 = k(s, 23);
    let ef = s.shl(u32, eu, k23)?;
    let mf = and(s, m, 0x007f_ffff)?;
    let r = s.or(u32, ef, mf)?;
    let r = s.or(u32, sg, r)?;
    let r = sel(s, ovf, infv, r)?;
    let e0 = s.cmp(Op::IEqual, e, zero_i)?;
    sel(s, e0, r0, r)
}

/// IEEE f32 multiply with denormals, round to nearest even, NaN of the first NaN
/// operand (quieted).
pub(crate) fn soft_mul(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let u32 = s.t.u32;
    let i32 = s.t.i32;
    let ab = s.xor(u32, a, b)?;
    let sg = sign(s, ab)?;
    let (ea, ma) = unpack(s, a)?;
    let (eb, mb) = unpack(s, b)?;
    let st = s.b.type_struct([u32, u32]);
    let prod = s.op2(Op::UMulExtended, st, ma, mb)?;
    let lo = s.b.composite_extract(u32, None, prod, [0])?;
    let hi = s.b.composite_extract(u32, None, prod, [1])?;
    let e = s.op2(Op::IAdd, i32, ea, eb)?;
    let c127 = s.i32c(127);
    let e = s.op2(Op::ISub, i32, e, c127)?;
    // leading bit 47 (hi bit 15) or 46: bring it to bit 26 with sticky.
    let b47 = and(s, hi, 0x8000)?;
    let top = s.nz(b47)?;
    let (k11, k21, k12, k20) = (k(s, 11), k(s, 21), k(s, 12), k(s, 20));
    let h11 = s.shl(u32, hi, k11)?;
    let l21 = s.shr(u32, lo, k21)?;
    let m47 = s.or(u32, h11, l21)?;
    let s47 = and(s, lo, 0x001f_ffff)?;
    let s47 = s.nz(s47)?;
    let s47 = s.bit(s47)?;
    let m47 = s.or(u32, m47, s47)?;
    let h12 = s.shl(u32, hi, k12)?;
    let l20 = s.shr(u32, lo, k20)?;
    let m46 = s.or(u32, h12, l20)?;
    let s46 = and(s, lo, 0x000f_ffff)?;
    let s46 = s.nz(s46)?;
    let s46 = s.bit(s46)?;
    let m46 = s.or(u32, m46, s46)?;
    let m = sel(s, top, m47, m46)?;
    let one_i = s.i32c(1);
    let e1 = s.op2(Op::IAdd, i32, e, one_i)?;
    let e = s.select(i32, top, e1, e)?;
    let r = pack(s, sg, e, m)?;
    // special operands
    let ainf = is_inf(s, a)?;
    let binf = is_inf(s, b)?;
    let az = is_zero(s, a)?;
    let bz = is_zero(s, b)?;
    let anyz = bor(s, az, bz)?;
    let anyinf = bor(s, ainf, binf)?;
    let qn = k(s, 0x7fc0_0000);
    let infr = {
        let c = k(s, INF);
        s.or(u32, sg, c)?
    };
    let infcase = sel(s, anyz, qn, infr)?;
    let r = sel(s, anyz, sg, r)?;
    let r = sel(s, anyinf, infcase, r)?;
    let nb = is_nan(s, b)?;
    let qb = quiet(s, b)?;
    let r = sel(s, nb, qb, r)?;
    let na = is_nan(s, a)?;
    let qa = quiet(s, a)?;
    sel(s, na, qa, r)
}

/// IEEE f32 add with denormals, round to nearest even, NaN of the first NaN operand.
pub(crate) fn soft_add(s: &mut Spv, a0: Word, b0: Word) -> R<Word> {
    let u32 = s.t.u32;
    let i32 = s.t.i32;
    // |a| >= |b|
    let aa = and(s, a0, ABS)?;
    let ba = and(s, b0, ABS)?;
    let swap = s.cmp(Op::ULessThan, aa, ba)?;
    let a = sel(s, swap, b0, a0)?;
    let b = sel(s, swap, a0, b0)?;
    let sg = sign(s, a)?;
    let (ea, ma) = unpack(s, a)?;
    let (eb, mb) = unpack(s, b)?;
    let three = k(s, 3);
    let ma = s.shl(u32, ma, three)?;
    let mb = s.shl(u32, mb, three)?;
    let d = s.op2(Op::ISub, i32, ea, eb)?;
    let c27 = s.i32c(27);
    let far = s.cmp(Op::SGreaterThan, d, c27)?;
    let dc = s.ext(i32, 39 /* SMin */, &[d, c27])?;
    let du = s.as_u32(dc)?;
    let one = k(s, 1);
    let bit = s.shl(u32, one, du)?;
    let mask = s.sub(u32, bit, one)?;
    let lost = s.and(u32, mb, mask)?;
    let lnz = s.nz(lost)?;
    let st = s.bit(lnz)?;
    let mbs = s.shr(u32, mb, du)?;
    let mbs = s.or(u32, mbs, st)?;
    let mb = sel(s, far, one, mbs)?;
    let x = s.xor(u32, a, b)?;
    let xs = sign(s, x)?;
    let same = eqk(s, xs, 0)?;
    // same signs
    let sum = s.add(u32, ma, mb)?;
    let c = and(s, sum, 0x0800_0000)?;
    let carry = s.nz(c)?;
    let sh1 = s.shr(u32, sum, one)?;
    let sb = s.and(u32, sum, one)?;
    let sh1 = s.or(u32, sh1, sb)?;
    let msum = sel(s, carry, sh1, sum)?;
    let one_i = s.i32c(1);
    let ea1 = s.op2(Op::IAdd, i32, ea, one_i)?;
    let esum = s.select(i32, carry, ea1, ea)?;
    // different signs
    let diff = s.sub(u32, ma, mb)?;
    let dz = eqk(s, diff, 0)?;
    let msb = s.ext(u32, glsl::FIND_U_MSB, &[diff])?;
    let k26 = k(s, 26);
    let msb = s.ext(u32, 38 /* UMin */, &[msb, k26])?;
    let shl = s.sub(u32, k26, msb)?;
    let mdiff = s.shl(u32, diff, shl)?;
    let shli = s.as_i32(shl)?;
    let ediff = s.op2(Op::ISub, i32, ea, shli)?;
    let m = sel(s, same, msum, mdiff)?;
    let e = s.select(i32, same, esum, ediff)?;
    let r = pack(s, sg, e, m)?;
    let zero = k(s, 0);
    let ns = bnot(s, same)?;
    let cancel = band(s, ns, dz)?;
    let r = sel(s, cancel, zero, r)?;
    // zeros
    let za = is_zero(s, a)?;
    let zb = is_zero(s, b)?;
    let r = sel(s, zb, a, r)?;
    let r = sel(s, za, b, r)?;
    let both = band(s, za, zb)?;
    let and_ab = s.and(u32, a, b)?;
    let r = sel(s, both, and_ab, r)?;
    // infinities (with the original operand order)
    let ia = is_inf(s, a0)?;
    let ib = is_inf(s, b0)?;
    let bothi = band(s, ia, ib)?;
    let xi = s.xor(u32, a0, b0)?;
    let xis = sign(s, xi)?;
    let opp = s.nz(xis)?;
    let qn = k(s, 0x7fc0_0000);
    let ii = sel(s, opp, qn, a0)?;
    let r = sel(s, ib, b0, r)?;
    let r = sel(s, ia, a0, r)?;
    let r = sel(s, bothi, ii, r)?;
    let nb = is_nan(s, b0)?;
    let qb = quiet(s, b0)?;
    let r = sel(s, nb, qb, r)?;
    let na = is_nan(s, a0)?;
    let qa = quiet(s, a0)?;
    sel(s, na, qa, r)
}

/// `ldexp` (`interp::valu::ldexp`): `x * 2^e` rounded once (to nearest even), denormal
/// results kept; `x` zero, infinite or NaN is returned unchanged. `e` is an i32 word.
pub(crate) fn ldexp(s: &mut Spv, x: Word, e: Word) -> R<Word> {
    let i32 = s.t.i32;
    let u32 = s.t.u32;
    let lo = s.i32c(-400);
    let hi = s.i32c(400);
    let ec = s.ext(i32, 45 /* SClamp */, &[e, lo, hi])?;
    let (ex, m) = unpack(s, x)?;
    let e2 = s.op2(Op::IAdd, i32, ex, ec)?;
    let three = k(s, 3);
    let m3 = s.shl(u32, m, three)?;
    let sg = sign(s, x)?;
    let r = pack(s, sg, e2, m3)?;
    let z = is_zero(s, x)?;
    let n = is_nan(s, x)?;
    let i = is_inf(s, x)?;
    let keep = bor(s, z, n)?;
    let keep = bor(s, keep, i)?;
    sel(s, keep, x, r)
}
