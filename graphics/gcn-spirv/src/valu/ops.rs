// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! One lane of one VALU opcode, as `interp::valu::Exec::lane` computes it. The
//! interpreter's comments give the guide pages and the open questions; the choices here
//! are the same.

use rspirv::spirv::{Op, Word};

use super::fp::{self, add, mul, slow_case, Env, DEFAULT_NAN};
use super::{Lane, Out};
use crate::abi::Fault;
use crate::regs::{abi, unimplemented, CResult, Ctx, Wide};
use crate::spv::{glsl, Spv};

type R<T> = Result<T, rspirv::dr::Error>;
type BinOp = fn(&mut Spv, Word, Word) -> R<Word>;

const SIGN: u32 = 0x8000_0000;
const ONE: u32 = 0x3f80_0000;
const MAX: u32 = 0x7f7f_ffff;
const INF: u32 = 0x7f80_0000;

fn sel(s: &mut Spv, c: Word, a: Word, b: Word) -> R<Word> {
    let t = s.t.u32;
    s.select(t, c, a, b)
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

fn ge(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let g = fp::lt(s, b, a)?;
    let e = fp::eq(s, a, b)?;
    bor(s, g, e)
}

fn abs(s: &mut Spv, x: Word) -> R<Word> {
    let (t, m) = (s.t.u32, s.u32c(0x7fff_ffff));
    s.and(t, x, m)
}

fn neg(s: &mut Spv, x: Word) -> R<Word> {
    let (t, m) = (s.t.u32, s.u32c(SIGN));
    s.xor(t, x, m)
}

/// Float to signed int (`interp::valu::f2i`) of an integral value: NaN 0, saturating to
/// `±0x7fffffff`.
fn f2i(s: &mut Spv, t: Word) -> R<Word> {
    let i32 = s.t.i32;
    let n = fp::is_nan(s, t)?;
    let big = s.u32c(0x4f00_0000); // 2^31
    let nbig = s.u32c(0xcf00_0000); // -2^31
    let hi = ge(s, t, big)?;
    let lo = ge(s, nbig, t)?;
    // Converting an out-of-range value is undefined: convert a safe one.
    let zero = s.u32c(0);
    let oob = bor(s, hi, lo)?;
    let oob = bor(s, oob, n)?;
    let safe = sel(s, oob, zero, t)?;
    let sf = fp::to_f(s, safe)?;
    let v = s.op1(Op::ConvertFToS, i32, sf)?;
    let v = s.as_u32(v)?;
    let maxi = s.u32c(0x7fff_ffff);
    let mini = s.u32c(0x8000_0001);
    let r = sel(s, hi, maxi, v)?;
    let r = sel(s, lo, mini, r)?;
    sel(s, n, zero, r)
}

/// Float to unsigned int (`interp::valu::f2u`): NaN and negatives 0, saturating.
fn f2u(s: &mut Spv, t: Word) -> R<Word> {
    let u32 = s.t.u32;
    let n = fp::is_nan(s, t)?;
    let zero = s.u32c(0);
    let le0 = ge(s, zero, t)?;
    let big = s.u32c(0x4f80_0000); // 2^32
    let hi = ge(s, t, big)?;
    let oob = bor(s, n, le0)?;
    let oob = bor(s, oob, hi)?;
    let safe = sel(s, oob, zero, t)?;
    let sf = fp::to_f(s, safe)?;
    let v = s.op1(Op::ConvertFToU, u32, sf)?;
    let m = s.u32c(u32::MAX);
    let r = sel(s, hi, m, v)?;
    let low = bor(s, n, le0)?;
    sel(s, low, zero, r)
}

/// `interp::valu::norm16`: NaN 0; for pknorm clamped to the normalised range and scaled by
/// `hi`; rounded to nearest even and saturated; as `i32` bits.
fn norm16(s: &mut Spv, t: Word, lo: f32, hi: f32) -> R<Word> {
    let f32 = s.t.f32;
    let i32 = s.t.i32;
    let n = fp::is_nan(s, t)?;
    let tf = fp::to_f(s, t)?;
    let hic = s.f32c(hi.to_bits());
    let loc = s.f32c(lo.to_bits());
    let scaled = if hi == 255.0 {
        tf
    } else {
        let (a, b) = if lo == 0.0 {
            (s.f32c(0), s.f32c(ONE))
        } else {
            (s.f32c((-1.0f32).to_bits()), s.f32c(ONE))
        };
        let c1 = s.ext(f32, 40 /* FMax */, &[tf, a])?;
        let c1 = s.ext(f32, 37 /* FMin */, &[c1, b])?;
        let p = s.op2(Op::FMul, f32, c1, hic)?;
        s.b.decorate(p, rspirv::spirv::Decoration::NoContraction, []);
        p
    };
    let r = s.ext(f32, glsl::ROUND_EVEN, &[scaled])?;
    let r = s.ext(f32, 40, &[r, loc])?;
    let r = s.ext(f32, 37, &[r, hic])?;
    let v = s.op1(Op::ConvertFToS, i32, r)?;
    let v = s.as_u32(v)?;
    let zero = s.u32c(0);
    // NaN first: FMax/FMin of a NaN are not defined to give anything in particular.
    let safe = sel(s, n, zero, v)?;
    Ok(safe)
}

fn i24(s: &mut Spv, x: Word) -> R<Word> {
    let (u32, k8) = (s.t.u32, s.u32c(8));
    let a = s.shl(u32, x, k8)?;
    let ai = s.as_i32(a)?;
    let i32 = s.t.i32;
    let k8i = s.u32c(8);
    let r = s.sar(i32, ai, k8i)?;
    s.as_u32(r)
}

/// The two halves of a 32 x 32 multiply (`UMulExtended`/`SMulExtended`): (lo, hi).
fn mul_ext(s: &mut Spv, a: Word, b: Word, signed: bool) -> R<(Word, Word)> {
    let u32 = s.t.u32;
    let i32 = s.t.i32;
    let (ty, op, a, b) = if signed {
        (i32, Op::SMulExtended, s.as_i32(a)?, s.as_i32(b)?)
    } else {
        (u32, Op::UMulExtended, a, b)
    };
    let st = s.b.type_struct([ty, ty]);
    let p = s.op2(op, st, a, b)?;
    let lo = s.b.composite_extract(ty, None, p, [0])?;
    let hi = s.b.composite_extract(ty, None, p, [1])?;
    if signed {
        Ok((s.as_u32(lo)?, s.as_u32(hi)?))
    } else {
        Ok((lo, hi))
    }
}

fn umin(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let t = s.t.u32;
    s.ext(t, 38, &[a, b])
}
fn umax(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let t = s.t.u32;
    s.ext(t, 41, &[a, b])
}
fn smin(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let (ai, bi, i32) = (s.as_i32(a)?, s.as_i32(b)?, s.t.i32);
    let r = s.ext(i32, 39, &[ai, bi])?;
    s.as_u32(r)
}
fn smax(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let (ai, bi, i32) = (s.as_i32(a)?, s.as_i32(b)?, s.t.i32);
    let r = s.ext(i32, 42, &[ai, bi])?;
    s.as_u32(r)
}

fn and_k(s: &mut Spv, x: Word, k: u32) -> R<Word> {
    let (t, c) = (s.t.u32, s.u32c(k));
    s.and(t, x, c)
}

/// The lane's result.
pub(super) fn lane(c: &mut Ctx, l: &mut Lane) -> CResult<Out> {
    let name = l.v.name;
    let o = l.o;
    if let Some(rest) = name.strip_prefix("v_cmp") {
        return compare(c, l, rest);
    }
    let u32 = c.s.t.u32;
    Ok(match name {
        // ---- float, two sources
        "v_add_f32" | "v_sub_f32" | "v_subrev_f32" => {
            let e = l.e();
            let (x, y) = (l.f(c, 0)?, l.f(c, 1)?);
            let (x, y) = match name {
                "v_add_f32" => (x, y),
                "v_sub_f32" => (x, neg(&mut c.s, y)?),
                _ => (y, neg(&mut c.s, x)?),
            };
            let r = add(&mut c.s, e, x, y)?;
            let a = l.inputs(c, 2)?;
            Out::D(fp::out(&mut c.s, e, r, &a)?)
        }
        "v_mul_f32" => {
            let e = l.e();
            let (x, y) = (l.f(c, 0)?, l.f(c, 1)?);
            let r = mul(&mut c.s, e, x, y)?;
            let a = l.inputs(c, 2)?;
            Out::D(fp::out(&mut c.s, e, r, &a)?)
        }
        "v_mul_legacy_f32" => {
            let e = l.e();
            let (x, y) = (l.f(c, 0)?, l.f(c, 1)?);
            let r = mul(&mut c.s, e, x, y)?;
            let a = l.inputs(c, 2)?;
            let r = fp::out(&mut c.s, e, r, &a)?;
            let zx = fp::is_zero(&mut c.s, x)?;
            let zy = fp::is_zero(&mut c.s, y)?;
            let z = bor(&mut c.s, zx, zy)?;
            let zero = c.s.u32c(0);
            Out::D(sel(&mut c.s, z, zero, r)?)
        }
        "v_min_f32" | "v_max_f32" => {
            let e = l.e();
            let (x, y) = (l.f(c, 0)?, l.f(c, 1)?);
            let r = if name == "v_min_f32" {
                fp::min(&mut c.s, x, y)?
            } else {
                fp::max(&mut c.s, x, y)?
            };
            Out::D(fp::output_exact(&mut c.s, e, r)?)
        }
        "v_min_legacy_f32" => {
            let (x, y) = (l.f(c, 0)?, l.f(c, 1)?);
            let t = fp::lt(&mut c.s, x, y)?;
            Out::D(sel(&mut c.s, t, x, y)?)
        }
        "v_max_legacy_f32" => {
            let (x, y) = (l.f(c, 0)?, l.f(c, 1)?);
            let t = ge(&mut c.s, x, y)?;
            Out::D(sel(&mut c.s, t, x, y)?)
        }
        "v_ldexp_f32" => {
            let e = l.e();
            let x = l.f(c, 0)?;
            let y = l.a(c, 1)?;
            let yi = c.s.as_i32(y)?;
            let r = fp::ldexp(&mut c.s, x, yi)?;
            let a = l.inputs(c, 1)?;
            Out::D(fp::out(&mut c.s, e, r, &a)?)
        }
        // ---- float, three sources
        "v_mad_f32" | "v_mac_f32" => {
            let e = l.e();
            let (x, y, z) = (l.f(c, 0)?, l.f(c, 1)?, l.f(c, 2)?);
            let p = mul(&mut c.s, e, x, y)?;
            let p = fp::input(&mut c.s, e, p)?;
            let r = add(&mut c.s, e, p, z)?;
            let a = l.inputs(c, 3)?;
            Out::D(fp::out(&mut c.s, e, r, &a)?)
        }
        "v_mad_legacy_f32" | "v_mac_legacy_f32" => {
            // The product is not flushed before the addition (as the interpreter): a tiny
            // product the host would flush takes the integer path.
            let e = l.e();
            let (x, y, z) = (l.f(c, 0)?, l.f(c, 1)?, l.f(c, 2)?);
            let s = &mut c.s;
            let zx = fp::is_zero(s, x)?;
            let zy = fp::is_zero(s, y)?;
            let pz = bor(s, zx, zy)?;
            let zero = s.u32c(0);
            let pf = fp::native2(s, Op::FMul, x, y)?;
            let pf = sel(s, pz, zero, pf)?;
            let fast = if e.m.native() {
                fp::add_flushed(s, pf, z)?
            } else {
                fp::native2(s, Op::FAdd, pf, z)?
            };
            let tiny_p = fp::is_tiny(s, pf)?;
            let npz = bnot(s, pz)?;
            let mut cond = band(s, tiny_p, npz)?;
            if !e.m.native() {
                let more = slow_case(s, &[x, y, z], fast)?;
                cond = bor(s, cond, more)?;
            }
            let u32 = s.t.u32;
            let r = s.guarded(u32, cond, fast, |s| {
                let p = fp::soft_mul(s, x, y)?;
                let zero = s.u32c(0);
                let p = sel(s, pz, zero, p)?;
                fp::soft_add(s, p, z)
            })?;
            let a = l.inputs(c, 3)?;
            Out::D(fp::out(&mut c.s, e, r, &a)?)
        }
        "v_fma_f32" => {
            let e = l.e();
            let (x, y, z) = (l.f(c, 0)?, l.f(c, 1)?, l.f(c, 2)?);
            let r = fp::fma_flushed(&mut c.s, x, y, z)?;
            let a = l.inputs(c, 3)?;
            Out::D(fp::out(&mut c.s, e, r, &a)?)
        }
        "v_min3_f32" | "v_max3_f32" => {
            let (x, y, z) = (l.f(c, 0)?, l.f(c, 1)?, l.f(c, 2)?);
            let s = &mut c.s;
            Out::D(if name == "v_min3_f32" {
                let m = fp::min(s, x, y)?;
                fp::min(s, m, z)?
            } else {
                let m = fp::max(s, x, y)?;
                fp::max(s, m, z)?
            })
        }
        "v_med3_f32" => {
            let (p, q, r) = (l.f(c, 0)?, l.f(c, 1)?, l.f(c, 2)?);
            let s = &mut c.s;
            let np = fp::is_nan(s, p)?;
            let nq = fp::is_nan(s, q)?;
            let nr = fp::is_nan(s, r)?;
            let any = bor(s, np, nq)?;
            let any = bor(s, any, nr)?;
            let m1 = fp::min(s, p, q)?;
            let nanv = fp::min(s, m1, r)?;
            let mx = fp::max(s, p, q)?;
            let mx = fp::max(s, mx, r)?;
            let ip = s.cmp(Op::IEqual, mx, p)?;
            let iq = s.cmp(Op::IEqual, mx, q)?;
            let a = fp::max(s, q, r)?;
            let b = fp::max(s, p, r)?;
            let cc = fp::max(s, p, q)?;
            let v = sel(s, iq, b, cc)?;
            let v = sel(s, ip, a, v)?;
            Out::D(sel(s, any, nanv, v)?)
        }
        "v_cubeid_f32" | "v_cubesc_f32" | "v_cubetc_f32" | "v_cubema_f32" => cube(c, l)?,
        "v_div_fixup_f32" => {
            let e = l.e();
            let (q, d, n) = (l.f(c, 0)?, l.f(c, 1)?, l.f(c, 2)?);
            Out::D(div_fixup(&mut c.s, e, q, d, n)?)
        }
        "v_div_scale_f32" => {
            // ASSUMED in the interpreter: only the "no scaling" case is modelled; the
            // others are a runtime fault here.
            let e = l.e();
            let (s0, den, num) = (l.f(c, 0)?, l.f(c, 1)?, l.f(c, 2)?);
            let ok = div_scale_ok(&mut c.s, den, num)?;
            let bad = bnot(&mut c.s, ok)?;
            let when = band(&mut c.s, bad, l.live)?;
            c.abi
                .fault(&mut c.s, Fault::DivScale, o, when)
                .map_err(abi(Some(o)))?;
            let a = l.inputs(c, 1)?;
            let r = fp::out(&mut c.s, e, s0, &a)?;
            let f = c.s.boolc(false);
            Out::DC(r, f)
        }
        "v_div_fmas_f32" => {
            // The guide (12-121) gives no rule for denormals: the inputs follow MODE as
            // v_fma_f32's (ASSUMED, as the interpreter). VCC set (the scale step) is not in
            // the guide and is a runtime fault.
            let e = l.e();
            let (x, y, z) = (l.f(c, 0)?, l.f(c, 1)?, l.f(c, 2)?);
            let a = l.inputs(c, 3)?;
            let vcc = c.lane_bit(
                o,
                crate::abi::StateReg::Vcc(crate::abi::Half::Lo),
                crate::abi::StateReg::Vcc(crate::abi::Half::Hi),
            )?;
            let when = band(&mut c.s, vcc, l.live)?;
            c.abi
                .fault(&mut c.s, Fault::DivFmas, o, when)
                .map_err(abi(Some(o)))?;
            let r = fp::fma_flushed(&mut c.s, x, y, z)?;
            Out::D(fp::out(&mut c.s, e, r, &a)?)
        }
        // ---- float, one source
        "v_fract_f32" | "v_trunc_f32" | "v_ceil_f32" | "v_floor_f32" | "v_rndne_f32" => {
            let e = l.e();
            let x = l.f(c, 0)?;
            let s = &mut c.s;
            // A zero result: x - floor(x) cancels exactly (+0 in round-to-nearest); the
            // rounding functions keep the operand's sign (ceil(-0.5) = -0). Set on bits;
            // the host gives the same (MEASURED), but the lowering does not rely on it.
            let r = match name {
                "v_fract_f32" => {
                    let fl = fp::native_ext(s, glsl::FLOOR, &[x])?;
                    let r = fp::native2(s, Op::FSub, x, fl)?;
                    let z = fp::is_zero(s, r)?;
                    let zero = s.u32c(0);
                    sel(s, z, zero, r)?
                }
                _ => {
                    let f = match name {
                        "v_trunc_f32" => glsl::TRUNC,
                        "v_ceil_f32" => glsl::CEIL,
                        "v_floor_f32" => glsl::FLOOR,
                        _ => glsl::ROUND_EVEN,
                    };
                    let r = fp::native_ext(s, f, &[x])?;
                    let z = fp::is_zero(s, r)?;
                    let sg = fp::sign(s, x)?;
                    sel(s, z, sg, r)?
                }
            };
            let a = l.inputs(c, 1)?;
            Out::D(fp::out(&mut c.s, e, r, &a)?)
        }
        "v_exp_f32" | "v_exp_legacy_f32" | "v_log_f32" | "v_log_legacy_f32" | "v_log_clamp_f32"
        | "v_rcp_f32" | "v_rcp_iflag_f32" | "v_rcp_clamp_f32" | "v_rcp_legacy_f32"
        | "v_rsq_f32" | "v_rsq_clamp_f32" | "v_rsq_legacy_f32" | "v_sqrt_f32" | "v_sin_f32"
        | "v_cos_f32" => {
            let e = l.e();
            let x = l.f(c, 0)?;
            let r = transcendental(&mut c.s, name, x)?;
            let a = l.inputs(c, 1)?;
            let r = fp::out(&mut c.s, e, r, &a)?;
            // `exp(0) = 1` and the legacy zeros are exact, before the NaN rule.
            Out::D(r)
        }
        "v_frexp_mant_f32" | "v_frexp_exp_i32_f32" => {
            let x = l.f(c, 0)?;
            let s = &mut c.s;
            let n = fp::is_nan(s, x)?;
            let inf = fp::is_inf(s, x)?;
            let z = fp::is_zero(s, x)?;
            let keep = bor(s, n, inf)?;
            let keep = bor(s, keep, z)?;
            let (ex, m) = fp::unpack(s, x)?;
            if name == "v_frexp_mant_f32" {
                let e = l.e();
                let sg = fp::sign(s, x)?;
                let frac = and_k(s, m, 0x007f_ffff)?;
                let k = s.u32c(126 << 23);
                let v = s.or(u32, frac, k)?;
                let v = s.or(u32, v, sg)?;
                let r = sel(s, keep, x, v)?;
                let a = l.inputs(c, 1)?;
                Out::D(fp::out(&mut c.s, e, r, &a)?)
            } else {
                let i32 = s.t.i32;
                let c126 = s.i32c(126);
                let ev = s.op2(Op::ISub, i32, ex, c126)?;
                let ev = s.as_u32(ev)?;
                let zero = s.u32c(0);
                Out::D(sel(s, keep, zero, ev)?)
            }
        }
        // ---- conversions
        "v_cvt_f32_i32" | "v_cvt_f32_u32" => {
            let x = l.a(c, 0)?;
            let f32 = c.s.t.f32;
            let r = if name == "v_cvt_f32_i32" {
                let xi = c.s.as_i32(x)?;
                c.s.op1(Op::ConvertSToF, f32, xi)?
            } else {
                c.s.op1(Op::ConvertUToF, f32, x)?
            };
            Out::D(fp::to_u(&mut c.s, r)?)
        }
        "v_cvt_i32_f32" | "v_cvt_u32_f32" | "v_cvt_flr_i32_f32" | "v_cvt_rpi_i32_f32" => {
            let e = l.e();
            let x = l.f(c, 0)?;
            let s = &mut c.s;
            // A kept denormal converts like the smallest normal of its sign (floor of a
            // tiny negative is -1); the host would flush it.
            let x = if e.m.flush_in {
                x
            } else {
                let d = fp::is_denorm(s, x)?;
                let sg = fp::sign(s, x)?;
                let k = s.u32c(0x0080_0000);
                let tiny = s.or(u32, sg, k)?;
                sel(s, d, tiny, x)?
            };
            Out::D(match name {
                "v_cvt_i32_f32" => {
                    let t = fp::native_ext(s, glsl::TRUNC, &[x])?;
                    f2i(s, t)?
                }
                "v_cvt_u32_f32" => {
                    let t = fp::native_ext(s, glsl::TRUNC, &[x])?;
                    f2u(s, t)?
                }
                "v_cvt_flr_i32_f32" => {
                    let t = fp::native_ext(s, glsl::FLOOR, &[x])?;
                    f2i(s, t)?
                }
                _ => {
                    // floor(x + 0.5) exactly: floor(x) + (fract(x) >= 0.5); fract is exact.
                    let fl = fp::native_ext(s, glsl::FLOOR, &[x])?;
                    let fr = fp::native2(s, Op::FSub, x, fl)?;
                    let half = s.u32c(0x3f00_0000);
                    let up = ge(s, fr, half)?;
                    let one = s.u32c(ONE);
                    let fl1 = fp::native2(s, Op::FAdd, fl, one)?;
                    let n = fp::is_nan(s, x)?;
                    let inf = fp::is_inf(s, x)?;
                    let keep = bor(s, n, inf)?;
                    let r = sel(s, up, fl1, fl)?;
                    let r = sel(s, keep, x, r)?;
                    f2i(s, r)?
                }
            })
        }
        "v_cvt_f16_f32" => {
            let x = l.f(c, 0)?;
            Out::D(fp::f32_to_f16(&mut c.s, x, false)?)
        }
        "v_cvt_f32_f16" => {
            let e = l.e();
            let x = l.a(c, 0)?;
            let r = fp::f16_to_f32(&mut c.s, x)?;
            Out::D(fp::out(&mut c.s, e, r, &[r])?)
        }
        "v_cvt_pkrtz_f16_f32" => {
            let (x, y) = (l.f(c, 0)?, l.f(c, 1)?);
            let s = &mut c.s;
            let a = fp::f32_to_f16(s, x, true)?;
            let b = fp::f32_to_f16(s, y, true)?;
            let k16 = s.u32c(16);
            let b = s.shl(u32, b, k16)?;
            Out::D(s.or(u32, a, b)?)
        }
        "v_cvt_pknorm_i16_f32" | "v_cvt_pknorm_u16_f32" => {
            let (x, y) = (l.f(c, 0)?, l.f(c, 1)?);
            let s = &mut c.s;
            let (lo, hi) = if name == "v_cvt_pknorm_u16_f32" {
                (0.0, 65535.0)
            } else {
                (-32767.0, 32767.0)
            };
            let a = norm16(s, x, lo, hi)?;
            let b = norm16(s, y, lo, hi)?;
            let a = and_k(s, a, 0xffff)?;
            let b = and_k(s, b, 0xffff)?;
            let k16 = s.u32c(16);
            let b = s.shl(u32, b, k16)?;
            Out::D(s.or(u32, a, b)?)
        }
        "v_cvt_pk_u8_f32" => {
            let x = l.f(c, 0)?;
            let (y, z) = (l.a(c, 1)?, l.a(c, 2)?);
            let s = &mut c.s;
            let b = norm16(s, x, 0.0, 255.0)?;
            let b = and_k(s, b, 0xff)?;
            let y3 = and_k(s, y, 3)?;
            let k8 = s.u32c(8);
            let sh = s.op2(Op::IMul, u32, y3, k8)?;
            let bs = s.shl(u32, b, sh)?;
            let ff = s.u32c(0xff);
            let m = s.shl(u32, ff, sh)?;
            let nm = s.not(u32, m)?;
            let keep = s.and(u32, z, nm)?;
            Out::D(s.or(u32, bs, keep)?)
        }
        "v_cvt_off_f32_i4" => {
            let x = l.a(c, 0)?;
            let s = &mut c.s;
            let k28 = s.u32c(28);
            let t = s.shl(u32, x, k28)?;
            let ti = s.as_i32(t)?;
            let i32 = s.t.i32;
            let v = s.sar(i32, ti, k28)?;
            let f32 = s.t.f32;
            let f = s.op1(Op::ConvertSToF, f32, v)?;
            let k = s.f32c((1.0f32 / 16.0).to_bits());
            let r = s.op2(Op::FMul, f32, f, k)?;
            Out::D(fp::to_u(s, r)?)
        }
        "v_cvt_f32_ubyte0" | "v_cvt_f32_ubyte1" | "v_cvt_f32_ubyte2" | "v_cvt_f32_ubyte3" => {
            let x = l.a(c, 0)?;
            let s = &mut c.s;
            let b = u32::from(name.as_bytes()[name.len() - 1] - b'0');
            let k = s.u32c(8 * b);
            let v = s.shr(u32, x, k)?;
            let v = and_k(s, v, 0xff)?;
            let f32 = s.t.f32;
            let f = s.op1(Op::ConvertUToF, f32, v)?;
            Out::D(fp::to_u(s, f)?)
        }
        "v_cvt_pk_u16_u32" => {
            let (x, y) = (l.a(c, 0)?, l.a(c, 1)?);
            let s = &mut c.s;
            let m = s.u32c(0xffff);
            let a = umin(s, x, m)?;
            let b = umin(s, y, m)?;
            let k16 = s.u32c(16);
            let b = s.shl(u32, b, k16)?;
            Out::D(s.or(u32, a, b)?)
        }
        "v_cvt_pk_i16_i32" => {
            let (x, y) = (l.a(c, 0)?, l.a(c, 1)?);
            let s = &mut c.s;
            let lo = s.u32c((-32768i32) as u32);
            let hi = s.u32c(32767);
            let cl = |s: &mut Spv, t: Word| -> R<Word> {
                let a = smax(s, t, lo)?;
                let a = smin(s, a, hi)?;
                and_k(s, a, 0xffff)
            };
            let a = cl(s, x)?;
            let b = cl(s, y)?;
            let k16 = s.u32c(16);
            let b = s.shl(u32, b, k16)?;
            Out::D(s.or(u32, a, b)?)
        }
        // ---- integer
        _ => integer(c, l)?,
    })
}

/// The integer opcodes.
fn integer(c: &mut Ctx, l: &mut Lane) -> CResult<Out> {
    let name = l.v.name;
    let (o, i) = (l.o, l.i);
    let u32 = c.s.t.u32;
    let n = l.v.nsrc;
    let x = l.a(c, 0)?;
    let y = if n > 1 { l.a(c, 1)? } else { x };
    let z = if n > 2 { l.a(c, 2)? } else { x };
    let s = &mut c.s;
    let k31 = s.u32c(31);
    let sh = |s: &mut Spv, v: Word| s.and(u32, v, k31);
    Ok(Out::D(match name {
        "v_mov_b32" => x,
        "v_not_b32" => s.not(u32, x)?,
        "v_bfrev_b32" => s.op1(Op::BitReverse, u32, x)?,
        "v_ffbh_u32" => {
            // leading zeros; 0 gives 0xffffffff
            let m = s.ext(u32, glsl::FIND_U_MSB, &[x])?;
            let lz = s.sub(u32, k31, m)?;
            let z0 = s.nz(x)?;
            let all = s.u32c(u32::MAX);
            sel(s, z0, lz, all)?
        }
        "v_ffbl_b32" => {
            let m = s.ext(u32, glsl::FIND_I_LSB, &[x])?;
            let z0 = s.nz(x)?;
            let all = s.u32c(u32::MAX);
            sel(s, z0, m, all)?
        }
        "v_ffbh_i32" => {
            // leading bits equal to the sign; 0 and -1 give 0xffffffff
            let xi = s.as_i32(x)?;
            let m = s.ext(s.t.i32, 74 /* FindSMsb */, &[xi])?;
            let m = s.as_u32(m)?;
            let lz = s.sub(u32, k31, m)?;
            let all = s.u32c(u32::MAX);
            let zero = s.u32c(0);
            let is0 = s.cmp(Op::IEqual, x, zero)?;
            let ism = s.cmp(Op::IEqual, x, all)?;
            let e = bor(s, is0, ism)?;
            sel(s, e, all, lz)?
        }
        "v_and_b32" => s.and(u32, x, y)?,
        "v_or_b32" => s.or(u32, x, y)?,
        "v_xor_b32" => s.xor(u32, x, y)?,
        "v_lshl_b32" => {
            let a = sh(s, y)?;
            s.shl(u32, x, a)?
        }
        "v_lshr_b32" => {
            let a = sh(s, y)?;
            s.shr(u32, x, a)?
        }
        "v_ashr_i32" => {
            let a = sh(s, y)?;
            let xi = s.as_i32(x)?;
            let i32 = s.t.i32;
            let r = s.sar(i32, xi, a)?;
            s.as_u32(r)?
        }
        "v_lshlrev_b32" => {
            let a = sh(s, x)?;
            s.shl(u32, y, a)?
        }
        "v_lshrrev_b32" => {
            let a = sh(s, x)?;
            s.shr(u32, y, a)?
        }
        "v_ashrrev_i32" => {
            let a = sh(s, x)?;
            let yi = s.as_i32(y)?;
            let i32 = s.t.i32;
            let r = s.sar(i32, yi, a)?;
            s.as_u32(r)?
        }
        "v_lshl_b64" | "v_lshr_b64" | "v_ashr_i64" => {
            let p = l.src64(c, 0, Wide::Zero)?;
            let s = &mut c.s;
            let u64 = s.u64();
            let k63 = s.u32c(63);
            let a = s.and(u32, y, k63)?;
            let a = s.op1(Op::UConvert, u64, a)?;
            let r = match name {
                "v_lshl_b64" => s.shl(u64, p, a)?,
                "v_lshr_b64" => s.shr(u64, p, a)?,
                _ => s.sar(u64, p, a)?,
            };
            return Ok(Out::D64(r));
        }
        "v_min_i32" => smin(s, x, y)?,
        "v_max_i32" => smax(s, x, y)?,
        "v_min_u32" => umin(s, x, y)?,
        "v_max_u32" => umax(s, x, y)?,
        "v_min3_i32" => {
            let m = smin(s, x, y)?;
            smin(s, m, z)?
        }
        "v_max3_i32" => {
            let m = smax(s, x, y)?;
            smax(s, m, z)?
        }
        "v_min3_u32" => {
            let m = umin(s, x, y)?;
            umin(s, m, z)?
        }
        "v_max3_u32" => {
            let m = umax(s, x, y)?;
            umax(s, m, z)?
        }
        "v_med3_i32" | "v_med3_u32" => {
            let (mn, mx): (BinOp, BinOp) = if name == "v_med3_i32" {
                (smin, smax)
            } else {
                (umin, umax)
            };
            // max(min(x, y), min(max(x, y), z))
            let a = mn(s, x, y)?;
            let b = mx(s, x, y)?;
            let b = mn(s, b, z)?;
            mx(s, a, b)?
        }
        "v_add_i32" => {
            let r = s.add(u32, x, y)?;
            let cy = s.cmp(Op::ULessThan, r, x)?;
            return Ok(Out::DC(r, cy));
        }
        "v_sub_i32" => {
            let r = s.sub(u32, x, y)?;
            let b = s.cmp(Op::ULessThan, x, y)?;
            return Ok(Out::DC(r, b));
        }
        "v_subrev_i32" => {
            let r = s.sub(u32, y, x)?;
            let b = s.cmp(Op::ULessThan, y, x)?;
            return Ok(Out::DC(r, b));
        }
        "v_addc_u32" | "v_subb_u32" | "v_subbrev_u32" => {
            let cin = l.mask(c, 2)?;
            let s = &mut c.s;
            let u64 = s.u64();
            let ci = s.bit(cin)?;
            let ci64 = s.op1(Op::UConvert, u64, ci)?;
            let (a, b) = if name == "v_subbrev_u32" {
                (y, x)
            } else {
                (x, y)
            };
            let a64 = s.op1(Op::UConvert, u64, a)?;
            let b64 = s.op1(Op::UConvert, u64, b)?;
            if name == "v_addc_u32" {
                let t = s.add(u64, a64, b64)?;
                let t = s.add(u64, t, ci64)?;
                let k32 = s.u64c(32);
                let hi = s.shr(u64, t, k32)?;
                let cy = s.nz64(hi)?;
                let r = s.op1(Op::UConvert, u32, t)?;
                return Ok(Out::DC(r, cy));
            }
            let r = s.sub(u32, a, b)?;
            let r = s.sub(u32, r, ci)?;
            let bc = s.add(u64, b64, ci64)?;
            let bw = s.cmp(Op::ULessThan, a64, bc)?;
            return Ok(Out::DC(r, bw));
        }
        "v_cndmask_b32" => {
            let cc = l.mask(c, 2)?;
            sel(&mut c.s, cc, y, x)?
        }
        "v_mul_i32_i24" => {
            let a = i24(s, x)?;
            let b = i24(s, y)?;
            s.op2(Op::IMul, u32, a, b)?
        }
        "v_mul_hi_i32_i24" => {
            let a = i24(s, x)?;
            let b = i24(s, y)?;
            mul_ext(s, a, b, true)?.1
        }
        "v_mul_u32_u24" => {
            let a = and_k(s, x, 0xff_ffff)?;
            let b = and_k(s, y, 0xff_ffff)?;
            s.op2(Op::IMul, u32, a, b)?
        }
        "v_mul_hi_u32_u24" => {
            let a = and_k(s, x, 0xff_ffff)?;
            let b = and_k(s, y, 0xff_ffff)?;
            mul_ext(s, a, b, false)?.1
        }
        "v_mad_i32_i24" => {
            let a = i24(s, x)?;
            let b = i24(s, y)?;
            let p = s.op2(Op::IMul, u32, a, b)?;
            s.add(u32, p, z)?
        }
        "v_mad_u32_u24" => {
            let a = and_k(s, x, 0xff_ffff)?;
            let b = and_k(s, y, 0xff_ffff)?;
            let p = s.op2(Op::IMul, u32, a, b)?;
            s.add(u32, p, z)?
        }
        "v_mul_lo_u32" | "v_mul_lo_i32" => s.op2(Op::IMul, u32, x, y)?,
        "v_mul_hi_u32" => mul_ext(s, x, y, false)?.1,
        "v_mul_hi_i32" => mul_ext(s, x, y, true)?.1,
        "v_mad_u64_u32" | "v_mad_i64_i32" => {
            let signed = name == "v_mad_i64_i32";
            let cc = l.src64(c, 2, Wide::Zero)?;
            let s = &mut c.s;
            let (lo, hi) = mul_ext(s, x, y, signed)?;
            let p = s.pack(lo, hi)?;
            let u64 = s.u64();
            let sum = s.add(u64, p, cc)?;
            let cy = if signed {
                // signed overflow: the sum's sign differs from both operands'
                let a = s.xor(u64, p, sum)?;
                let b = s.xor(u64, cc, sum)?;
                let t = s.and(u64, a, b)?;
                let k63 = s.u64c(63);
                let t = s.shr(u64, t, k63)?;
                s.nz64(t)?
            } else {
                s.cmp(Op::ULessThan, sum, p)?
            };
            return Ok(Out::D64C(sum, cy));
        }
        "v_bfm_b32" => {
            let a = sh(s, x)?;
            let b = sh(s, y)?;
            let one = s.u32c(1);
            let m = s.shl(u32, one, a)?;
            let m = s.sub(u32, m, one)?;
            s.shl(u32, m, b)?
        }
        "v_bcnt_u32_b32" => {
            let p = s.op1(Op::BitCount, u32, x)?;
            s.add(u32, p, y)?
        }
        "v_mbcnt_lo_u32_b32" | "v_mbcnt_hi_u32_b32" => {
            // The lanes below this one; exact for a source that is the same in every
            // invocation (a per-lane mask is refused when it is read).
            let ln = c.lane(o)?;
            let s = &mut c.s;
            let k63 = s.u32c(63);
            let ln = s.and(u32, ln, k63)?;
            let u64 = s.u64();
            let one = s.u64c(1);
            let lw = s.op1(Op::UConvert, u64, ln)?;
            let b = s.shl(u64, one, lw)?;
            let m = s.sub(u64, b, one)?;
            let (mlo, mhi) = s.split(m)?;
            let m = if name == "v_mbcnt_lo_u32_b32" {
                mlo
            } else {
                mhi
            };
            let t = s.and(u32, x, m)?;
            let p = s.op1(Op::BitCount, u32, t)?;
            s.add(u32, p, y)?
        }
        "v_bfe_u32" | "v_bfe_i32" => {
            let off = sh(s, y)?;
            let w = sh(s, z)?;
            let zero = s.u32c(0);
            let r = if name == "v_bfe_u32" {
                s.b.bit_field_u_extract(u32, None, x, off, w)?
            } else {
                // off + w > 32 extracts to the top: as the interpreter, x >> off.
                let i32 = s.t.i32;
                let xi = s.as_i32(x)?;
                let r = s.b.bit_field_s_extract(i32, None, xi, off, w)?;
                s.as_u32(r)?
            };
            // BitFieldExtract with offset + count > 32 is undefined: the interpreter gives
            // the shift (unsigned or arithmetic).
            let t = s.add(u32, off, w)?;
            let k32 = s.u32c(32);
            let big = s.cmp(Op::UGreaterThanEqual, t, k32)?;
            let alt = if name == "v_bfe_u32" {
                s.shr(u32, x, off)?
            } else {
                let i32 = s.t.i32;
                let xi = s.as_i32(x)?;
                let r = s.sar(i32, xi, off)?;
                s.as_u32(r)?
            };
            // A field of offset + width < 32 is extracted; `== 32` is the shift too.
            let r = sel(s, big, alt, r)?;
            let w0 = s.cmp(Op::IEqual, w, zero)?;
            sel(s, w0, zero, r)?
        }
        "v_bfi_b32" => {
            let a = s.and(u32, x, y)?;
            let nx = s.not(u32, x)?;
            let b = s.and(u32, nx, z)?;
            s.or(u32, a, b)?
        }
        "v_alignbit_b32" | "v_alignbyte_b32" => {
            let u64 = s.u64();
            let v = s.pack(y, x)?;
            let a = if name == "v_alignbit_b32" {
                sh(s, z)?
            } else {
                let t = and_k(s, z, 3)?;
                let k8 = s.u32c(8);
                s.op2(Op::IMul, u32, t, k8)?
            };
            let a = s.op1(Op::UConvert, u64, a)?;
            let r = s.shr(u64, v, a)?;
            s.op1(Op::UConvert, u32, r)?
        }
        // "D.u = ((S0.u[31:24] + S1.u[31:24] + S2.u[24]) >> 1) << 24 + ...": S2's bit 0 of
        // each byte is the rounding bit (guide 12-123).
        "v_lerp_u8" => {
            let mut r = s.u32c(0);
            for b in 0..4u32 {
                let k = s.u32c(8 * b);
                let xa = s.shr(u32, x, k)?;
                let xa = and_k(s, xa, 0xff)?;
                let ya = s.shr(u32, y, k)?;
                let ya = and_k(s, ya, 0xff)?;
                let za = s.shr(u32, z, k)?;
                let za = and_k(s, za, 1)?;
                let t = s.add(u32, xa, ya)?;
                let t = s.add(u32, t, za)?;
                let one = s.u32c(1);
                let t = s.shr(u32, t, one)?;
                let t = and_k(s, t, 0xff)?;
                let t = s.shl(u32, t, k)?;
                r = s.or(u32, r, t)?;
            }
            r
        }
        "v_sad_u8" | "v_sad_hi_u8" => {
            let mut acc = s.u32c(0);
            for b in 0..4u32 {
                let k = s.u32c(8 * b);
                let xa = s.shr(u32, x, k)?;
                let xa = and_k(s, xa, 0xff)?;
                let ya = s.shr(u32, y, k)?;
                let ya = and_k(s, ya, 0xff)?;
                let d = absdiff(s, xa, ya)?;
                acc = s.add(u32, acc, d)?;
            }
            if name == "v_sad_hi_u8" {
                let k16 = s.u32c(16);
                acc = s.shl(u32, acc, k16)?;
            }
            s.add(u32, acc, z)?
        }
        "v_sad_u16" => {
            let xl = and_k(s, x, 0xffff)?;
            let yl = and_k(s, y, 0xffff)?;
            let k16 = s.u32c(16);
            let xh = s.shr(u32, x, k16)?;
            let yh = s.shr(u32, y, k16)?;
            let a = absdiff(s, xl, yl)?;
            let b = absdiff(s, xh, yh)?;
            let t = s.add(u32, a, b)?;
            s.add(u32, t, z)?
        }
        "v_sad_u32" => {
            let d = absdiff(s, x, y)?;
            s.add(u32, d, z)?
        }
        _ => return Err(unimplemented(o, i, "VALU opcode")),
    }))
}

fn absdiff(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let u32 = s.t.u32;
    let mx = umax(s, a, b)?;
    let mn = umin(s, a, b)?;
    s.sub(u32, mx, mn)
}

/// The cube map opcodes (guide 12-127 to 12-130, as the interpreter).
fn cube(c: &mut Ctx, l: &mut Lane) -> CResult<Out> {
    let name = l.v.name;
    let e = l.e();
    let (cx, cy, cz) = (l.f(c, 0)?, l.f(c, 1)?, l.f(c, 2)?);
    let s = &mut c.s;
    let (ax, ay, az) = (abs(s, cx)?, abs(s, cy)?, abs(s, cz)?);
    let zx = ge(s, az, ax)?;
    let zy = ge(s, az, ay)?;
    let zmaj = band(s, zx, zy)?;
    let yx = ge(s, ay, ax)?;
    let nz = bnot(s, zmaj)?;
    let ymaj = band(s, nz, yx)?;
    let zero = s.u32c(0);
    let xneg = fp::lt(s, cx, zero)?;
    let yneg = fp::lt(s, cy, zero)?;
    let zneg = fp::lt(s, cz, zero)?;
    let r = match name {
        "v_cubeid_f32" => {
            let k = |s: &mut Spv, v: f32| s.u32c(v.to_bits());
            let (k0, k1, k2, k3, k4, k5) = (
                k(s, 0.0),
                k(s, 1.0),
                k(s, 2.0),
                k(s, 3.0),
                k(s, 4.0),
                k(s, 5.0),
            );
            let zv = sel(s, zneg, k5, k4)?;
            let yv = sel(s, yneg, k3, k2)?;
            let xv = sel(s, xneg, k1, k0)?;
            let r = sel(s, ymaj, yv, xv)?;
            sel(s, zmaj, zv, r)?
        }
        "v_cubesc_f32" => {
            let ncx = neg(s, cx)?;
            let ncz = neg(s, cz)?;
            let zv = sel(s, zneg, ncx, cx)?;
            let xv = sel(s, xneg, cz, ncz)?;
            let r = sel(s, ymaj, cx, xv)?;
            sel(s, zmaj, zv, r)?
        }
        "v_cubetc_f32" => {
            let ncy = neg(s, cy)?;
            let ncz = neg(s, cz)?;
            let yv = sel(s, yneg, ncz, cz)?;
            let r = sel(s, ymaj, yv, ncy)?;
            sel(s, zmaj, ncy, r)?
        }
        _ => {
            let m = sel(s, ymaj, cy, cx)?;
            let m = sel(s, zmaj, cz, m)?;
            let two = s.u32c(0x4000_0000);
            if e.m.native() {
                fp::mul_flushed(s, m, two)?
            } else {
                fp::soft_mul(s, m, two)?
            }
        }
    };
    let a = l.inputs(c, 3)?;
    Ok(Out::D(fp::out(&mut c.s, e, r, &a)?))
}

/// `V_DIV_FIXUP_F32` as the guide spells it out (12-119; `interp::valu::div_fixup`).
fn div_fixup(s: &mut Spv, e: Env, q: Word, d: Word, n: Word) -> R<Word> {
    let u32 = s.t.u32;
    let x = s.xor(u32, q, d)?;
    let sg = fp::sign(s, x)?;
    let dn = fp::is_nan(s, d)?;
    let nsn = fp::is_snan(s, n)?;
    let nn = fp::is_nan(s, n)?;
    let dz = fp::is_zero(s, d)?;
    let nz = fp::is_zero(s, n)?;
    let di = fp::is_inf(s, d)?;
    let ni = fp::is_inf(s, n)?;
    let qn = fp::is_nan(s, q)?;
    let inf = s.u32c(INF);
    let sinf = s.or(u32, sg, inf)?;
    let dnan = s.u32c(DEFAULT_NAN);
    let qd = fp::quiet(s, d)?;
    let qnv = fp::quiet(s, n)?;
    let exact = fp::output_exact(s, e, q)?;
    // innermost (last) case first
    let r = sel(s, qn, sinf, exact)?;
    let r = sel(s, di, sg, r)?;
    let r = sel(s, dz, sinf, r)?;
    let zz = band(s, dz, nz)?;
    let ii = band(s, di, ni)?;
    let bad = bor(s, zz, ii)?;
    let r = sel(s, bad, dnan, r)?;
    let r = sel(s, nn, qnv, r)?;
    let nsn_not = bnot(s, nsn)?;
    let first = band(s, dn, nsn_not)?;
    sel(s, first, qd, r)
}

/// Whether `v_div_scale_f32` needs no scaling (`interp::valu`, ASSUMED there).
fn div_scale_ok(s: &mut Spv, den: Word, num: Word) -> R<Word> {
    let u32 = s.t.u32;
    let i32 = s.t.i32;
    // normal(t) = t == 0 || t is normal
    let normal = |s: &mut Spv, t: Word| -> R<Word> {
        let z = fp::is_zero(s, t)?;
        let ex = and_k(s, t, INF)?;
        let zero = s.u32c(0);
        let nz = s.cmp(Op::INotEqual, ex, zero)?;
        let inf = s.u32c(INF);
        let ni = s.cmp(Op::INotEqual, ex, inf)?;
        let nrm = band(s, nz, ni)?;
        bor(s, z, nrm)
    };
    let is_normal = |s: &mut Spv, t: Word| -> R<Word> {
        let z = fp::is_zero(s, t)?;
        let n = normal(s, t)?;
        let nz = bnot(s, z)?;
        band(s, n, nz)
    };
    let ex = |s: &mut Spv, t: Word| -> R<Word> {
        let k23 = s.u32c(23);
        let v = s.shr(u32, t, k23)?;
        let v = and_k(s, v, 0xff)?;
        s.as_i32(v)
    };
    let nd = normal(s, den)?;
    let dz = fp::is_zero(s, den)?;
    let dnz = bnot(s, dz)?;
    let nn = normal(s, num)?;
    let numz = fp::is_zero(s, num)?;
    let en = ex(s, num)?;
    let ed = ex(s, den)?;
    let diff = s.op2(Op::ISub, i32, en, ed)?;
    let c96 = s.i32c(96);
    let small = s.cmp(Op::SLessThan, diff, c96)?;
    let q = fp::native2(s, Op::FDiv, num, den)?;
    let qn = is_normal(s, q)?;
    let one = s.u32c(ONE);
    let r = fp::native2(s, Op::FDiv, one, den)?;
    let rn = is_normal(s, r)?;
    let c23 = s.i32c(23);
    let big = s.cmp(Op::SGreaterThan, en, c23)?;
    let q_ok = band(s, small, qn)?;
    let q_ok = band(s, q_ok, rn)?;
    let q_ok = band(s, q_ok, big)?;
    let q_ok = bor(s, numz, q_ok)?;
    let ok = band(s, nd, dnz)?;
    let ok = band(s, ok, nn)?;
    band(s, ok, q_ok)
}

/// The transcendental and reciprocal opcodes on a flushed input. The guide gives no
/// precision; the interpreter computes correctly rounded (or f64-rounded) values and the
/// host its own approximations, so results may differ by a few ULP (compared with a
/// budget, `Q-transcendental-precision`). Inputs where the host functions are undefined
/// (zero, negative, infinite) get their IEEE results explicitly.
fn transcendental(s: &mut Spv, name: &str, x: Word) -> R<Word> {
    let u32 = s.t.u32;
    let z = fp::is_zero(s, x)?;
    let sg = fp::sign(s, x)?;
    let neg = fp::is_neg(s, x)?;
    let nz = bnot(s, z)?;
    let negnz = band(s, neg, nz)?;
    let inf = fp::is_inf(s, x)?;
    let pinf = s.u32c(INF);
    let ninf = s.u32c(0xff80_0000);
    let qnan = s.u32c(0x7fc0_0000);
    let one = s.u32c(ONE);
    let zero = s.u32c(0);
    let sinf = s.or(u32, sg, pinf)?;
    // rcp: 1/x with a zero, an infinity and a tiny result handled on bits.
    let rcp = |s: &mut Spv| -> R<Word> {
        let r = fp::native2(s, Op::FDiv, one, x)?;
        let t = fp::is_tiny(s, r)?;
        let r = sel(s, t, sg, r)?;
        let r = sel(s, inf, sg, r)?;
        sel(s, z, sinf, r)
    };
    let clamp_max = |s: &mut Spv, r: Word| -> R<Word> {
        let i = fp::is_inf(s, r)?;
        let rs = fp::sign(s, r)?;
        let m = s.u32c(MAX);
        let v = s.or(u32, rs, m)?;
        sel(s, i, v, r)
    };
    let rsq = |s: &mut Spv| -> R<Word> {
        let q = fp::native_ext(s, glsl::SQRT, &[x])?;
        let r = fp::native2(s, Op::FDiv, one, q)?;
        let r = sel(s, inf, zero, r)?;
        let r = sel(s, negnz, qnan, r)?;
        sel(s, z, sinf, r)
    };
    let log = |s: &mut Spv| -> R<Word> {
        let r = fp::native_ext(s, glsl::LOG2, &[x])?;
        let pos_inf = s.cmp(Op::IEqual, x, pinf)?;
        let r = sel(s, pos_inf, pinf, r)?;
        let r = sel(s, negnz, qnan, r)?;
        sel(s, z, ninf, r)
    };
    Ok(match name {
        "v_exp_f32" | "v_exp_legacy_f32" => {
            let r = fp::native_ext(s, glsl::EXP2, &[x])?;
            let pos_inf = s.cmp(Op::IEqual, x, pinf)?;
            let neg_inf = s.cmp(Op::IEqual, x, ninf)?;
            let r = sel(s, pos_inf, pinf, r)?;
            let r = sel(s, neg_inf, zero, r)?;
            sel(s, z, one, r)?
        }
        "v_log_f32" | "v_log_legacy_f32" => log(s)?,
        "v_log_clamp_f32" => {
            let r = log(s)?;
            let mi = s.cmp(Op::IEqual, r, ninf)?;
            let m = s.u32c(0xff7f_ffff);
            sel(s, mi, m, r)?
        }
        "v_rcp_f32" | "v_rcp_iflag_f32" => rcp(s)?,
        "v_rcp_clamp_f32" => {
            let r = rcp(s)?;
            clamp_max(s, r)?
        }
        "v_rcp_legacy_f32" => {
            let r = rcp(s)?;
            let i = fp::is_inf(s, r)?;
            let rs = fp::sign(s, r)?;
            let r = sel(s, i, rs, r)?;
            sel(s, z, zero, r)?
        }
        "v_rsq_f32" => rsq(s)?,
        "v_rsq_clamp_f32" => {
            let r = rsq(s)?;
            clamp_max(s, r)?
        }
        "v_rsq_legacy_f32" => {
            let r = rsq(s)?;
            let r = clamp_max(s, r)?;
            sel(s, z, zero, r)?
        }
        "v_sqrt_f32" => {
            let r = fp::native_ext(s, glsl::SQRT, &[x])?;
            let r = sel(s, negnz, qnan, r)?;
            sel(s, z, x, r)?
        }
        _ => {
            // "Input must be normalized from radians by dividing by 2*PI. Valid input
            // domain [-256, +256] ... Out of range input results in float 0" (V_SIN_F32,
            // 12-107; V_COS_F32, 12-77: "float 1"); "float 0" is +0 whatever the sign
            // (ASSUMED, as the interpreter). Inside the domain the revolutions are
            // reduced exactly first (t - round(t)).
            let sin = name == "v_sin_f32";
            let n = fp::is_nan(s, x)?;
            let ax = abs(s, x)?;
            let k256 = s.u32c(256.0f32.to_bits());
            let far = s.cmp(Op::UGreaterThan, ax, k256)?;
            let rn = fp::native_ext(s, glsl::ROUND_EVEN, &[x])?;
            let u = fp::native2(s, Op::FSub, x, rn)?;
            let tau = s.u32c(std::f32::consts::TAU.to_bits());
            let a = fp::native2(s, Op::FMul, u, tau)?;
            let r = fp::native_ext(s, if sin { glsl::SIN } else { glsl::COS }, &[a])?;
            // At a whole number of turns inside the domain (u = 0, including x = -0) sin
            // is a zero with x's sign, as the interpreter's exact reduction gives.
            let r = if sin {
                let uz = fp::is_zero(s, u)?;
                sel(s, uz, sg, r)?
            } else {
                r
            };
            let outv = if sin { zero } else { one };
            let r = sel(s, far, outv, r)?;
            sel(s, n, x, r)?
        }
    })
}

/// A compare (`interp::valu::compare`).
fn compare(c: &mut Ctx, l: &mut Lane, rest: &str) -> CResult<Out> {
    let (o, i) = (l.o, l.i);
    let rest = rest
        .strip_prefix("sx_")
        .or_else(|| rest.strip_prefix("s_"))
        .or_else(|| rest.strip_prefix("x_"))
        .or_else(|| rest.strip_prefix('_'))
        .unwrap_or(rest);
    let (op, ty) = rest.rsplit_once('_').unwrap_or((rest, ""));
    if op == "class" {
        if ty != "f32" {
            return Err(unimplemented(o, i, "v_cmp_class on doubles"));
        }
        let t = l.f(c, 0)?;
        let m = l.a(c, 1)?;
        let s = &mut c.s;
        let u32 = s.t.u32;
        let k = |s: &mut Spv, v: u32| s.u32c(v);
        let negb = {
            let sg = fp::sign(s, t)?;
            s.nz(sg)?
        };
        let sn = fp::is_snan(s, t)?;
        let qn = fp::is_nan(s, t)?;
        let inf = fp::is_inf(s, t)?;
        let z = fp::is_zero(s, t)?;
        let d = fp::is_denorm(s, t)?;
        let pick = |s: &mut Spv, a: u32, b: u32| -> R<Word> {
            let (ka, kb) = (k(s, a), k(s, b));
            sel(s, negb, ka, kb)
        };
        let normal = pick(s, 3, 8)?;
        let den = pick(s, 4, 7)?;
        let zer = pick(s, 5, 6)?;
        let inff = pick(s, 2, 9)?;
        let c = sel(s, d, den, normal)?;
        let c = sel(s, z, zer, c)?;
        let c = sel(s, inf, inff, c)?;
        let one = k(s, 1);
        let c = sel(s, qn, one, c)?;
        let zero = k(s, 0);
        let c = sel(s, sn, zero, c)?;
        let v = s.shr(u32, m, c)?;
        let v = s.and(u32, v, one)?;
        return Ok(Out::Bit(s.nz(v)?));
    }
    let ord = |s: &mut Spv, lt: Word, eq: Word, gt: Word| -> R<Option<Word>> {
        Ok(Some(match op {
            "f" => s.boolc(false),
            "lt" => lt,
            "eq" => eq,
            "le" => bor(s, lt, eq)?,
            "gt" => gt,
            "lg" => bor(s, lt, gt)?,
            "ge" => bor(s, gt, eq)?,
            "tru" => s.boolc(true),
            _ => return Ok(None),
        }))
    };
    let r = match ty {
        "f32" => {
            let (x, y) = (l.f(c, 0)?, l.f(c, 1)?);
            let s = &mut c.s;
            let lt = fp::lt(s, x, y)?;
            let eq = fp::eq(s, x, y)?;
            let gt = fp::lt(s, y, x)?;
            let un = fp::unordered(s, x, y)?;
            match op {
                // The guide's "U: D = (!isNaN(S0) || !isNaN(S1))" is read as "unordered"
                // (erratum, open question), as the interpreter.
                "o" => bnot(s, un)?,
                "u" => un,
                "nge" => {
                    let t = bor(s, gt, eq)?;
                    bnot(s, t)?
                }
                "nlg" => {
                    let t = bor(s, lt, gt)?;
                    bnot(s, t)?
                }
                "ngt" => bnot(s, gt)?,
                "nle" => {
                    let t = bor(s, lt, eq)?;
                    bnot(s, t)?
                }
                "neq" => bnot(s, eq)?,
                "nlt" => bnot(s, lt)?,
                _ => ord(s, lt, eq, gt)?.ok_or_else(|| unimplemented(o, i, "compare op"))?,
            }
        }
        "i32" | "u32" => {
            let (x, y) = (l.a(c, 0)?, l.a(c, 1)?);
            let s = &mut c.s;
            let (lt, gt) = if ty == "i32" {
                let (xi, yi) = (s.as_i32(x)?, s.as_i32(y)?);
                (
                    s.cmp(Op::SLessThan, xi, yi)?,
                    s.cmp(Op::SGreaterThan, xi, yi)?,
                )
            } else {
                (s.cmp(Op::ULessThan, x, y)?, s.cmp(Op::UGreaterThan, x, y)?)
            };
            let eq = s.cmp(Op::IEqual, x, y)?;
            ord(s, lt, eq, gt)?.ok_or_else(|| unimplemented(o, i, "compare op"))?
        }
        "i64" | "u64" => {
            let lit = if ty == "i64" { Wide::Sign } else { Wide::Zero };
            let x = l.src64(c, 0, lit)?;
            let y = l.src64(c, 1, lit)?;
            let s = &mut c.s;
            let (lt, gt) = if ty == "i64" {
                let i64 = s.b.type_int(64, 1);
                let xi = s.op1(Op::Bitcast, i64, x)?;
                let yi = s.op1(Op::Bitcast, i64, y)?;
                (
                    s.cmp(Op::SLessThan, xi, yi)?,
                    s.cmp(Op::SGreaterThan, xi, yi)?,
                )
            } else {
                (s.cmp(Op::ULessThan, x, y)?, s.cmp(Op::UGreaterThan, x, y)?)
            };
            let eq = s.cmp(Op::IEqual, x, y)?;
            ord(s, lt, eq, gt)?.ok_or_else(|| unimplemented(o, i, "compare op"))?
        }
        _ => return Err(unimplemented(o, i, "compare type")),
    };
    Ok(Out::Bit(r))
}

/// The VOP3 output modifiers of a float result (`interp::valu`): OMOD (not on NaN), then
/// CLAMP.
pub(super) fn modifiers(c: &mut Ctx, l: &Lane, x: Word) -> CResult<Word> {
    let e = l.e();
    let s = &mut c.s;
    let mut x = x;
    if l.v.omod != 0 {
        let k = s.u32c(match l.v.omod {
            1 => 0x4000_0000, // 2
            2 => 0x4080_0000, // 4
            _ => 0x3f00_0000, // 0.5
        });
        let r = if e.m.native() {
            fp::mul_flushed(s, x, k)?
        } else {
            fp::soft_mul(s, x, k)?
        };
        let r = fp::out(s, e, r, &[x])?;
        let n = fp::is_nan(s, x)?;
        x = sel(s, n, x, r)?;
    }
    if l.v.clamp {
        x = fp::clamp(s, x, e.m.dx10_clamp)?;
    }
    Ok(x)
}
