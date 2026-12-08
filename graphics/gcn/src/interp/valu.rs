// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Vector ALU: VOP2, VOP1, VOPC and VOP3 (guide 12.7-12.11, pages 12-49 to 12-139; operands
//! and modifiers 6.2; denormals and rounding 6.4).
//!
//! An instruction is normalised to [`V`] (VOP2 `v_madmk`/`v_madak` become the three-source
//! `v_mad_f32` they describe) and run lane by lane for the lanes in EXEC. Only
//! single-precision floating point is implemented; every `_f64` opcode is
//! [`InterpError::Unsupported`]. Float sources take the VOP3 ABS/NEG modifiers, float
//! results OMOD and CLAMP; the same fields on an integer opcode are an error, since the
//! guide does not define them there.

use super::fp::{self, Mode, DEFAULT_NAN};
use super::{unimplemented, unsupported, Exec, InterpError, Wide, LANES};
use crate::decode::{Body, Instruction};
use crate::operand::Operand;

/// A VALU instruction in one shape.
struct V {
    name: &'static str,
    /// The VGPR destination, or the scalar one of `v_readlane`/`v_readfirstlane`/compares.
    dst: Operand,
    /// The VOP3b scalar destination (carry-out, `v_div_scale` VCC).
    sdst: Option<Operand>,
    src: [Operand; 3],
    abs: u8,
    neg: u8,
    clamp: bool,
    omod: u8,
    vop3: bool,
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
            V {
                name: match name {
                    "v_madmk_f32" | "v_madak_f32" => "v_mad_f32",
                    n => n,
                },
                dst: vdst,
                sdst: carry.then_some(Operand::VccLo),
                src,
                abs: 0,
                neg: 0,
                clamp: false,
                omod: 0,
                vop3: false,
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
            }
        }
        _ => unreachable!("VALU body"),
    }
}

/// The operand types of a VALU opcode: which sources are f32 (bit mask), which are f16,
/// and whether the result is an f32 or an f16. VOP3 ABS/NEG apply to "floating-point
/// inputs" and OMOD/CLAMP to "a floating-point result" (guide 6.2.1-6.2.2, page 6-3); the
/// guide places them only for single precision, so on f16 operands they are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Types {
    /// f32 sources (bit k: source k).
    pub fsrc: u8,
    /// f16 sources.
    pub hsrc: u8,
    /// An f32 result.
    pub fdst: bool,
    /// An f16 result (in the low half of the VGPR).
    pub hdst: bool,
}

const fn ty(fsrc: u8, hsrc: u8, fdst: bool, hdst: bool) -> Types {
    Types {
        fsrc,
        hsrc,
        fdst,
        hdst,
    }
}

