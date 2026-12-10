// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Vector ALU: VOP2, VOP1, VOPC and VOP3 (port 8b), as `opgpu_gcn::interp` (`interp/valu.rs`)
//! computes them, lane by lane; each invocation computes its own lane.
//!
//! An instruction is normalised as the interpreter does ([`V`]): VOP2 `v_madmk_f32`/
//! `v_madak_f32` become the `v_mad_f32` they describe, `v_mac_f32` reads its destination
//! as the third source. Sources are read lazily ([`Lane`]): a mask source (`v_cndmask`, a
//! carry-in) is read as this lane's bit only, so a per-lane mask from a compare feeds it
//! exactly. A VGPR result is written only in lanes in EXEC (`OpSelect`); a compare or
//! carry-out writes this lane's bit of its 64-bit destination (`mask.rs`).
//!
//! Refused, by name: every `_f64` opcode (the host has no f64, chapter 09; the
//! interpreter does not implement them either); the cross-lane `v_readlane_b32`,
//! `v_writelane_b32` and `v_readfirstlane_b32` (design note, class W1); MODE.IEEE = 1, a
//! round mode other than nearest even, and MODE float fields that are not known when the
//! module is built (chapter 09). Where MODE keeps f32 denormals, only the opcodes in
//! [`DENORM_OK`] have an exact lowering; the rest are refused.

pub(crate) mod fp;
mod native;
mod ops;

use opgpu_gcn::decode::{Body, Instruction};
use opgpu_gcn::interp::{modifier_error, vop_types};
use opgpu_gcn::Operand;
use rspirv::spirv::{Op, Word};

use crate::abi::{Half, Spread, StateReg};
use crate::mask;
use crate::regs::{unimplemented, unsupported, CResult, Ctx, Wide};
pub(crate) use fp::Env;
use fp::Mode;

/// A VALU instruction in one shape (`interp::valu::V`).
pub(crate) struct V {
    pub name: &'static str,
    /// The VGPR destination, or the scalar one of a compare.
    pub dst: Operand,
    /// The scalar destination of a carry-out or of `v_div_scale_f32`.
    pub sdst: Option<Operand>,
    pub src: [Operand; 3],
    pub abs: u8,
    pub neg: u8,
    pub clamp: bool,
    pub omod: u8,
    pub vop3: bool,
    /// Sources the opcode reads as 32-bit values.
    pub nsrc: usize,
}

