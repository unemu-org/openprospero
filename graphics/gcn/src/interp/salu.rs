// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Scalar ALU: SOP2, SOPK, SOP1, SOPC and the non-branch SOPP instructions (guide 12.1-12.5,
//! pages 12-1 to 12-43; SCC rules also in chapter 5, table 5.2).

use super::{unimplemented, unsupported, Exec, InterpError, Message, Wide};
use crate::decode::{Body, Instruction};
use crate::operand::Operand;

/// The MODE hardware register id for `s_getreg`/`s_setreg` (guide table 5.7).
const HW_REG_MODE: u16 = 1;

fn bfe(x: u64, off: u32, width: u32, bits: u32, signed: bool) -> u64 {
    if width == 0 {
        return 0;
    }
    let v = x >> off.min(63);
    let w = width.min(bits);
    let mask = if w >= 64 { u64::MAX } else { (1u64 << w) - 1 };
    let r = v & mask;
    if signed && w < 64 && (r >> (w - 1)) & 1 == 1 {
        r | !mask
    } else {
        r
    }
}

/// Position of the first bit, counted from the MSB, that differs from the sign bit
/// (`s_flbit_i32`); -1 when there is none.
fn flbit_signed(x: u64, bits: u32) -> u32 {
    let sign = x >> (bits - 1) & 1;
    for k in 1..bits {
        if x >> (bits - 1 - k) & 1 != sign {
            return k;
        }
    }
    u32::MAX
}