/// The operand types of `name`, or `None` for a name the table does not list (every VALU
/// opcode the decoder knows is listed; `tests/vop_types.rs` checks it). Conversions are
/// listed one by one (their names put the destination type first, but `flr`, `rpi`, `off`
/// and `pk*` are not types).
pub fn types(name: &str) -> Option<Types> {
    const F: Types = ty(0b111, 0, true, false);
    const I: Types = ty(0, 0, false, false);
    if let Some(rest) = name.strip_prefix("v_cmp") {
        return compare_types(rest);
    }
    Some(match name {
        // f32 sources and result (VOP2, VOP3, VOP1; 12.7-12.11)
        "v_add_f32" | "v_sub_f32" | "v_subrev_f32" | "v_mul_f32" | "v_mul_legacy_f32"
        | "v_min_f32" | "v_max_f32" | "v_min_legacy_f32" | "v_max_legacy_f32" | "v_mac_f32"
        | "v_mac_legacy_f32" | "v_mad_f32" | "v_mad_legacy_f32" | "v_madak_f32" | "v_madmk_f32"
        | "v_fma_f32" | "v_min3_f32" | "v_max3_f32" | "v_med3_f32" | "v_cubeid_f32"
        | "v_cubesc_f32" | "v_cubetc_f32" | "v_cubema_f32" | "v_div_fixup_f32"
        | "v_div_fmas_f32" | "v_div_scale_f32" | "v_ceil_f32" | "v_floor_f32" | "v_fract_f32"
        | "v_rndne_f32" | "v_trunc_f32" | "v_exp_f32" | "v_exp_legacy_f32" | "v_log_f32"
        | "v_log_clamp_f32" | "v_log_legacy_f32" | "v_rcp_f32" | "v_rcp_clamp_f32"
        | "v_rcp_iflag_f32" | "v_rcp_legacy_f32" | "v_rsq_f32" | "v_rsq_clamp_f32"
        | "v_rsq_legacy_f32" | "v_sqrt_f32" | "v_sin_f32" | "v_cos_f32" | "v_mullit_f32" => F,
        "v_ldexp_f32" | "v_frexp_mant_f32" => ty(0b001, 0, true, false),
        "v_frexp_exp_i32_f32" => ty(0b001, 0, false, false),
        // CNDMASK copies bits, but its e64 encoding admits ABS/NEG on
        // the two data sources. The predicate remains a mask, and there is
        // no floating result conversion (NaNs/denormals retain their bits).
        "v_cndmask_b32" => ty(0b011, 0, false, false),
        // MOV copies bits as well. Its e64 encoding with ABS/NEG on src0 is a
        // sign-bit operation on the 32-bit pattern (ABS clears bit 31, NEG flips
        // it, ABS first), the same source-modifier path as every f32 source; no
        // flushing or NaN canonicalisation (the guide: "Allows denorms in and out,
        // regardless of denorm mode", 12-96). The CI guide places ABS/NEG on
        // "floating-point inputs" without naming MOV; the RDNA2 guide states it
        // ("Floating-point modifiers are valid for this instruction if S0.u is a
        // 32-bit floating point value"), and Sony's compiler emits the form for
        // GFX7 (S35, Little Nightmares). ASSUMED for GFX7 until a console probe;
        // see S35-LN-SMALL handoff. The result is untyped: CLAMP/OMOD stay
        // refused.
        "v_mov_b32" => ty(0b001, 0, false, false),
        // conversions (12-77 to 12-87)
        "v_cvt_f32_i32" | "v_cvt_f32_u32" | "v_cvt_off_f32_i4" | "v_cvt_f32_ubyte0"
        | "v_cvt_f32_ubyte1" | "v_cvt_f32_ubyte2" | "v_cvt_f32_ubyte3" => ty(0, 0, true, false),
        "v_cvt_i32_f32"
        | "v_cvt_u32_f32"
        | "v_cvt_flr_i32_f32"
        | "v_cvt_rpi_i32_f32"
        | "v_cvt_pk_u8_f32"
        | "v_cvt_pkaccum_u8_f32" => ty(0b001, 0, false, false),
        "v_cvt_f16_f32" => ty(0b001, 0, false, true),
        "v_cvt_f32_f16" => ty(0, 0b001, true, false),
        "v_cvt_pkrtz_f16_f32" | "v_cvt_pknorm_i16_f32" | "v_cvt_pknorm_u16_f32" => {
            ty(0b011, 0, false, false)
        }
        // double precision: refused before the types matter (no f64 on the host; the
        // interpreter does not implement them)
        "v_add_f64"
        | "v_mul_f64"
        | "v_min_f64"
        | "v_max_f64"
        | "v_fma_f64"
        | "v_ldexp_f64"
        | "v_ceil_f64"
        | "v_floor_f64"
        | "v_fract_f64"
        | "v_rndne_f64"
        | "v_trunc_f64"
        | "v_rcp_f64"
        | "v_rcp_clamp_f64"
        | "v_rsq_f64"
        | "v_rsq_clamp_f64"
        | "v_sqrt_f64"
        | "v_div_fixup_f64"
        | "v_div_fmas_f64"
        | "v_div_scale_f64"
        | "v_frexp_mant_f64"
        | "v_frexp_exp_i32_f64"
        | "v_trig_preop_f64"
        | "v_cvt_f32_f64"
        | "v_cvt_f64_f32"
        | "v_cvt_f64_i32"
        | "v_cvt_f64_u32"
        | "v_cvt_i32_f64"
        | "v_cvt_u32_f64" => I,
        // integer and bit operations, moves, lane operations
        "v_add_i32"
        | "v_addc_u32"
        | "v_sub_i32"
        | "v_subb_u32"
        | "v_subbrev_u32"
        | "v_subrev_i32"
        | "v_alignbit_b32"
        | "v_alignbyte_b32"
        | "v_and_b32"
        | "v_or_b32"
        | "v_xor_b32"
        | "v_not_b32"
        | "v_ashr_i32"
        | "v_ashr_i64"
        | "v_ashrrev_i32"
        | "v_lshl_b32"
        | "v_lshl_b64"
        | "v_lshlrev_b32"
        | "v_lshr_b32"
        | "v_lshr_b64"
        | "v_lshrrev_b32"
        | "v_bcnt_u32_b32"
        | "v_bfe_i32"
        | "v_bfe_u32"
        | "v_bfi_b32"
        | "v_bfm_b32"
        | "v_bfrev_b32"
        | "v_ffbh_i32"
        | "v_ffbh_u32"
        | "v_ffbl_b32"
        | "v_lerp_u8"
        | "v_mad_i32_i24"
        | "v_mad_i64_i32"
        | "v_mad_u32_u24"
        | "v_mad_u64_u32"
        | "v_max3_i32"
        | "v_max3_u32"
        | "v_max_i32"
        | "v_max_u32"
        | "v_min3_i32"
        | "v_min3_u32"
        | "v_min_i32"
        | "v_min_u32"
        | "v_med3_i32"
        | "v_med3_u32"
        | "v_mbcnt_hi_u32_b32"
        | "v_mbcnt_lo_u32_b32"
        | "v_mul_hi_i32"
        | "v_mul_hi_i32_i24"
        | "v_mul_hi_u32"
        | "v_mul_hi_u32_u24"
        | "v_mul_i32_i24"
        | "v_mul_lo_i32"
        | "v_mul_lo_u32"
        | "v_mul_u32_u24"
        | "v_sad_hi_u8"
        | "v_sad_u16"
        | "v_sad_u32"
        | "v_sad_u8"
        | "v_msad_u8"
        | "v_mqsad_pk_u16_u8"
        | "v_mqsad_u32_u8"
        | "v_qsad_pk_u16_u8"
        | "v_cvt_pk_u16_u32"
        | "v_cvt_pk_i16_i32"
        | "v_movreld_b32"
        | "v_movrels_b32"
        | "v_movrelsd_b32"
        | "v_readfirstlane_b32"
        | "v_readlane_b32"
        | "v_writelane_b32"
        | "v_nop"
        | "v_clrexcp" => I,
        _ => return None,
    })
}

/// The compares: `v_cmp{,x,s,sx}_{op}_{type}` (tables 12.1-12.3, page 12-111 ff.).
fn compare_types(rest: &str) -> Option<Types> {
    let rest = rest
        .strip_prefix("sx_")
        .or_else(|| rest.strip_prefix("s_"))
        .or_else(|| rest.strip_prefix("x_"))
        .or_else(|| rest.strip_prefix('_'))?;
    let (op, t) = rest.rsplit_once('_')?;
    const FOPS: &[&str] = &[
        "f", "lt", "eq", "le", "gt", "lg", "ge", "o", "u", "nge", "nlg", "ngt", "nle", "neq",
        "nlt", "tru",
    ];
    const IOPS: &[&str] = &["f", "lt", "eq", "le", "gt", "lg", "ge", "tru"];
    match (op, t) {
        ("class", "f32") => Some(ty(0b001, 0, false, false)),
        ("class", "f64") => Some(ty(0, 0, false, false)),
        (op, "f32") if FOPS.contains(&op) => Some(ty(0b011, 0, false, false)),
        (op, "f64") if FOPS.contains(&op) => Some(ty(0, 0, false, false)),
        (op, "i32" | "u32" | "i64" | "u64") if IOPS.contains(&op) => Some(ty(0, 0, false, false)),
        _ => None,
    }
}

/// The VOP3 modifier checks of `types`: the reason a form is refused, if it is.
pub fn modifier_error(t: Types, abs: u8, neg: u8, clamp: bool, omod: u8) -> Option<&'static str> {
    let m = abs | neg;
    if m & t.hsrc != 0 {
        return Some("VOP3 ABS/NEG on a half-precision source (the guide places them for f32)");
    }
    if m & !t.fsrc != 0 {
        return Some("VOP3 modifier on an integer operand or result");
    }
    if (clamp || omod != 0) && t.hdst {
        return Some("VOP3 OMOD/CLAMP on a half-precision result (the guide places them for f32)");
    }
    if (clamp || omod != 0) && !t.fdst {
        return Some("VOP3 modifier on an integer operand or result");
    }
    None
}