fn normalized_name(name: &'static str) -> &'static str {
    match name {
        "v_madmk_f32" | "v_madak_f32" => "v_mad_f32",
        n => n,
    }
}

fn norm(i: &Instruction) -> V {
    let name = i.name();
    let none = Operand::Int(0);
    match i.body {
        Body::Vop2 {
            vdst,
            src0,
            vsrc1,
            k,
        } => {
            let src = match (name, k) {
                ("v_madmk_f32", Some(k)) => [src0, Operand::Literal(k), vsrc1],
                ("v_madak_f32", Some(k)) => [src0, vsrc1, Operand::Literal(k)],
                ("v_addc_u32" | "v_subb_u32" | "v_subbrev_u32", _) => [src0, vsrc1, Operand::VccLo],
                ("v_cndmask_b32", _) => [src0, vsrc1, Operand::VccLo],
                ("v_mac_f32" | "v_mac_legacy_f32", _) => [src0, vsrc1, vdst],
                _ => [src0, vsrc1, none],
            };
            let carry = matches!(
                name,
                "v_add_i32"
                    | "v_sub_i32"
                    | "v_subrev_i32"
                    | "v_addc_u32"
                    | "v_subb_u32"
                    | "v_subbrev_u32"
            );
            let name = normalized_name(name);
            V {
                name,
                dst: vdst,
                sdst: carry.then_some(Operand::VccLo),
                src,
                abs: 0,
                neg: 0,
                clamp: false,
                omod: 0,
                vop3: false,
                nsrc: sources(name, 2),
            }
        }
        Body::Vop1 { vdst, src0 } => V {
            name,
            dst: vdst,
            sdst: None,
            src: [src0, none, none],
            abs: 0,
            neg: 0,
            clamp: false,
            omod: 0,
            vop3: false,
            nsrc: 1,
        },
        Body::Vopc { src0, vsrc1 } => V {
            name,
            dst: Operand::VccLo,
            sdst: None,
            src: [src0, vsrc1, none],
            abs: 0,
            neg: 0,
            clamp: false,
            omod: 0,
            vop3: false,
            nsrc: 2,
        },
        Body::Vop3 {
            vdst,
            sdst,
            src,
            abs,
            neg,
            clamp,
            omod,
        } => {
            let mut src = src;
            if name == "v_mac_f32" || name == "v_mac_legacy_f32" {
                src[2] = vdst;
            }
            // Opcodes 0-255 are compares, 256-319 VOP2, 320-383 VOP3-only, 384+ VOP1.
            let n = match i.op {
                0..=255 => 2,
                256..=319 => sources(name, 2),
                320..=383 => sources(name, 3),
                _ => 1,
            };
            V {
                name,
                dst: vdst,
                sdst,
                src,
                abs,
                neg,
                clamp,
                omod,
                vop3: true,
                nsrc: n,
            }
        }
        _ => unreachable!("VALU body"),
    }
}

/// The number of 32-bit value sources of a VOP2 or VOP3-only opcode (`default` otherwise).
fn sources(name: &str, default: usize) -> usize {
    match name {
        "v_mad_f32" | "v_mac_f32" | "v_mac_legacy_f32" => 3,
        // src2 is a mask or a 64-bit value, read by the lowering.
        "v_cndmask_b32" | "v_addc_u32" | "v_subb_u32" | "v_subbrev_u32" => 2,
        "v_mul_lo_u32" | "v_mul_hi_u32" | "v_mul_lo_i32" | "v_mul_hi_i32" | "v_lshl_b64"
        | "v_lshr_b64" | "v_ashr_i64" | "v_mad_u64_u32" | "v_mad_i64_i32" => 2,
        _ => default,
    }
}

/// Float opcodes lowered exactly when MODE keeps f32 denormals: integer code, or the
/// integer IEEE multiply and add of `fp.rs`. Compares are all exact.
const DENORM_OK: &[&str] = &[
    "v_add_f32",
    "v_sub_f32",
    "v_subrev_f32",
    "v_mul_f32",
    "v_mul_legacy_f32",
    "v_mad_f32",
    "v_mac_f32",
    "v_mad_legacy_f32",
    "v_mac_legacy_f32",
    "v_min_f32",
    "v_max_f32",
    "v_min_legacy_f32",
    "v_max_legacy_f32",
    "v_min3_f32",
    "v_max3_f32",
    "v_med3_f32",
    "v_ldexp_f32",
    "v_frexp_mant_f32",
    "v_frexp_exp_i32_f32",
    "v_cubeid_f32",
    "v_cubesc_f32",
    "v_cubetc_f32",
    "v_cubema_f32",
    "v_div_fixup_f32",
    "v_cvt_f16_f32",
    "v_cvt_f32_f16",
    "v_cvt_pkrtz_f16_f32",
    "v_cvt_pknorm_i16_f32",
    "v_cvt_pknorm_u16_f32",
    "v_cvt_pk_u8_f32",
    "v_cvt_off_f32_i4",
    "v_cvt_f32_ubyte0",
    "v_cvt_f32_ubyte1",
    "v_cvt_f32_ubyte2",
    "v_cvt_f32_ubyte3",
    "v_cvt_f32_i32",
    "v_cvt_f32_u32",
    "v_cvt_i32_f32",
    "v_cvt_u32_f32",
    "v_cvt_flr_i32_f32",
    "v_cvt_rpi_i32_f32",
];

/// The float environment of a float instruction, or the reason it is refused.
fn env(c: &Ctx, o: usize, i: &Instruction, name: &str) -> CResult<Env> {
    let e = base_env(c, o, i)?;
    if !e.m.native()
        && !name.starts_with("v_cmp")
        && !DENORM_OK.contains(&name)
        && !(c.s.float_mode == crate::FloatMode::Fast && native::handles(name))
    {
        return Err(unsupported(
            o,
            i,
            "MODE keeps f32 denormals and this opcode has no exact lowering for them \
             (soft float covers add, multiply, mad)",
        ));
    }
    Ok(e)
}

/// The float environment from the static MODE: refused when it is unknown, with IEEE
/// set, or with a round mode other than nearest even (chapter 09).
pub(crate) fn base_env(c: &Ctx, o: usize, i: &Instruction) -> CResult<Env> {
    let Some(mode) = c.flow.mode else {
        return Err(unsupported(
            o,
            i,
            "MODE float fields written from a register: the lowering needs them when the \
             module is built",
        ));
    };
    let m = Mode::of(mode);
    if m.ieee
        && !(c.s.float_mode == crate::FloatMode::Fast && native::handles(normalized_name(i.name())))
    {
        return Err(unsupported(
            o,
            i,
            "MODE.IEEE = 1 (chapter 09: a named error)",
        ));
    }
    if m.round != 0 {
        return Err(unsupported(
            o,
            i,
            "single-precision round mode other than nearest even",
        ));
    }
    Ok(Env {
        m,
        nan: c.launch.nan,
    })
}

/// The result of one lane.
pub(crate) enum Out {
    /// A 32-bit result (u32).
    D(Word),
    /// A 64-bit result (u64) in a VGPR pair.
    D64(Word),
    /// A 32-bit result and a carry/flag bit (bool).
    DC(Word, Word),
    /// A 64-bit result and a carry bit.
    D64C(Word, Word),
    /// A compare bit (bool).
    Bit(Word),
}

/// The sources of one lane, read on first use.
pub(crate) struct Lane<'v> {
    pub v: &'v V,
    pub o: usize,
    pub i: &'v Instruction,
    pub fsrc: u8,
    pub env: Option<Env>,
    pub live: Word,
    bits: [Option<Word>; 3],
}