impl Exec<'_, '_, '_> {
    pub(super) fn salu(&mut self, o: usize, i: &Instruction) -> Result<(), InterpError> {
        match i.body {
            Body::Sop2 { sdst, ssrc0, ssrc1 } => self.sop2(o, i, sdst, ssrc0, ssrc1),
            Body::Sopk {
                sdst,
                simm16,
                imm32,
            } => self.sopk(o, i, sdst, simm16, imm32),
            Body::Sop1 { sdst, ssrc0 } => self.sop1(o, i, sdst, ssrc0),
            Body::Sopc { ssrc0, ssrc1 } => self.sopc(o, i, ssrc0, ssrc1),
            Body::Sopp { simm16 } => self.sopp(o, i, simm16),
            _ => unreachable!("scalar body"),
        }
    }

    fn sop2(
        &mut self,
        o: usize,
        i: &Instruction,
        d: Operand,
        s0: Operand,
        s1: Operand,
    ) -> Result<(), InterpError> {
        let name = i.name();
        if name.ends_with("_b64") || name.ends_with("_u64") || name.ends_with("_i64") {
            let lit = if name.ends_with("_i64") {
                Wide::Sign
            } else {
                Wide::Zero
            };
            let a = self.sread64(o, i, s0, lit)?;
            // Shift amounts and BFE/BFM controls are 32-bit sources.
            let b32 = matches!(
                name,
                "s_lshl_b64" | "s_lshr_b64" | "s_ashr_i64" | "s_bfe_u64" | "s_bfe_i64"
            );
            let b = if b32 {
                u64::from(self.sread(o, i, s1)?)
            } else if name == "s_bfm_b64" {
                0
            } else {
                self.sread64(o, i, s1, lit)?
            };
            let (r, scc) = match name {
                "s_and_b64" => (a & b, None),
                "s_or_b64" => (a | b, None),
                "s_xor_b64" => (a ^ b, None),
                "s_andn2_b64" => (a & !b, None),
                "s_orn2_b64" => (a | !b, None),
                "s_nand_b64" => (!(a & b), None),
                "s_nor_b64" => (!(a | b), None),
                "s_xnor_b64" => (!(a ^ b), None),
                "s_lshl_b64" => (a << (b & 63), None),
                "s_lshr_b64" => (a >> (b & 63), None),
                "s_ashr_i64" => (((a as i64) >> (b & 63)) as u64, None),
                "s_bfm_b64" => {
                    // D = ((1 << S0[5:0]) - 1) << S1[5:0]; both sources are 32-bit.
                    let w = self.sread(o, i, s0)? & 63;
                    let off = self.sread(o, i, s1)? & 63;
                    (((1u64 << w) - 1) << off, Some(None))
                }
                "s_bfe_u64" | "s_bfe_i64" => {
                    let off = (b & 63) as u32;
                    let w = (b >> 16 & 0x7f) as u32;
                    (bfe(a, off, w, 64, name == "s_bfe_i64"), None)
                }
                "s_cselect_b64" => (if self.w.scc { a } else { b }, Some(None)),
                _ => return Err(unimplemented(o, i, "SOP2 64-bit opcode")),
            };
            self.swrite64(o, i, d, r)?;
            match scc {
                None => self.w.scc = r != 0,
                Some(Some(c)) => self.w.scc = c,
                Some(None) => {}
            }
            return Ok(());
        }
        let a = self.sread(o, i, s0)?;
        let b = self.sread(o, i, s1)?;
        let scc_in = self.w.scc;
        let nz = |r: u32| Some(r != 0);
        let (r, scc): (u32, Option<bool>) = match name {
            "s_add_u32" => {
                let (r, c) = a.overflowing_add(b);
                (r, Some(c))
            }
            "s_sub_u32" => {
                let (r, c) = a.overflowing_sub(b);
                (r, Some(c))
            }
            // Guide 12-2 "SCC = signed overflow"; 12-11 says "SCC = borrow" for
            // S_SUB_I32 but table 5.2 says overflow (open question): overflow here.
            "s_add_i32" => {
                let (r, v) = (a as i32).overflowing_add(b as i32);
                (r as u32, Some(v))
            }
            "s_sub_i32" => {
                let (r, v) = (a as i32).overflowing_sub(b as i32);
                (r as u32, Some(v))
            }
            "s_addc_u32" => {
                let s = u64::from(a) + u64::from(b) + u64::from(scc_in);
                (s as u32, Some(s >> 32 != 0))
            }
            "s_subb_u32" => {
                let need = u64::from(b) + u64::from(scc_in);
                (
                    a.wrapping_sub(b).wrapping_sub(u32::from(scc_in)),
                    Some(u64::from(a) < need),
                )
            }
            // "SCC = 1 if S0 is min/max": S0 strictly wins (equal values give S1; open).
            "s_min_i32" => {
                let w = (a as i32) < (b as i32);
                (if w { a } else { b }, Some(w))
            }
            "s_min_u32" => (a.min(b), Some(a < b)),
            "s_max_i32" => {
                let w = (a as i32) > (b as i32);
                (if w { a } else { b }, Some(w))
            }
            "s_max_u32" => (a.max(b), Some(a > b)),
            "s_cselect_b32" => (if scc_in { a } else { b }, None),
            "s_and_b32" => (a & b, nz(a & b)),
            "s_or_b32" => (a | b, nz(a | b)),
            "s_xor_b32" => (a ^ b, nz(a ^ b)),
            "s_andn2_b32" => (a & !b, nz(a & !b)),
            "s_orn2_b32" => (a | !b, nz(a | !b)),
            "s_nand_b32" => (!(a & b), nz(!(a & b))),
            "s_nor_b32" => (!(a | b), nz(!(a | b))),
            "s_xnor_b32" => (!(a ^ b), nz(!(a ^ b))),
            "s_lshl_b32" => (a << (b & 31), nz(a << (b & 31))),
            "s_lshr_b32" => (a >> (b & 31), nz(a >> (b & 31))),
            "s_ashr_i32" => {
                let r = ((a as i32) >> (b & 31)) as u32;
                (r, nz(r))
            }
            "s_bfm_b32" => ((1u32 << (a & 31)).wrapping_sub(1) << (b & 31), None),
            "s_mul_i32" => ((a as i32).wrapping_mul(b as i32) as u32, None),
            // S1[4:0] offset, S1[22:16] width (the guide's 12-4/12-5 text for the 32-bit
            // forms is copied from V_BFE; the 64-bit forms give this layout).
            "s_bfe_u32" | "s_bfe_i32" => {
                let r = bfe(
                    u64::from(a),
                    b & 31,
                    b >> 16 & 0x7f,
                    32,
                    name == "s_bfe_i32",
                ) as u32;
                (r, nz(r))
            }
            "s_absdiff_i32" => {
                let r = (a as i32).wrapping_sub(b as i32).wrapping_abs() as u32;
                (r, nz(r))
            }
            _ => return Err(unimplemented(o, i, "SOP2 opcode")),
        };
        self.swrite(o, i, d, r)?;
        if let Some(c) = scc {
            self.w.scc = c;
        }
        Ok(())
    }

    fn sopk(
        &mut self,
        o: usize,
        i: &Instruction,
        d: Operand,
        k: u16,
        imm32: Option<u32>,
    ) -> Result<(), InterpError> {
        let name = i.name();
        let ks = k as i16 as i32;
        let ku = u32::from(k);
        if let Some(cmp) = name.strip_prefix("s_cmpk_") {
            let v = self.sread(o, i, d)?;
            let (op, signed) = cmp.split_at(2);
            let c = if signed == "_i32" {
                let (a, b) = (v as i32, ks);
                match op {
                    "eq" => a == b,
                    "lg" => a != b,
                    "gt" => a > b,
                    "ge" => a >= b,
                    "lt" => a < b,
                    "le" => a <= b,
                    _ => return Err(unimplemented(o, i, "SOPK compare")),
                }
            } else {
                let (a, b) = (v, ku);
                match op {
                    "eq" => a == b,
                    "lg" => a != b,
                    "gt" => a > b,
                    "ge" => a >= b,
                    "lt" => a < b,
                    "le" => a <= b,
                    _ => return Err(unimplemented(o, i, "SOPK compare")),
                }
            };
            self.w.scc = c;
            return Ok(());
        }
        match name {
            "s_movk_i32" => self.swrite(o, i, d, ks as u32),
            "s_cmovk_i32" => {
                if self.w.scc {
                    self.swrite(o, i, d, ks as u32)?;
                }
                Ok(())
            }
            "s_addk_i32" => {
                let v = self.sread(o, i, d)? as i32;
                let (r, ov) = v.overflowing_add(ks);
                self.swrite(o, i, d, r as u32)?;
                self.w.scc = ov;
                Ok(())
            }
            // 12-17 says "SCC = overflow"; table 5.2 says S_MULK_I32 does not set SCC
            // (open question): SCC is left alone here.
            "s_mulk_i32" => {
                let v = self.sread(o, i, d)? as i32;
                self.swrite(o, i, d, v.wrapping_mul(ks) as u32)
            }
            "s_getreg_b32" | "s_setreg_b32" | "s_setreg_imm32_b32" => {
                let id = k & 0x3f;
                let off = u32::from(k >> 6 & 0x1f);
                let size = u32::from(k >> 11 & 0x1f) + 1;
                if id != HW_REG_MODE {
                    return Err(unsupported(o, i, "hardware register other than MODE"));
                }
                let mask = if size >= 32 {
                    u32::MAX
                } else {
                    (1 << size) - 1
                };
                if name == "s_getreg_b32" {
                    let v = (self.w.mode >> off) & mask;
                    self.swrite(o, i, d, v)
                } else {
                    let v = match imm32 {
                        Some(v) => v,
                        None => self.sread(o, i, d)?,
                    };
                    let field = mask.checked_shl(off).unwrap_or(0);
                    self.w.mode = self.w.mode & !field | (v << off) & field;
                    Ok(())
                }
            }
            _ => Err(unimplemented(o, i, "SOPK opcode")),
        }
    }

    fn sop1(
        &mut self,
        o: usize,
        i: &Instruction,
        d: Operand,
        s0: Operand,
    ) -> Result<(), InterpError> {
        let name = i.name();
        if let Some(op) = name.strip_suffix("_saveexec_b64") {
            let s = self.sread64(o, i, s0, Wide::Zero)?;
            let e = self.w.exec;
            let n = match &op[2..] {
                "and" => s & e,
                "or" => s | e,
                "xor" => s ^ e,
                "andn2" => s & !e,
                "orn2" => s | !e,
                "nand" => !(s & e),
                "nor" => !(s | e),
                "xnor" => !(s ^ e),
                _ => return Err(unimplemented(o, i, "saveexec opcode")),
            };
            self.swrite64(o, i, d, e)?;
            self.w.exec = n;
            self.w.scc = n != 0;
            return Ok(());
        }
        match name {
            "s_getpc_b64" => {
                let pc = self.code_va + 4 * (o as u64 + 1);
                return self.swrite64(o, i, d, pc);
            }
            "s_movrels_b32" | "s_movreld_b32" | "s_movrels_b64" | "s_movreld_b64" => {
                return self.movrel(o, i, d, s0);
            }
            _ => {}
        }
        if name.ends_with("_b64") || name.ends_with("_i64") {
            let a = self.sread64(o, i, s0, Wide::Zero)?;
            let (r64, r32, scc): (Option<u64>, Option<u32>, Option<bool>) = match name {
                "s_mov_b64" => (Some(a), None, None),
                "s_cmov_b64" => {
                    if !self.w.scc {
                        return Ok(());
                    }
                    (Some(a), None, None)
                }
                "s_not_b64" => (Some(!a), None, Some(!a != 0)),
                "s_wqm_b64" => {
                    let r = (0..16).fold(0u64, |m, q| {
                        if a >> (4 * q) & 0xf != 0 {
                            m | 0xf << (4 * q)
                        } else {
                            m
                        }
                    });
                    (Some(r), None, Some(r != 0))
                }
                "s_brev_b64" => (Some(a.reverse_bits()), None, None),
                "s_bcnt0_i32_b64" => {
                    let r = a.count_zeros();
                    (None, Some(r), Some(r != 0))
                }
                "s_bcnt1_i32_b64" => {
                    let r = a.count_ones();
                    (None, Some(r), Some(r != 0))
                }
                "s_ff0_i32_b64" => (
                    None,
                    Some(if a == u64::MAX {
                        u32::MAX
                    } else {
                        a.trailing_ones()
                    }),
                    None,
                ),
                "s_ff1_i32_b64" => (
                    None,
                    Some(if a == 0 { u32::MAX } else { a.trailing_zeros() }),
                    None,
                ),
                "s_flbit_i32_b64" => (
                    None,
                    Some(if a == 0 { u32::MAX } else { a.leading_zeros() }),
                    None,
                ),
                "s_flbit_i32_i64" => (None, Some(flbit_signed(a, 64)), None),
                "s_quadmask_b64" => {
                    let r = (0..16).fold(0u64, |m, q| m | u64::from(a >> (4 * q) & 0xf != 0) << q);
                    (Some(r), None, Some(r != 0))
                }
                "s_bitset0_b64" | "s_bitset1_b64" => {
                    // D.u[S0.u[5:0]] = 0/1: S0 is a 32-bit source, D is read-modify-write.
                    let bit = self.sread(o, i, s0)? & 63;
                    let cur = self.sread64(o, i, d, Wide::Zero)?;
                    let r = if name == "s_bitset1_b64" {
                        cur | 1 << bit
                    } else {
                        cur & !(1 << bit)
                    };
                    (Some(r), None, None)
                }
                _ => return Err(unimplemented(o, i, "SOP1 64-bit opcode")),
            };
            if let Some(r) = r64 {
                self.swrite64(o, i, d, r)?;
            }
            if let Some(r) = r32 {
                self.swrite(o, i, d, r)?;
            }
            if let Some(c) = scc {
                self.w.scc = c;
            }
            return Ok(());
        }
        let a = self.sread(o, i, s0)?;
        let (r, scc) = match name {
            "s_mov_b32" => (a, None),
            "s_cmov_b32" => {
                if !self.w.scc {
                    return Ok(());
                }
                (a, None)
            }
            "s_not_b32" => (!a, Some(!a != 0)),
            "s_wqm_b32" => {
                let r = (0..8).fold(0u32, |m, q| {
                    if a >> (4 * q) & 0xf != 0 {
                        m | 0xf << (4 * q)
                    } else {
                        m
                    }
                });
                (r, Some(r != 0))
            }
            "s_brev_b32" => (a.reverse_bits(), None),
            "s_bcnt0_i32_b32" => (a.count_zeros(), Some(a.count_zeros() != 0)),
            "s_bcnt1_i32_b32" => (a.count_ones(), Some(a.count_ones() != 0)),
            "s_ff0_i32_b32" => (
                if a == u32::MAX {
                    u32::MAX
                } else {
                    a.trailing_ones()
                },
                None,
            ),
            "s_ff1_i32_b32" => (if a == 0 { u32::MAX } else { a.trailing_zeros() }, None),
            "s_flbit_i32_b32" => (if a == 0 { u32::MAX } else { a.leading_zeros() }, None),
            "s_flbit_i32" => (flbit_signed(u64::from(a), 32), None),
            "s_sext_i32_i8" => (a as u8 as i8 as i32 as u32, None),
            "s_sext_i32_i16" => (a as u16 as i16 as i32 as u32, None),
            "s_quadmask_b32" => {
                let r = (0..8).fold(0u32, |m, q| m | u32::from(a >> (4 * q) & 0xf != 0) << q);
                (r, Some(r != 0))
            }
            "s_bitset0_b32" | "s_bitset1_b32" => {
                let cur = self.sread(o, i, d)?;
                let r = if name == "s_bitset1_b32" {
                    cur | 1 << (a & 31)
                } else {
                    cur & !(1 << (a & 31))
                };
                (r, None)
            }
            "s_abs_i32" => {
                let r = (a as i32).wrapping_abs() as u32;
                (r, Some(r != 0))
            }
            _ => return Err(unimplemented(o, i, "SOP1 opcode")),
        };
        self.swrite(o, i, d, r)?;
        if let Some(c) = scc {
            self.w.scc = c;
        }
        Ok(())
    }

    /// `s_movrels`/`s_movreld` (guide 12-25/12-26). The SGPR index is the register number
    /// plus M0. Guide 3.6.1: out of range is `sgpr >= sgpr_size`, the wave's allocation
    /// ([`Wave::sgprs`](super::Wave::sgprs), at most 104); a source out of range reads SGPR0,
    /// a destination out of range writes nothing. A 64-bit move partly out of range is
    /// handled dword by dword (ASSUMED; the guide is silent, console question).
    fn movrel(
        &mut self,
        o: usize,
        i: &Instruction,
        d: Operand,
        s0: Operand,
    ) -> Result<(), InterpError> {
        let name = i.name();
        let (Operand::Sgpr(dn), Operand::Sgpr(sn)) = (d, s0) else {
            return Err(unsupported(o, i, "s_movrel with a non-SGPR operand"));
        };
        let m0 = self.w.m0 as usize;
        let wide = name.ends_with("_b64");
        // The register named directly (every dword of it) must be in the allocation.
        let direct = if name.starts_with("s_movrels") {
            dn
        } else {
            sn
        };
        self.sgpr_ok(o, i, usize::from(direct) + usize::from(wide))?;
        let (src, dst) = if name.starts_with("s_movrels") {
            (usize::from(sn) + m0, usize::from(dn))
        } else {
            (usize::from(sn), usize::from(dn) + m0)
        };
        let n = if wide { 2 } else { 1 };
        let size = self.w.sgprs.min(self.w.sgpr.len());
        // Both source dwords are read before either is written, as every other 64-bit
        // scalar move (an overlapping `s_movrels_b64` must not see its own first dword).
        let vals: Vec<u32> = (0..n)
            .map(|k| {
                if src + k < size {
                    self.w.sgpr[src + k]
                } else {
                    self.w.sgpr[0]
                }
            })
            .collect();
        for (k, v) in vals.into_iter().enumerate() {
            if dst + k < size {
                self.w.sgpr[dst + k] = v;
            }
        }
        Ok(())
    }

    fn sopc(
        &mut self,
        o: usize,
        i: &Instruction,
        s0: Operand,
        s1: Operand,
    ) -> Result<(), InterpError> {
        let name = i.name();
        if name == "s_setvskip" {
            let a = self.sread(o, i, s0)?;
            let b = self.sread(o, i, s1)?;
            let bit = a >> (b & 31) & 1;
            self.w.mode = self.w.mode & !(1 << 28) | bit << 28;
            return Ok(());
        }
        if name.starts_with("s_bitcmp") {
            let wide = name.ends_with("_b64");
            let a = if wide {
                self.sread64(o, i, s0, Wide::Zero)?
            } else {
                u64::from(self.sread(o, i, s0)?)
            };
            let b = self.sread(o, i, s1)? & if wide { 63 } else { 31 };
            let bit = a >> b & 1;
            self.w.scc = if name.starts_with("s_bitcmp1") {
                bit == 1
            } else {
                bit == 0
            };
            return Ok(());
        }
        let a = self.sread(o, i, s0)?;
        let b = self.sread(o, i, s1)?;
        let Some(rest) = name.strip_prefix("s_cmp_") else {
            return Err(unimplemented(o, i, "SOPC opcode"));
        };
        let (op, ty) = rest.split_at(2);
        let c = if ty == "_i32" {
            let (a, b) = (a as i32, b as i32);
            match op {
                "eq" => a == b,
                "lg" => a != b,
                "gt" => a > b,
                "ge" => a >= b,
                "lt" => a < b,
                "le" => a <= b,
                _ => return Err(unimplemented(o, i, "SOPC compare")),
            }
        } else {
            match op {
                "eq" => a == b,
                "lg" => a != b,
                "gt" => a > b,
                "ge" => a >= b,
                "lt" => a < b,
                "le" => a <= b,
                _ => return Err(unimplemented(o, i, "SOPC compare")),
            }
        };
        self.w.scc = c;
        Ok(())
    }

    fn sopp(&mut self, o: usize, i: &Instruction, simm16: u16) -> Result<(), InterpError> {
        match i.name() {
            "s_sendmsg" => {
                self.out.messages.push(Message {
                    offset: o,
                    simm16,
                    m0: self.w.m0,
                    exec: self.w.exec,
                });
                Ok(())
            }
            "s_sendmsghalt" | "s_sethalt" => Err(unimplemented(o, i, "halting the wave")),
            "s_setkill" => Err(unimplemented(o, i, "the KILL bit")),
            _ => Err(unimplemented(o, i, "SOPP opcode")),
        }
    }
}