/// Round modes other than nearest-even are not modelled. The guide defines them (MODE
/// FP_ROUND, table 3.3, page 3-5) but not how each opcode rounds under them; refusing is
/// the interpreter's choice, not guide behaviour (ASSUMED; F1).
fn rne(m: &Mode, o: usize, i: &Instruction) -> Result<(), InterpError> {
    if m.round != 0 {
        return Err(InterpError::Mode {
            offset: o,
            name: i.name(),
            why: "single-precision round mode other than nearest even",
        });
    }
    Ok(())
}

/// The result of one lane.
enum Out {
    /// A 32-bit result.
    D(u32),
    /// A 64-bit result in a VGPR pair.
    D64(u64),
    /// A result and a carry/flag bit for the scalar destination.
    DC(u32, bool),
    /// A 64-bit result and a carry bit.
    D64C(u64, bool),
    /// A compare bit.
    Bit(bool),
}

impl Exec<'_, '_, '_> {
    /// A source of one lane, 32 bits.
    fn src(&self, o: usize, i: &Instruction, op: Operand, l: usize) -> Result<u32, InterpError> {
        match op {
            Operand::Vgpr(n) => {
                self.vgpr_ok(o, i, n as usize)?;
                Ok(self.w.vgpr[n as usize][l])
            }
            _ => self.sread(o, i, op),
        }
    }

    /// A source of one lane, 64 bits (a VGPR pair, or a scalar).
    fn src64(
        &self,
        o: usize,
        i: &Instruction,
        op: Operand,
        l: usize,
        lit: Wide,
    ) -> Result<u64, InterpError> {
        match op {
            Operand::Vgpr(n) => {
                self.vgpr_ok(o, i, n as usize + 1)?;
                let lo = self.w.vgpr[n as usize][l];
                let hi = self.w.vgpr[n as usize + 1][l];
                Ok(u64::from(lo) | u64::from(hi) << 32)
            }
            _ => self.sread64(o, i, op, lit),
        }
    }

    pub(super) fn valu(&mut self, o: usize, i: &Instruction) -> Result<(), InterpError> {
        let v = norm(i);
        let name = v.name;
        if name.contains("_f64") || name.contains("_f16") && !name.starts_with("v_cvt") {
            return Err(unimplemented(o, i, "double and half precision VALU"));
        }
        match name {
            "v_readlane_b32" => {
                let lane = self.sread(o, i, v.src[1])? as usize & 63;
                let Operand::Vgpr(n) = v.src[0] else {
                    return Err(unsupported(o, i, "v_readlane from a non-VGPR"));
                };
                self.vgpr_ok(o, i, n as usize)?;
                let x = self.w.vgpr[n as usize][lane];
                return self.swrite(o, i, v.dst, x);
            }
            "v_readfirstlane_b32" => {
                let lane = if self.w.exec == 0 {
                    0
                } else {
                    self.w.exec.trailing_zeros() as usize
                };
                let x = self.src(o, i, v.src[0], lane)?;
                return self.swrite(o, i, v.dst, x);
            }
            "v_writelane_b32" => {
                let x = self.sread(o, i, v.src[0])?;
                let lane = self.sread(o, i, v.src[1])? as usize & 63;
                let Operand::Vgpr(n) = v.dst else {
                    return Err(unsupported(o, i, "v_writelane to a non-VGPR"));
                };
                self.vgpr_ok(o, i, n as usize)?;
                self.w.vgpr[n as usize][lane] = x;
                return Ok(());
            }
            "v_movrels_b32" | "v_movreld_b32" | "v_movrelsd_b32" => return self.vmovrel(o, i, &v),
            _ => {}
        }
        let Some(t) = types(name) else {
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
        let m = Mode::of(self.w.mode);
        let compare = name.starts_with("v_cmp");
        let mut bits = 0u64;
        let exec = self.w.exec;
        for l in 0..LANES {
            if exec >> l & 1 == 0 {
                continue;
            }
            let mut a = [0u32; 3];
            for (k, s) in v.src.iter().enumerate() {
                let mut x = self.src(o, i, *s, l)?;
                if fsrc >> k & 1 == 1 {
                    if v.abs >> k & 1 == 1 {
                        x &= 0x7fff_ffff;
                    }
                    if v.neg >> k & 1 == 1 {
                        x ^= 0x8000_0000;
                    }
                }
                a[k] = x;
            }
            let r = self.lane(o, i, &v, &m, l, a)?;
            match r {
                Out::Bit(b) => bits |= u64::from(b) << l,
                Out::D(mut x) | Out::DC(mut x, _) => {
                    if fdst && v.vop3 {
                        if v.omod != 0 && !fp::is_nan(x) {
                            x = m.output(fp::omod(f32::from_bits(x), v.omod), &[x]);
                        }
                        if v.clamp {
                            x = fp::clamp(x, m.dx10_clamp);
                        }
                    }
                    if let Out::DC(_, c) = r {
                        bits |= u64::from(c) << l;
                    }
                    self.vwrite(o, i, v.dst, l, x)?;
                }
                Out::D64(x) | Out::D64C(x, _) => {
                    if let Out::D64C(_, c) = r {
                        bits |= u64::from(c) << l;
                    }
                    self.vwrite(o, i, v.dst, l, x as u32)?;
                    if let Operand::Vgpr(n) = v.dst {
                        self.vgpr_ok(o, i, n as usize + 1)?;
                        self.w.vgpr[n as usize + 1][l] = (x >> 32) as u32;
                    }
                }
            }
        }
        if compare {
            // VCC[n] = EXEC[n] & test (guide 3.9): the whole mask is written.
            let dst = v.dst;
            self.swrite64(o, i, dst, bits)?;
            // v_cmpx_* and the signalling v_cmpsx_* write EXEC too, and still VCC or the SGPR
            // pair (guide 6.2.2, page 6-3; table 12.1, page 12-111).
            if name.starts_with("v_cmpx") || name.starts_with("v_cmpsx") {
                self.w.exec = bits;
            }
        } else if let Some(s) = v.sdst {
            // A carry-out or flag mask: lanes outside EXEC read 0 (as for compares; open
            // question).
            self.swrite64(o, i, s, bits)?;
        }
        Ok(())
    }

    fn vwrite(
        &mut self,
        o: usize,
        i: &Instruction,
        d: Operand,
        l: usize,
        x: u32,
    ) -> Result<(), InterpError> {
        match d {
            Operand::Vgpr(n) => {
                self.vgpr_ok(o, i, n as usize)?;
                self.w.vgpr[n as usize][l] = x;
                Ok(())
            }
            _ => Err(unsupported(o, i, "VALU result to a non-VGPR")),
        }
    }

    /// `v_movrels`/`v_movreld`/`v_movrelsd` (guide 6.2.4, 12-96/12-97); out-of-range sources
    /// read VGPR0, out-of-range destinations are not written (3.6.1).
    fn vmovrel(&mut self, o: usize, i: &Instruction, v: &V) -> Result<(), InterpError> {
        let (Operand::Vgpr(d), Operand::Vgpr(s)) = (v.dst, v.src[0]) else {
            return Err(unsupported(o, i, "v_movrel with a non-VGPR operand"));
        };
        let m0 = self.w.m0 as usize;
        // The register named directly must be in the allocation.
        match v.name {
            "v_movrels_b32" => self.vgpr_ok(o, i, d as usize)?,
            "v_movreld_b32" => self.vgpr_ok(o, i, s as usize)?,
            _ => {}
        }
        let (s, d) = match v.name {
            "v_movrels_b32" => (s as usize + m0, d as usize),
            "v_movreld_b32" => (s as usize, d as usize + m0),
            _ => (s as usize + m0, d as usize + m0),
        };
        let size = self.w.vgprs.min(self.w.vgpr.len());
        // An out-of-range source reads VGPR0, which must exist (review 8d round 2, I1).
        self.vgpr_ok(o, i, 0)?;
        for l in 0..LANES {
            if self.w.exec >> l & 1 == 0 {
                continue;
            }
            let x = if s < size {
                self.w.vgpr[s][l]
            } else {
                self.w.vgpr[0][l]
            };
            if d < size {
                self.w.vgpr[d][l] = x;
            }
        }
        Ok(())
    }

    /// One lane of one instruction; `a` holds the source bits after ABS/NEG.
    fn lane(
        &self,
        o: usize,
        i: &Instruction,
        v: &V,
        m: &Mode,
        l: usize,
        a: [u32; 3],
    ) -> Result<Out, InterpError> {
        let name = v.name;
        let f = |k: usize| m.input(a[k]);
        let out = |r: f32| Out::D(m.output(r, &a));
        let out1 = |r: f32| Out::D(m.output(r, &a[..1]));
        let out2 = |r: f32| Out::D(m.output(r, &a[..2]));
        let (x, y, z) = (a[0], a[1], a[2]);
        if let Some(c) = name.strip_prefix("v_cmp") {
            return self.compare(o, i, c, v, m, l, a);
        }
        Ok(match name {
            // ---- float, two sources (12.7)
            "v_add_f32" => {
                rne(m, o, i)?;
                out2(f(0) + f(1))
            }
            "v_sub_f32" => {
                rne(m, o, i)?;
                out2(f(0) - f(1))
            }
            "v_subrev_f32" => {
                rne(m, o, i)?;
                out2(f(1) - f(0))
            }
            "v_mul_f32" => {
                rne(m, o, i)?;
                out2(f(0) * f(1))
            }
            // "DX9 rules, 0.0*x = 0.0": a zero operand gives +0 even for inf and NaN (sign of
            // the zero result is an open question).
            "v_mul_legacy_f32" => {
                rne(m, o, i)?;
                if f(0) == 0.0 || f(1) == 0.0 {
                    Out::D(0)
                } else {
                    out2(f(0) * f(1))
                }
            }
            "v_min_f32" => {
                Out::D(m.output_exact(fp::min(m.flush_bits(x), m.flush_bits(y), m.ieee)))
            }
            "v_max_f32" => {
                Out::D(m.output_exact(fp::max(m.flush_bits(x), m.flush_bits(y), m.ieee)))
            }
            "v_min_legacy_f32" => Out::D(if f(0) < f(1) {
                m.flush_bits(x)
            } else {
                m.flush_bits(y)
            }),
            "v_max_legacy_f32" => Out::D(if f(0) >= f(1) {
                m.flush_bits(x)
            } else {
                m.flush_bits(y)
            }),
            "v_ldexp_f32" => {
                rne(m, o, i)?;
                out1(ldexp(f(0), y as i32))
            }
            // ---- float, three sources
            // "Gives same result as ADD after MUL_IEEE": two roundings.
            "v_mad_f32" | "v_mac_f32" => {
                rne(m, o, i)?;
                let p = f(0) * f(1);
                out(m.input(p.to_bits()) + f(2))
            }
            "v_mad_legacy_f32" | "v_mac_legacy_f32" => {
                rne(m, o, i)?;
                let p = if f(0) == 0.0 || f(1) == 0.0 {
                    0.0
                } else {
                    f(0) * f(1)
                };
                out(p + f(2))
            }
            "v_fma_f32" => {
                rne(m, o, i)?;
                out(f(0).mul_add(f(1), f(2)))
            }
            "v_min3_f32" => Out::D(fp::min(
                fp::min(m.flush_bits(x), m.flush_bits(y), m.ieee),
                m.flush_bits(z),
                m.ieee,
            )),
            "v_max3_f32" => Out::D(fp::max(
                fp::max(m.flush_bits(x), m.flush_bits(y), m.ieee),
                m.flush_bits(z),
                m.ieee,
            )),
            "v_med3_f32" => {
                let (p, q, r) = (m.flush_bits(x), m.flush_bits(y), m.flush_bits(z));
                if fp::is_nan(p) || fp::is_nan(q) || fp::is_nan(r) {
                    Out::D(fp::min(fp::min(p, q, m.ieee), r, m.ieee))
                } else {
                    let mx = fp::max(fp::max(p, q, m.ieee), r, m.ieee);
                    Out::D(if mx == p {
                        fp::max(q, r, m.ieee)
                    } else if mx == q {
                        fp::max(p, r, m.ieee)
                    } else {
                        fp::max(p, q, m.ieee)
                    })
                }
            }
            "v_cubeid_f32" | "v_cubesc_f32" | "v_cubetc_f32" | "v_cubema_f32" => {
                let (cx, cy, cz) = (f(0), f(1), f(2));
                let zmaj = cz.abs() >= cx.abs() && cz.abs() >= cy.abs();
                let ymaj = !zmaj && cy.abs() >= cx.abs();
                let r = match name {
                    "v_cubeid_f32" => {
                        if zmaj {
                            if cz < 0.0 {
                                5.0
                            } else {
                                4.0
                            }
                        } else if ymaj {
                            if cy < 0.0 {
                                3.0
                            } else {
                                2.0
                            }
                        } else if cx < 0.0 {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    "v_cubesc_f32" => {
                        if zmaj {
                            if cz < 0.0 {
                                -cx
                            } else {
                                cx
                            }
                        } else if ymaj {
                            cx
                        } else if cx < 0.0 {
                            cz
                        } else {
                            -cz
                        }
                    }
                    "v_cubetc_f32" => {
                        if zmaj {
                            -cy
                        } else if ymaj {
                            if cy < 0.0 {
                                -cz
                            } else {
                                cz
                            }
                        } else {
                            -cy
                        }
                    }
                    _ => {
                        rne(m, o, i)?;
                        2.0 * if zmaj {
                            cz
                        } else if ymaj {
                            cy
                        } else {
                            cx
                        }
                    }
                };
                out(r)
            }
            "v_div_fixup_f32" => {
                Out::D(div_fixup(m, f(0).to_bits(), f(1).to_bits(), f(2).to_bits()))
            }
            "v_div_scale_f32" => {
                // ASSUMED (the guide gives no algorithm; see the research doc): only the
                // "no scaling" case is modelled.
                let (s0, den, num) = (f(0), f(1), f(2));
                let normal = |t: f32| t == 0.0 || t.is_normal();
                let e = |t: f32| (t.to_bits() >> 23 & 0xff) as i32;
                let q_ok = num == 0.0
                    || (e(num) - e(den) < 96
                        && (num / den).is_normal()
                        && (1.0 / den).is_normal()
                        && e(num) > 23);
                if !(normal(den) && den != 0.0 && normal(num) && q_ok) {
                    return Err(unsupported(
                        o,
                        i,
                        "v_div_scale_f32 scaling case (semantics not in the guide)",
                    ));
                }
                Out::DC(m.output(s0, &a[..1]), false)
            }
            "v_div_fmas_f32" => {
                rne(m, o, i)?;
                if self.w.vcc >> l & 1 == 1 {
                    return Err(unsupported(
                        o,
                        i,
                        "v_div_fmas_f32 with VCC set (scale not in the guide)",
                    ));
                }
                // The Sea Islands guide (12-121) says nothing about denormals here; the
                // inputs follow MODE as for v_fma_f32 (ASSUMED; the RDNA2 guide's "input
                // denormals are not flushed" is for another generation).
                out(f(0).mul_add(f(1), f(2)))
            }
            // ---- float, one source (12.8)
            "v_fract_f32" => out1(f(0) - f(0).floor()),
            "v_trunc_f32" => out1(f(0).trunc()),
            // "D = trunc(S0); if (S0 > 0.0 && S0 != D) D += 1.0"
            "v_ceil_f32" => out1(f(0).ceil()),
            "v_floor_f32" => out1(f(0).floor()),
            "v_rndne_f32" => out1(f(0).round_ties_even()),
            // Transcendentals: the guide gives no precision ("Approximate2ToX"); these are
            // the correctly rounded (or f64-rounded) values, which the console may not match.
            "v_exp_f32" | "v_exp_legacy_f32" => {
                if f(0) == 0.0 {
                    Out::D(0x3f80_0000)
                } else {
                    out1(f(0).exp2())
                }
            }
            "v_log_f32" | "v_log_legacy_f32" => out1(f(0).log2()),
            "v_log_clamp_f32" => {
                let r = f(0).log2();
                out1(if r == f32::NEG_INFINITY { -f32::MAX } else { r })
            }
            "v_rcp_f32" | "v_rcp_iflag_f32" => out1(1.0 / f(0)),
            "v_rcp_clamp_f32" => out1(clamp_max(1.0 / f(0))),
            "v_rcp_legacy_f32" => {
                let r = if f(0) == 0.0 { 0.0 } else { 1.0 / f(0) };
                out1(if r.is_infinite() {
                    0.0f32.copysign(r)
                } else {
                    r
                })
            }
            "v_rsq_f32" => out1((1.0 / f64::from(f(0)).sqrt()) as f32),
            "v_rsq_clamp_f32" => out1(clamp_max((1.0 / f64::from(f(0)).sqrt()) as f32)),
            "v_rsq_legacy_f32" => {
                let r = (1.0 / f64::from(f(0)).sqrt()) as f32;
                out1(if f(0) == 0.0 { 0.0 } else { clamp_max(r) })
            }
            "v_sqrt_f32" => {
                rne(m, o, i)?;
                out1(f(0).sqrt())
            }
            // "Input must be normalized from radians by dividing by 2*PI. Valid input domain
            // [-256, +256] ... Out of range input results in float 0" (V_SIN_F32, 12-107;
            // V_COS_F32, 12-77: "results in float 1"). "Float 0" is read as +0 whatever
            // the operand's sign (ASSUMED: the guide names no sign).
            "v_sin_f32" | "v_cos_f32" => {
                let t = f(0);
                if fp::is_nan(t.to_bits()) {
                    out1(t)
                } else if t.abs() > 256.0 {
                    Out::D(if name == "v_sin_f32" { 0 } else { 0x3f80_0000 })
                } else {
                    // Inside the domain the input is in revolutions: reduce them exactly
                    // first (t - round(t) is exact for |t| <= 256), keeping the sign of t at
                    // a whole number of turns, so that sin(k) for an integer k in the
                    // domain is a zero of k's sign (ASSUMED: the guide gives no precision).
                    let u = t - t.round_ties_even();
                    let u = if u == 0.0 { 0.0f32.copysign(t) } else { u };
                    let rad = f64::from(u) * std::f64::consts::TAU;
                    out1(if name == "v_sin_f32" {
                        rad.sin()
                    } else {
                        rad.cos()
                    } as f32)
                }
            }
            "v_frexp_mant_f32" => {
                let t = f(0);
                if t.is_nan() || t.is_infinite() || t == 0.0 {
                    out1(t)
                } else {
                    let (mant, _) = frexp(t);
                    out1(mant)
                }
            }
            "v_frexp_exp_i32_f32" => {
                let t = f(0);
                Out::D(if t.is_nan() || t.is_infinite() || t == 0.0 {
                    0
                } else {
                    frexp(t).1 as u32
                })
            }
            // ---- conversions (12-76 to 12-87)
            "v_cvt_f32_i32" => {
                rne(m, o, i)?;
                out1(x as i32 as f32)
            }
            "v_cvt_f32_u32" => {
                rne(m, o, i)?;
                out1(x as f32)
            }
            "v_cvt_i32_f32" => Out::D(f2i(f(0).trunc()) as u32),
            "v_cvt_u32_f32" => Out::D(f2u(f(0).trunc())),
            "v_cvt_flr_i32_f32" => Out::D(f2i(f(0).floor()) as u32),
            // "(int)floor(S0.f + 0.5)": the addition is exact here (computed in f64).
            "v_cvt_rpi_i32_f32" => Out::D(f2i((f64::from(f(0)) + 0.5).floor() as f32) as u32),
            "v_cvt_f16_f32" => {
                rne(m, o, i)?;
                Out::D(u32::from(fp::f32_to_f16(m.flush_bits(x), false)))
            }
            "v_cvt_f32_f16" => {
                let r = fp::f16_to_f32(x as u16);
                Out::D(m.output(f32::from_bits(r), &[r]))
            }
            "v_cvt_pkrtz_f16_f32" => Out::D(
                u32::from(fp::f32_to_f16(m.flush_bits(x), true))
                    | u32::from(fp::f32_to_f16(m.flush_bits(y), true)) << 16,
            ),
            "v_cvt_pknorm_i16_f32" | "v_cvt_pknorm_u16_f32" => {
                let u = name == "v_cvt_pknorm_u16_f32";
                let n = |t: f32| -> u32 {
                    if u {
                        u32::from(norm16(t, 0.0, 65535.0) as u16)
                    } else {
                        u32::from(norm16(t, -32767.0, 32767.0) as i16 as u16)
                    }
                };
                Out::D(n(f(0)) | n(f(1)) << 16)
            }
            // D = ((flt_to_uint(S0.f) & 0xff) << (8*S1[1:0])) | (S2 & ~(0xff << (8*S1[1:0]))).
            // flt_to_uint rounding is not stated: nearest even, saturated to [0, 255]
            // (open question).
            "v_cvt_pk_u8_f32" => {
                let b = norm16(f(0), 0.0, 255.0) & 0xff;
                let sh = 8 * (y & 3);
                Out::D(b << sh | z & !(0xff << sh))
            }
            // The table of 12-85: the signed 4-bit value divided by 16.
            "v_cvt_off_f32_i4" => {
                Out::D(((((x & 0xf) as i32) << 28 >> 28) as f32 / 16.0).to_bits())
            }
            "v_cvt_f32_ubyte0" => out1((x & 0xff) as f32),
            "v_cvt_f32_ubyte1" => out1((x >> 8 & 0xff) as f32),
            "v_cvt_f32_ubyte2" => out1((x >> 16 & 0xff) as f32),
            "v_cvt_f32_ubyte3" => out1((x >> 24) as f32),
            "v_cvt_pk_u16_u32" => Out::D(x.min(0xffff) | y.min(0xffff) << 16),
            "v_cvt_pk_i16_i32" => {
                let c = |t: u32| ((t as i32).clamp(-32768, 32767) as u32) & 0xffff;
                Out::D(c(x) | c(y) << 16)
            }
            // ---- integer (12.7, 12.10)
            "v_mov_b32" => Out::D(x),
            "v_not_b32" => Out::D(!x),
            "v_bfrev_b32" => Out::D(x.reverse_bits()),
            "v_ffbh_u32" => Out::D(if x == 0 { u32::MAX } else { x.leading_zeros() }),
            "v_ffbl_b32" => Out::D(if x == 0 { u32::MAX } else { x.trailing_zeros() }),
            "v_ffbh_i32" => Out::D(if x == 0 || x == u32::MAX {
                u32::MAX
            } else if x as i32 > 0 {
                x.leading_zeros()
            } else {
                x.leading_ones()
            }),
            "v_and_b32" => Out::D(x & y),
            "v_or_b32" => Out::D(x | y),
            "v_xor_b32" => Out::D(x ^ y),
            "v_lshl_b32" => Out::D(x << (y & 31)),
            "v_lshr_b32" => Out::D(x >> (y & 31)),
            "v_ashr_i32" => Out::D(((x as i32) >> (y & 31)) as u32),
            "v_lshlrev_b32" => Out::D(y << (x & 31)),
            "v_lshrrev_b32" => Out::D(y >> (x & 31)),
            "v_ashrrev_i32" => Out::D(((y as i32) >> (x & 31)) as u32),
            "v_lshl_b64" | "v_lshr_b64" | "v_ashr_i64" => {
                let p = self.src64(o, i, v.src[0], l, Wide::Zero)?;
                // The guide writes S1.u[4:0] for the 64-bit shifts (12-114/12-124); a 64-bit
                // shift needs six bits, which LLVM uses (open question): [5:0] here.
                let s = y & 63;
                Out::D64(match name {
                    "v_lshl_b64" => p << s,
                    "v_lshr_b64" => p >> s,
                    _ => ((p as i64) >> s) as u64,
                })
            }
            "v_min_i32" => Out::D((x as i32).min(y as i32) as u32),
            "v_max_i32" => Out::D((x as i32).max(y as i32) as u32),
            "v_min_u32" => Out::D(x.min(y)),
            "v_max_u32" => Out::D(x.max(y)),
            "v_min3_i32" => Out::D((x as i32).min(y as i32).min(z as i32) as u32),
            "v_max3_i32" => Out::D((x as i32).max(y as i32).max(z as i32) as u32),
            "v_min3_u32" => Out::D(x.min(y).min(z)),
            "v_max3_u32" => Out::D(x.max(y).max(z)),
            "v_med3_i32" => {
                let mut t = [x as i32, y as i32, z as i32];
                t.sort_unstable();
                Out::D(t[1] as u32)
            }
            "v_med3_u32" => {
                let mut t = [x, y, z];
                t.sort_unstable();
                Out::D(t[1])
            }
            "v_add_i32" => {
                let (r, c) = x.overflowing_add(y);
                Out::DC(r, c)
            }
            "v_sub_i32" => {
                let (r, c) = x.overflowing_sub(y);
                Out::DC(r, c)
            }
            "v_subrev_i32" => {
                let (r, c) = y.overflowing_sub(x);
                Out::DC(r, c)
            }
            "v_addc_u32" | "v_subb_u32" | "v_subbrev_u32" => {
                let cin = self.carry_in(o, i, v.src[2], l)?;
                match name {
                    "v_addc_u32" => {
                        let s = u64::from(x) + u64::from(y) + u64::from(cin);
                        Out::DC(s as u32, s >> 32 != 0)
                    }
                    "v_subb_u32" => Out::DC(
                        x.wrapping_sub(y).wrapping_sub(u32::from(cin)),
                        u64::from(x) < u64::from(y) + u64::from(cin),
                    ),
                    _ => Out::DC(
                        y.wrapping_sub(x).wrapping_sub(u32::from(cin)),
                        u64::from(y) < u64::from(x) + u64::from(cin),
                    ),
                }
            }
            "v_cndmask_b32" => {
                let c = self.carry_in(o, i, v.src[2], l)?;
                Out::D(if c { y } else { x })
            }
            "v_mul_i32_i24" => Out::D(i24(x).wrapping_mul(i24(y)) as u32),
            "v_mul_hi_i32_i24" => Out::D(((i64::from(i24(x)) * i64::from(i24(y))) >> 32) as u32),
            "v_mul_u32_u24" => Out::D((x & 0xff_ffff).wrapping_mul(y & 0xff_ffff)),
            "v_mul_hi_u32_u24" => {
                Out::D(((u64::from(x & 0xff_ffff) * u64::from(y & 0xff_ffff)) >> 32) as u32)
            }
            "v_mad_i32_i24" => Out::D(i24(x).wrapping_mul(i24(y)).wrapping_add(z as i32) as u32),
            "v_mad_u32_u24" => Out::D((x & 0xff_ffff).wrapping_mul(y & 0xff_ffff).wrapping_add(z)),
            "v_mul_lo_u32" | "v_mul_lo_i32" => Out::D(x.wrapping_mul(y)),
            "v_mul_hi_u32" => Out::D(((u64::from(x) * u64::from(y)) >> 32) as u32),
            "v_mul_hi_i32" => Out::D(((i64::from(x as i32) * i64::from(y as i32)) >> 32) as u32),
            "v_mad_u64_u32" | "v_mad_i64_i32" => {
                let c = self.src64(o, i, v.src[2], l, Wide::Zero)?;
                let p = if name == "v_mad_u64_u32" {
                    u128::from(x) * u128::from(y)
                } else {
                    (i128::from(x as i32) * i128::from(y as i32)) as u128
                };
                let (cc, sc) = if name == "v_mad_u64_u32" {
                    (u128::from(c), false)
                } else {
                    ((c as i64) as i128 as u128, true)
                };
                let s = p.wrapping_add(cc);
                // vcc_out: unsigned carry out of 64 bits, or signed overflow.
                let carry = if sc {
                    let r = (p as i128) + (cc as i128);
                    r > i128::from(i64::MAX) || r < i128::from(i64::MIN)
                } else {
                    s >> 64 != 0
                };
                Out::D64C(s as u64, carry)
            }
            "v_bfm_b32" => Out::D((1u32 << (x & 31)).wrapping_sub(1) << (y & 31)),
            "v_bcnt_u32_b32" => Out::D(x.count_ones().wrapping_add(y)),
            "v_mbcnt_lo_u32_b32" => {
                let mask = ((1u64 << l) - 1) as u32;
                Out::D((x & mask).count_ones().wrapping_add(y))
            }
            "v_mbcnt_hi_u32_b32" => {
                let mask = (((1u128 << l) - 1) >> 32) as u32;
                Out::D((x & mask).count_ones().wrapping_add(y))
            }
            "v_bfe_u32" | "v_bfe_i32" => {
                let (off, w) = (y & 31, z & 31);
                Out::D(if w == 0 {
                    0
                } else if off + w < 32 {
                    if name == "v_bfe_u32" {
                        (x << (32 - off - w)) >> (32 - w)
                    } else {
                        (((x << (32 - off - w)) as i32) >> (32 - w)) as u32
                    }
                } else if name == "v_bfe_u32" {
                    x >> off
                } else {
                    ((x as i32) >> off) as u32
                })
            }
            "v_bfi_b32" => Out::D(x & y | !x & z),
            "v_alignbit_b32" => Out::D(((u64::from(x) << 32 | u64::from(y)) >> (z & 31)) as u32),
            // The guide gives both S2[1:0] and S2[4:0] (12-113); [1:0] here (open question).
            "v_alignbyte_b32" => {
                Out::D(((u64::from(x) << 32 | u64::from(y)) >> (8 * (z & 3))) as u32)
            }
            // "D.u = ((S0.u[31:24] + S1.u[31:24] + S2.u[24]) >> 1) << 24 + ...": bit 0 of
            // each byte of S2 rounds (guide 12-123).
            "v_lerp_u8" => {
                let mut r = 0u32;
                for b in 0..4 {
                    let s = 8 * b;
                    let t = ((x >> s & 0xff) + (y >> s & 0xff) + (z >> s & 1)) >> 1;
                    r |= (t & 0xff) << s;
                }
                Out::D(r)
            }
            "v_sad_u8" | "v_sad_hi_u8" => {
                let s: u32 = (0..4)
                    .map(|b| ((x >> (8 * b)) & 0xff).abs_diff((y >> (8 * b)) & 0xff))
                    .sum();
                Out::D(if name == "v_sad_u8" {
                    s.wrapping_add(z)
                } else {
                    (s << 16).wrapping_add(z)
                })
            }
            "v_sad_u16" => {
                // The sum wraps (an accumulator near 2^32 is a legal operand).
                Out::D(
                    ((x & 0xffff).abs_diff(y & 0xffff) + (x >> 16).abs_diff(y >> 16))
                        .wrapping_add(z),
                )
            }
            "v_sad_u32" => Out::D(x.abs_diff(y).wrapping_add(z)),
            _ => return Err(unimplemented(o, i, "VALU opcode")),
        })
    }

    /// The carry-in or select bit: VCC in VOP2, an SGPR pair in VOP3.
    fn carry_in(
        &self,
        o: usize,
        i: &Instruction,
        op: Operand,
        l: usize,
    ) -> Result<bool, InterpError> {
        let m = match op {
            Operand::VccLo => self.w.vcc,
            _ => self.sread64(o, i, op, Wide::Zero)?,
        };
        Ok(m >> l & 1 == 1)
    }

    #[allow(clippy::too_many_arguments)]
    fn compare(
        &self,
        o: usize,
        i: &Instruction,
        rest: &str,
        v: &V,
        m: &Mode,
        l: usize,
        a: [u32; 3],
    ) -> Result<Out, InterpError> {
        // rest: "_lt_f32", "x_eq_u32", "s_nge_f32", "sx_...", "_class_f32", "x_class_f32".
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
            let t = m.flush_bits(a[0]);
            let neg = t >> 31 == 1;
            let class = if fp::is_snan(t) {
                0
            } else if fp::is_nan(t) {
                1
            } else if t & 0x7fff_ffff == 0x7f80_0000 {
                if neg {
                    2
                } else {
                    9
                }
            } else if t & 0x7fff_ffff == 0 {
                if neg {
                    5
                } else {
                    6
                }
            } else if fp::is_denorm(t) {
                if neg {
                    4
                } else {
                    7
                }
            } else if neg {
                3
            } else {
                8
            };
            return Ok(Out::Bit(a[1] >> class & 1 == 1));
        }
        let ord = |lt: bool, eq: bool, gt: bool| -> Option<bool> {
            Some(match op {
                "f" => false,
                "lt" => lt,
                "eq" => eq,
                "le" => lt || eq,
                "gt" => gt,
                "lg" => lt || gt,
                "ge" => gt || eq,
                "tru" => true,
                _ => return None,
            })
        };
        let r = match ty {
            "f32" => {
                let (x, y) = (m.input(a[0]), m.input(a[1]));
                let un = x.is_nan() || y.is_nan();
                let c = x.partial_cmp(&y);
                use std::cmp::Ordering::{Equal, Greater, Less};
                match op {
                    // The guide's "U: D = (!isNaN(S0) || !isNaN(S1))" is read as
                    // "unordered" (erratum, open question).
                    "o" => !un,
                    "u" => un,
                    "nge" => !matches!(c, Some(Greater | Equal)),
                    "nlg" => !matches!(c, Some(Less | Greater)),
                    "ngt" => !matches!(c, Some(Greater)),
                    "nle" => !matches!(c, Some(Less | Equal)),
                    "neq" => !matches!(c, Some(Equal)),
                    "nlt" => !matches!(c, Some(Less)),
                    _ => ord(x < y, x == y, x > y)
                        .ok_or_else(|| unimplemented(o, i, "compare op"))?,
                }
            }
            "i32" | "u32" => {
                let (x, y) = (a[0], a[1]);
                let (lt, gt) = if ty == "i32" {
                    ((x as i32) < (y as i32), (x as i32) > (y as i32))
                } else {
                    (x < y, x > y)
                };
                ord(lt, x == y, gt).ok_or_else(|| unimplemented(o, i, "compare op"))?
            }
            "i64" | "u64" => {
                let lit = if ty == "i64" { Wide::Sign } else { Wide::Zero };
                let x = self.src64(o, i, v.src[0], l, lit)?;
                let y = self.src64(o, i, v.src[1], l, lit)?;
                let (lt, gt) = if ty == "i64" {
                    ((x as i64) < (y as i64), (x as i64) > (y as i64))
                } else {
                    (x < y, x > y)
                };
                ord(lt, x == y, gt).ok_or_else(|| unimplemented(o, i, "compare op"))?
            }
            _ => return Err(unimplemented(o, i, "compare type")),
        };
        Ok(Out::Bit(r))
    }
}

impl Mode {
    /// A source as bits after input flushing (for operations that do not compute).
    pub(crate) fn flush_bits(&self, x: u32) -> u32 {
        self.input(x).to_bits()
    }

    /// Output flushing for an exactly representable result.
    pub(crate) fn output_exact(&self, x: u32) -> u32 {
        if self.flush_out {
            fp::flush(x)
        } else {
            x
        }
    }
}

fn i24(x: u32) -> i32 {
    ((x << 8) as i32) >> 8
}

fn clamp_max(r: f32) -> f32 {
    if r.is_infinite() {
        f32::MAX.copysign(r)
    } else {
        r
    }
}

/// Float to signed int (12-83): NaN 0; "magnitudes too great to be represented by an
/// integer float (unbiased exponent > 30) saturate to max_int or -max_int", read literally:
/// `|t| >= 2^31` gives `±0x7fffffff` (open question: `-2^31` may give `0x80000000`).
fn f2i(t: f32) -> i32 {
    if t.is_nan() {
        0
    } else if t >= 2147483648.0 {
        i32::MAX
    } else if t <= -2147483648.0 {
        -i32::MAX
    } else {
        t as i32
    }
}

/// Float to unsigned int (12-86): NaN and negatives 0, saturating.
fn f2u(t: f32) -> u32 {
    if t.is_nan() || t <= 0.0 {
        0
    } else if t >= 4294967296.0 {
        u32::MAX
    } else {
        t as u32
    }
}

/// Scale to `[lo, hi]` and round to nearest even, saturating (NaN 0). For pknorm, `t` is
/// first clamped to the normalised range and multiplied by `hi`.
fn norm16(t: f32, lo: f32, hi: f32) -> u32 {
    if t.is_nan() {
        return 0;
    }
    let s = if hi == 255.0 {
        t
    } else if lo == 0.0 {
        t.clamp(0.0, 1.0) * hi
    } else {
        t.clamp(-1.0, 1.0) * hi
    };
    s.round_ties_even().clamp(lo, hi) as i32 as u32
}

fn ldexp(x: f32, e: i32) -> f32 {
    if x == 0.0 || x.is_nan() || x.is_infinite() {
        return x;
    }
    let e = e.clamp(-400, 400);
    (f64::from(x) * 2f64.powi(e)) as f32
}

/// `(mantissa in [0.5, 1), exponent)` of a finite non-zero float.
fn frexp(x: f32) -> (f32, i32) {
    let b = x.to_bits();
    let ex = (b >> 23 & 0xff) as i32;
    if ex == 0 {
        // denormal: normalise first
        let (m, e) = frexp(x * 2f32.powi(64));
        return (m, e - 64);
    }
    let mant = f32::from_bits(b & 0x807f_ffff | 126 << 23);
    (mant, ex - 126)
}

/// `V_DIV_FIXUP_F32` as the guide spells it out (12-119).
fn div_fixup(m: &Mode, q: u32, d: u32, n: u32) -> u32 {
    let sign = (q ^ d) & 0x8000_0000;
    let (qf, df, nf) = (f32::from_bits(q), f32::from_bits(d), f32::from_bits(n));
    if fp::is_nan(d) && !fp::is_snan(n) {
        fp::quiet(d)
    } else if fp::is_nan(n) {
        fp::quiet(n)
    } else if df == 0.0 && nf == 0.0 || df.is_infinite() && nf.is_infinite() {
        DEFAULT_NAN
    } else if df == 0.0 {
        sign | 0x7f80_0000
    } else if df.is_infinite() {
        sign
    } else if qf.is_nan() {
        sign | 0x7f80_0000
    } else {
        m.output_exact(q)
    }
}