impl Lane<'_> {
    /// Source `k`'s bits after ABS/NEG (applied to float sources only).
    pub fn a(&mut self, c: &mut Ctx, k: usize) -> CResult<Word> {
        if let Some(w) = self.bits[k] {
            return Ok(w);
        }
        debug_assert!(k < self.v.nsrc, "{}: source {k}", self.v.name);
        let mut x = read(c, self.o, self.i, self.v.src[k])?;
        if self.fsrc >> k & 1 == 1 {
            let u32 = c.s.t.u32;
            if self.v.abs >> k & 1 == 1 {
                let m = c.s.u32c(0x7fff_ffff);
                x = c.s.and(u32, x, m)?;
            }
            if self.v.neg >> k & 1 == 1 {
                let m = c.s.u32c(0x8000_0000);
                x = c.s.xor(u32, x, m)?;
            }
        }
        self.bits[k] = Some(x);
        Ok(x)
    }

    /// Source `k` as the ALU sees it: input flushing (`Mode::input`).
    pub fn f(&mut self, c: &mut Ctx, k: usize) -> CResult<Word> {
        let x = self.a(c, k)?;
        let e = self.e();
        Ok(fp::input(&mut c.s, e, x)?)
    }

    /// The float environment (only float opcodes ask).
    pub fn e(&self) -> Env {
        self.env.expect("float opcode")
    }

    /// The first `n` sources' bits, for the NaN rule.
    pub fn inputs(&mut self, c: &mut Ctx, n: usize) -> CResult<Vec<Word>> {
        (0..n).map(|k| self.a(c, k)).collect()
    }

    /// A 64-bit source: a VGPR pair, or a scalar (`interp::valu::src64`).
    pub fn src64(&mut self, c: &mut Ctx, k: usize, lit: Wide) -> CResult<Word> {
        match self.v.src[k] {
            Operand::Vgpr(n) => {
                let hi = n.checked_add(1).ok_or_else(|| {
                    unsupported(self.o, self.i, "VGPR outside the wave's allocation")
                })?;
                let a = match uniform_word(c, n) {
                    Some(w) => w,
                    None => c.get(StateReg::Vgpr(n))?,
                };
                let b = match uniform_word(c, hi) {
                    Some(w) => w,
                    None => c.get(StateReg::Vgpr(hi))?,
                };
                Ok(c.s.pack(a, b)?)
            }
            op => c.src64(self.o, self.i, op, lit),
        }
    }

    /// This lane's bit of the mask source `k` (VCC in VOP2, an SGPR pair in VOP3).
    pub fn mask(&mut self, c: &mut Ctx, k: usize) -> CResult<Word> {
        let op = self.v.src[k];
        match op {
            Operand::VccLo => c.lane_bit(self.o, StateReg::Vcc(Half::Lo), StateReg::Vcc(Half::Hi)),
            Operand::ExecLo => {
                c.lane_bit(self.o, StateReg::Exec(Half::Lo), StateReg::Exec(Half::Hi))
            }
            Operand::Sgpr(n) => {
                if n % 2 == 1 || n > 102 {
                    return Err(unsupported(
                        self.o,
                        self.i,
                        "64-bit operand at an odd or last SGPR",
                    ));
                }
                c.lane_bit(self.o, StateReg::Sgpr(n), StateReg::Sgpr(n + 1))
            }
            _ => {
                let v = c.src64(self.o, self.i, op, Wide::Zero)?;
                let l = c.lane(self.o)?;
                let (u32, k63) = (c.s.t.u32, c.s.u32c(63));
                let l = c.s.and(u32, l, k63)?;
                let u64 = c.s.u64();
                let sh = c.s.shr(u64, v, l)?;
                let one = c.s.u64c(1);
                let b = c.s.and(u64, sh, one)?;
                Ok(c.s.nz64(b)?)
            }
        }
    }
}

/// A 32-bit source of this lane: a VGPR (its uniform value when it has one), or a scalar
/// operand.
fn read(c: &mut Ctx, o: usize, i: &Instruction, op: Operand) -> CResult<Word> {
    match op {
        Operand::Vgpr(n) => match uniform_word(c, n) {
            Some(w) => Ok(w),
            None => c.get(StateReg::Vgpr(n)),
        },
        _ => c.src(o, i, op),
    }
}

/// The register pair of a 64-bit scalar destination (`interp::swrite64`).
fn pair(o: usize, i: &Instruction, op: Operand) -> CResult<(StateReg, StateReg)> {
    match op {
        Operand::VccLo => Ok((StateReg::Vcc(Half::Lo), StateReg::Vcc(Half::Hi))),
        Operand::ExecLo => Ok((StateReg::Exec(Half::Lo), StateReg::Exec(Half::Hi))),
        Operand::Sgpr(n) if n % 2 == 0 && n < 103 => Ok((StateReg::Sgpr(n), StateReg::Sgpr(n + 1))),
        Operand::Sgpr(_) => Err(unsupported(o, i, "64-bit destination at an odd SGPR")),
        Operand::FlatScratchLo => Err(unsupported(
            o,
            i,
            "flat_scratch and trap registers are not modelled",
        )),
        _ => Err(unsupported(o, i, "not a 64-bit scalar destination")),
    }
}

pub(crate) fn emit(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    let v = norm(i);
    let name = v.name;
    if name.contains("_f64") {
        return Err(unsupported(
            o,
            i,
            "double precision: the host has no f64 (chapter 09)",
        ));
    }
    if name.contains("_f16") && !name.starts_with("v_cvt") {
        return Err(unimplemented(o, i, "half-precision VALU"));
    }
    if matches!(
        name,
        "v_readlane_b32" | "v_writelane_b32" | "v_readfirstlane_b32"
    ) {
        return Err(unsupported(
            o,
            i,
            "a cross-lane operation (needs the whole wave; design note W1)",
        ));
    }
    if matches!(name, "v_movrels_b32" | "v_movreld_b32" | "v_movrelsd_b32") {
        return movrel(c, o, i, &v);
    }
    // The interpreter's operand-type table, shared so that both sides refuse the same
    // modifiers (guide 6.2.1-6.2.2, page 6-3).
    let Some(t) = vop_types(name) else {
        return Err(unimplemented(
            o,
            i,
            "VALU opcode without an operand-type entry",
        ));
    };
    let (fsrc, fdst) = (t.fsrc, t.fdst);
    if v.vop3 {
        if let Some(why) = modifier_error(t, v.abs, v.neg, v.clamp, v.omod) {
            return Err(unsupported(o, i, why));
        }
    }
    // CNDMASK and MOV permit sign modifiers but copy raw bits. Their admission
    // must not depend on float MODE, flush denormals or canonicalize NaNs.
    let bit_copy = matches!(name, "v_cndmask_b32" | "v_mov_b32");
    let env = if !bit_copy && (fsrc != 0 || fdst || t.hsrc != 0 || t.hdst) {
        Some(env(c, o, i, name)?)
    } else {
        None
    };
    // Decision O-3: whether every source is the same in every lane in EXEC, before the
    // destination may overwrite one.
    let uniform = uniform_sources(c, &v);
    let live = c.live(o)?;
    let mut l = Lane {
        v: &v,
        o,
        i,
        fsrc,
        env,
        live,
        bits: [None; 3],
    };
    let r = ops::lane(c, &mut l)?;
    let bt = c.s.t.bool;
    match r {
        Out::Bit(b) => {
            // VCC[n] = EXEC[n] & test (guide 3.9). "All V_CMPX instructions write the result
            // of their comparison ... to both an SGPR (or VCC) and the EXEC mask" (6.2.2,
            // page 6-3); V_CMPSX: "Signal on any NaN. Also write EXEC." (table 12.1,
            // page 12-111).
            let (lo, hi) = pair(o, i, v.dst)?;
            let cmpx = name.starts_with("v_cmpx") || name.starts_with("v_cmpsx");
            // v_cmpx makes EXEC a subset of what it was: its bound stays.
            let bound = c.flow.within.get(&StateReg::Exec(Half::Lo)).copied();
            let (el, eh) = (StateReg::Exec(Half::Lo), StateReg::Exec(Half::Hi));
            let exec_wave = c.spread(el) == Spread::Wave
                && c.spread(eh) == Spread::Wave
                && !c.diverged(el)
                && !c.diverged(eh);
            if uniform && exec_wave {
                // The test is the same in every lane: the mask is EXEC or 0, a wave-wide
                // value every invocation computes alike.
                let e = c.exec()?;
                let u64 = c.s.u64();
                let z = c.s.u64c(0);
                let m = c.s.select(u64, b, e, z)?;
                c.set64(lo, hi, m)?;
                if cmpx {
                    c.set64(el, eh, m)?;
                }
            } else {
                // Decision O-3 under a per-lane EXEC that is not 0 in any wave with an
                // effect here (`Flow::wave_nonzero`, the T != 0 side of a W3 kill): with
                // uniform sources the mask is EXEC AND U, U = test ? -1 : 0, the same in
                // every invocation. "Mask != 0" is then "test" in every such wave, the
                // answer `s_and_b64 d, exec, U` gives (`salu.rs`). Read before the write.
                // Not under a VSKIP test: the compare may then not run (as `mark_uniform`).
                let exec_and = uniform
                    && !cmpx
                    && !c.vskip_possible
                    && lo != el
                    && !c.diverged(el)
                    && !c.diverged(eh)
                    && c.flow.wave_nonzero.contains(&el);
                let bit = c.s.op2(Op::LogicalAnd, bt, live, b)?;
                mask::write_lane(c, o, lo, hi, bit)?;
                if cmpx {
                    mask::write_lane(c, o, el, eh, bit)?;
                }
                if exec_and {
                    let set = c.s.bit(b)?;
                    let var = c.shadow(lo);
                    c.s.store(var, set)?;
                    c.flow.exec_and.insert(lo);
                }
            }
            if let (true, Some(b)) = (cmpx, bound) {
                c.flow.within.insert(el, b);
            }
        }
        Out::D(x) | Out::DC(x, _) => {
            let x = if fdst && v.vop3 {
                ops::modifiers(c, &l, x)?
            } else {
                x
            };
            write(c, o, i, v.dst, 0, live, x)?;
            if let Out::DC(_, cy) = r {
                carry(c, o, i, &v, live, cy)?;
            }
            mark_uniform(c, &v, uniform, &[x]);
        }
        Out::D64(x) | Out::D64C(x, _) => {
            let (lo, hi) = c.s.split(x)?;
            write(c, o, i, v.dst, 0, live, lo)?;
            write(c, o, i, v.dst, 1, live, hi)?;
            if let Out::D64C(_, cy) = r {
                carry(c, o, i, &v, live, cy)?;
            }
            mark_uniform(c, &v, uniform, &[lo, hi]);
        }
    }
    Ok(())
}

/// Opcodes whose result depends on the lane beyond its sources' values.
const LANE_DEPENDENT: &[&str] = &[
    "v_mbcnt_lo_u32_b32",
    "v_mbcnt_hi_u32_b32",
    "v_cndmask_b32",
    "v_addc_u32",
    "v_subb_u32",
    "v_subbrev_u32",
    "v_div_fmas_f32",
];

/// Whether every source of `v` holds the same value in every lane in EXEC, outside
/// per-lane control flow (the light uniformity analysis, decision O-3): constants, SGPRs
/// (and VCC, EXEC, M0 as values) that are wave-wide and not diverged, and VGPRs written by
/// such an instruction since EXEC last changed.
fn uniform_sources(c: &Ctx, v: &V) -> bool {
    if c.divergent() > 0 || LANE_DEPENDENT.contains(&v.name) {
        return false;
    }
    let wide = |k: usize| -> bool {
        match v.name {
            "v_lshl_b64" | "v_lshr_b64" | "v_ashr_i64" => k == 0,
            "v_mad_u64_u32" | "v_mad_i64_i32" => k == 2,
            n => n.starts_with("v_cmp") && (n.ends_with("_i64") || n.ends_with("_u64")),
        }
    };
    let n = match v.name {
        "v_mad_u64_u32" | "v_mad_i64_i32" => 3,
        _ => v.nsrc,
    };
    (0..n).all(|k| operand_uniform(c, v.src[k], wide(k)))
}

fn operand_uniform(c: &Ctx, op: Operand, wide: bool) -> bool {
    let scalar = |r: StateReg| c.spread(r) == Spread::Wave && !c.diverged(r);
    match op {
        Operand::Int(_) | Operand::Float(_) | Operand::Literal(_) => true,
        Operand::Vgpr(n) => {
            let ok = |n: u8| uniform_word(c, n).is_some();
            ok(n) && (!wide || n.checked_add(1).is_some_and(ok))
        }
        Operand::Sgpr(n) => scalar(StateReg::Sgpr(n)) && (!wide || scalar(StateReg::Sgpr(n + 1))),
        Operand::VccLo | Operand::VccHi | Operand::Vccz => {
            scalar(StateReg::Vcc(Half::Lo)) && scalar(StateReg::Vcc(Half::Hi))
        }
        Operand::ExecLo | Operand::ExecHi | Operand::Execz => {
            scalar(StateReg::Exec(Half::Lo)) && scalar(StateReg::Exec(Half::Hi))
        }
        Operand::M0 => scalar(StateReg::M0),
        Operand::Scc => scalar(StateReg::Scc),
        _ => false,
    }
}

/// The uniform value of VGPR `n` in this EXEC epoch, if it has one.
pub(crate) fn uniform_word(c: &Ctx, n: u8) -> Option<Word> {
    match c.flow.uniform.get(&n) {
        Some(&(e, w)) if e == c.flow.epoch => Some(w),
        _ => None,
    }
}

/// Record the destination VGPRs of `v` (values `xs`) as uniform in this EXEC epoch, or
/// not. Under a VSKIP test the value is computed in a conditional block, which does not
/// dominate what follows: no record then.
fn mark_uniform(c: &mut Ctx, v: &V, uniform: bool, xs: &[Word]) {
    let Operand::Vgpr(d) = v.dst else { return };
    for (k, &x) in xs.iter().enumerate() {
        let Some(r) = d.checked_add(k as u8) else {
            return;
        };
        if uniform && !c.vskip_possible {
            c.flow.uniform.insert(r, (c.flow.epoch, x));
        } else {
            c.flow.uniform.remove(&r);
        }
    }
}

/// Write dword `k` of a VGPR result in this lane if it is in EXEC.
fn write(
    c: &mut Ctx,
    o: usize,
    i: &Instruction,
    d: Operand,
    k: u8,
    live: Word,
    x: Word,
) -> CResult<()> {
    let Operand::Vgpr(n) = d else {
        return Err(unsupported(o, i, "VALU result to a non-VGPR"));
    };
    let n = n
        .checked_add(k)
        .ok_or_else(|| unsupported(o, i, "VGPR outside the wave's allocation"))?;
    let r = StateReg::Vgpr(n);
    let nv = if c.proven_active() && !c.vskip_possible {
        x
    } else {
        let old = c.kept(r)?;
        let u32 = c.s.t.u32;
        c.s.select(u32, live, x, old)?
    };
    c.set(r, nv)
}

/// A carry-out or flag mask: lanes outside EXEC write 0 (as `gcn::interp`).
fn carry(c: &mut Ctx, o: usize, i: &Instruction, v: &V, live: Word, cy: Word) -> CResult<()> {
    let Some(sd) = v.sdst else {
        return Ok(());
    };
    let bt = c.s.t.bool;
    let bit = c.s.op2(Op::LogicalAnd, bt, live, cy)?;
    let (lo, hi) = pair(o, i, sd)?;
    mask::write_lane(c, o, lo, hi, bit)
}

/// `v_movrels`/`v_movreld`/`v_movrelsd` (guide 6.2.4, 12-96/12-97): the VGPR index plus
/// M0; a source at or past the allocation reads VGPR0, a destination there is not
/// written (3.6.1), as `gcn::interp`. One VGPR at a time is selected, so the module never
/// holds the whole register file live at once (S21: the Metal compiler fails above about
/// 135 live values).
fn movrel(c: &mut Ctx, o: usize, i: &Instruction, v: &V) -> CResult<()> {
    let (Operand::Vgpr(d), Operand::Vgpr(s)) = (v.dst, v.src[0]) else {
        return Err(unsupported(o, i, "v_movrel with a non-VGPR operand"));
    };
    // A register named directly (not indexed) must be in the allocation.
    let direct = match v.name {
        "v_movrels_b32" => Some(d),
        "v_movreld_b32" => Some(s),
        _ => None,
    };
    if direct.is_some_and(|n| u32::from(n) >= c.launch.vgprs) {
        return Err(unsupported(o, i, "VGPR outside the wave's allocation"));
    }
    let m0 = c.get(StateReg::M0)?;
    let u64 = c.s.u64();
    let m = c.s.op1(Op::UConvert, u64, m0)?;
    let idx = |c: &mut Ctx, base: u8, rel: bool| -> CResult<Word> {
        let b = c.s.u64c(u64::from(base));
        Ok(if rel { c.s.add(u64, b, m)? } else { b })
    };
    let (si, di) = match v.name {
        "v_movrels_b32" => (idx(c, s, true)?, idx(c, d, false)?),
        "v_movreld_b32" => (idx(c, s, false)?, idx(c, d, true)?),
        _ => (idx(c, s, true)?, idx(c, d, true)?),
    };
    let size = c.launch.vgprs.clamp(1, 256);
    let u32 = c.s.t.u32;
    let mut x = c.get(StateReg::Vgpr(0))?;
    for r in 1..size {
        let rc = c.s.u64c(u64::from(r));
        let eq = c.s.cmp(Op::IEqual, si, rc)?;
        let w = c.get(StateReg::Vgpr(r as u8))?;
        x = c.s.select(u32, eq, w, x)?;
    }
    let live = c.live(o)?;
    let bt = c.s.t.bool;
    for r in 0..size {
        let rc = c.s.u64c(u64::from(r));
        let eq = c.s.cmp(Op::IEqual, di, rc)?;
        let w = c.s.op2(Op::LogicalAnd, bt, eq, live)?;
        let reg = StateReg::Vgpr(r as u8);
        let old = c.get(reg)?;
        let nv = c.s.select(u32, w, x, old)?;
        c.set(reg, nv)?;
    }
    Ok(())
}
