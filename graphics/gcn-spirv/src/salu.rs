// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Scalar ALU: SOP2, SOPK, SOP1, SOPC and the non-branch SOPP instructions.
//!
//! Each opcode computes what `opgpu_gcn::interp` (`interp/salu.rs`) computes, with the
//! same SCC rule and the same choices on the guide's open questions (`Q-s-bfe-layout`,
//! `Q-sub-i32-scc`, `Q-mulk-scc`, `Q-s-minmax-scc`, `Q-literal-64`, `Q-inline-float-64`);
//! the interpreter's comments give the guide pages. Every invocation of a wave computes
//! the same scalar result. Opcodes the interpreter does not implement are refused here too.

use opgpu_gcn::decode::{Body, Instruction};
use opgpu_gcn::Operand;
use rspirv::spirv::{Op, Word};

use crate::abi::{Half, Message, Spread, StateReg};
use crate::mask;
use crate::regs::{abi, unimplemented, unsupported, CResult, Ctx, Wide};
use crate::spv::glsl;

/// The MODE hardware register id for `s_getreg`/`s_setreg` (guide table 5.7).
const HW_REG_MODE: u16 = 1;

/// The SCC effect of an instruction.
enum Scc {
    /// SCC = result != 0.
    NonZero,
    /// SCC = this bool.
    Set(Word),
    /// SCC is not written.
    Keep,
}

pub(crate) fn emit(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    mask::salu_begin(c, i.name());
    let before = c.flow.within.get(&StateReg::Exec(Half::Lo)).copied();
    // From the operands before the instruction overwrites any of them.
    let visit = in_visit_of(c, i);
    let active = |op: Operand| match op {
        Operand::ExecLo => c.proven_active(),
        Operand::Int(-1) => c.launch.initially_active,
        op => pair_of(op).is_some_and(|lo| c.flow.active_masks.contains(&lo)),
    };
    let mut active_outputs = Vec::new();
    // A copy of a mask that is not 0 in every wave with an effect here, and its WQM
    // (which keeps every set bit), is not 0 either (`Flow::wave_nonzero`). Only outside
    // per-lane control flow, where the copy is the wave's value.
    let mut nonzero_output = None;
    // WQM of such a mask, and copies of that, leave out only lanes of quads where the mask
    // is 0 in all four lanes (`Flow::live_quads`).
    let mut quads_output = None;
    if let opgpu_gcn::decode::Body::Sop1 { sdst, ssrc0 } = i.body {
        if matches!(i.name(), "s_mov_b64" | "s_wqm_b64")
            && c.divergent() == 0
            && pair_of(ssrc0).is_some_and(|lo| c.flow.wave_nonzero.contains(&lo))
        {
            nonzero_output = pair_of(sdst);
        }
        if matches!(i.name(), "s_mov_b64" | "s_wqm_b64")
            && c.divergent() == 0
            && pair_of(ssrc0).is_some_and(|lo| {
                c.flow.live_quads.contains(&lo)
                    || (i.name() == "s_wqm_b64" && c.flow.wave_nonzero.contains(&lo))
            })
        {
            quads_output = pair_of(sdst);
        }
        // A `*_saveexec_b64` destination is a copy of the old EXEC: the fact follows it
        // as it follows `s_mov_b64 d, exec` (research note `s35-ps-ancillary.md`).
        if i.name().ends_with("_saveexec_b64")
            && c.divergent() == 0
            && c.flow.wave_nonzero.contains(&StateReg::Exec(Half::Lo))
        {
            nonzero_output = pair_of(sdst).filter(|&d| d != StateReg::Exec(Half::Lo));
            if c.flow.live_quads.contains(&StateReg::Exec(Half::Lo)) {
                quads_output = nonzero_output;
            }
        }
    }
    // The same copy keeps the old EXEC's spread. `salu_end` marks everything an
    // instruction wrote per lane when it read a per-lane mask (the new EXEC of
    // `s_and_saveexec_b64 vcc, vcc` does), but the saved word is EXEC before the
    // instruction, a wave value when EXEC was one outside per-lane control flow
    // (decision O-3: restoring it gives back that wave value).
    let saved_wave = match i.body {
        opgpu_gcn::decode::Body::Sop1 { sdst, .. }
            if i.name().ends_with("_saveexec_b64") && c.divergent() == 0 =>
        {
            let (el, eh) = (StateReg::Exec(Half::Lo), StateReg::Exec(Half::Hi));
            let wave = [el, eh]
                .iter()
                .all(|&r| c.spread(r) == Spread::Wave && !c.diverged(r));
            pair_of(sdst).filter(|&d| wave && d != el)
        }
        _ => None,
    };
    match i.body {
        opgpu_gcn::decode::Body::Sop1 { sdst, ssrc0 } => {
            if matches!(i.name(), "s_mov_b64" | "s_wqm_b64") && active(ssrc0) {
                if let Some(lo) = pair_of(sdst) {
                    active_outputs.push(lo);
                }
            }
            if i.name() == "s_and_saveexec_b64" {
                if c.proven_active() {
                    if let Some(lo) = pair_of(sdst) {
                        active_outputs.push(lo);
                    }
                }
                if c.proven_active() && active(ssrc0) {
                    active_outputs.push(StateReg::Exec(Half::Lo));
                }
            }
        }
        opgpu_gcn::decode::Body::Sop2 { sdst, ssrc0, ssrc1 } => {
            let yes = match i.name() {
                "s_and_b64" => active(ssrc0) && active(ssrc1),
                "s_or_b64" => active(ssrc0) || active(ssrc1),
                _ => false,
            };
            if yes {
                if let Some(lo) = pair_of(sdst) {
                    active_outputs.push(lo);
                }
            }
        }
        _ => (),
    }
    let r = scalar(c, o, i);
    if r.is_ok() {
        mask::track_full(c, i);
        track_const(c, i);
        track_within(c, i, before);
        if let Some((d, t)) = visit {
            c.flow.in_visit.insert(d, t);
        }
        for lo in active_outputs {
            c.flow.active_masks.insert(lo);
            if lo == StateReg::Exec(Half::Lo) {
                c.flow.all_active = true;
            }
        }
        if let Some(lo) = nonzero_output {
            c.flow.wave_nonzero.insert(lo);
        }
        if let Some(lo) = quads_output {
            c.flow.live_quads.insert(lo);
        }
    }
    mask::salu_end(c);
    if let (true, Some(lo)) = (r.is_ok(), saved_wave) {
        if let Some(hi) = crate::regs::pair_hi(lo) {
            c.mark(lo, Spread::Wave);
            c.mark(hi, Spread::Wave);
        }
    }
    r
}

/// A 64-bit operand whose value is the hardware's in every invocation running this point:
/// a constant, EXEC, or a pair neither half of which is foreign here.
fn readable64(c: &Ctx, op: Operand) -> bool {
    match op {
        Operand::Int(_) | Operand::Literal(_) | Operand::Float(_) | Operand::ExecLo => true,
        o => pair_of(o).is_some_and(|lo| {
            crate::regs::pair_hi(lo)
                .is_some_and(|hi| c.vector_readable(lo) && c.vector_readable(hi))
        }),
    }
}

/// Whether `op` holds only lanes of the current visit of the innermost instance
/// (`Ctx::in_visit`).
fn in_visit_op(c: &Ctx, op: Operand) -> bool {
    pair_of(op).is_some_and(|lo| c.in_visit(lo))
}

/// Model v2, rules R-a and R-b: whether `i`, if it writes EXEC, may do so inside a
/// per-lane instance. Allowed: a write that keeps EXEC a subset of itself (`s_and_b64` or
/// `s_andn2_b64 exec, exec, x`, `s_and_saveexec_b64`, `v_cmpx`), or one whose result holds
/// only lanes of the current visit of the innermost instance (`s_or_b64`/`s_xor_b64
/// exec, exec, s`, `s_mov_b64 exec, s`, `s_or/xor/andn2_saveexec_b64 d, s` with `s` such
/// a mask). Its mask operand must not be foreign. Anything else that writes EXEC there is
/// a named error (`lib.rs`).
pub(crate) fn exec_write_ok(c: &Ctx, i: &Instruction) -> bool {
    let name = i.name();
    if name.starts_with("v_cmpx") || name.starts_with("v_cmpsx") {
        return true;
    }
    let ex = |op: Operand| op == Operand::ExecLo;
    match i.body {
        Body::Sop1 { sdst, ssrc0 } => match name {
            "s_and_saveexec_b64" => readable64(c, ssrc0),
            "s_or_saveexec_b64" | "s_xor_saveexec_b64" | "s_andn2_saveexec_b64" => {
                in_visit_op(c, ssrc0)
            }
            "s_mov_b64" if ex(sdst) => in_visit_op(c, ssrc0),
            _ => false,
        },
        Body::Sop2 { sdst, ssrc0, ssrc1 } if ex(sdst) => match name {
            "s_and_b64" if ex(ssrc0) => readable64(c, ssrc1),
            "s_and_b64" if ex(ssrc1) => readable64(c, ssrc0),
            "s_andn2_b64" if ex(ssrc0) => readable64(c, ssrc1),
            // The complement arm of a nested EXEC if/else may restore lanes
            // from a saved mask of this visit. A & !B remains a subset of A;
            // requiring A's current-visit tag preserves rules R-a and R-b.
            "s_andn2_b64" => in_visit_op(c, ssrc0) && readable64(c, ssrc1),
            "s_or_b64" | "s_xor_b64" if ex(ssrc0) => in_visit_op(c, ssrc1),
            "s_or_b64" | "s_xor_b64" if ex(ssrc1) => in_visit_op(c, ssrc0),
            _ => false,
        },
        _ => false,
    }
}

/// For a scalar instruction in a per-lane instance: which mask it makes hold only lanes of the
/// current visit of an instance (`Flow::in_visit`). The old EXEC a `*_saveexec_b64` or
/// `s_mov_b64 d, exec` saves does (EXEC ⊆ X of every instance being translated); so do
/// AND of such a mask with anything, AND NOT of such a mask, and OR and XOR of two.
/// Computed before the instruction (its operands' facts), applied after it.
fn in_visit_of(c: &Ctx, i: &Instruction) -> Option<(StateReg, u32)> {
    let cur = *c.frames.last()?;
    // `Some(None)`: EXEC (fits any instance being translated); `Some(Some(t))`: a mask of
    // instance `t`; `None`: unknown.
    let tag = |c: &Ctx, op: Operand| -> Option<Option<u32>> {
        if op == Operand::ExecLo {
            return Some(None);
        }
        let lo = pair_of(op)?;
        let t = *c.flow.in_visit.get(&lo)?;
        (c.active(t) && readable64(c, op)).then_some(Some(t))
    };
    let both = |a: Option<Option<u32>>, b: Option<Option<u32>>| match (a?, b?) {
        (None, None) => Some(None),
        (Some(t), None) | (None, Some(t)) => Some(Some(t)),
        (Some(t), Some(u)) => (t == u).then_some(Some(t)),
    };
    let name = i.name();
    let (d, t) = match i.body {
        Body::Sop1 { sdst, ssrc0 } => {
            if name.ends_with("_saveexec_b64") {
                (sdst, Some(None))
            } else if name == "s_mov_b64" {
                (sdst, tag(c, ssrc0))
            } else {
                return None;
            }
        }
        Body::Sop2 { sdst, ssrc0, ssrc1 } => match name {
            "s_and_b64" => (sdst, tag(c, ssrc0).or_else(|| tag(c, ssrc1))),
            "s_andn2_b64" => (sdst, tag(c, ssrc0)),
            "s_or_b64" | "s_xor_b64" => (sdst, both(tag(c, ssrc0), tag(c, ssrc1))),
            _ => return None,
        },
        _ => return None,
    };
    let d = pair_of(d)?;
    (d != StateReg::Exec(Half::Lo)).then_some((d, t?.unwrap_or(cur)))
}

/// The low half of a 64-bit scalar operand.
fn pair_of(op: Operand) -> Option<StateReg> {
    match op {
        Operand::Sgpr(n) if n % 2 == 0 => Some(StateReg::Sgpr(n)),
        Operand::VccLo => Some(StateReg::Vcc(Half::Lo)),
        Operand::ExecLo => Some(StateReg::Exec(Half::Lo)),
        _ => None,
    }
}

/// After a scalar instruction: subset facts between masks (`Flow::within`).
fn track_within(c: &mut Ctx, i: &Instruction, before: Option<StateReg>) {
    let exec_lo = StateReg::Exec(Half::Lo);
    let name = i.name();
    match i.body {
        Body::Sop1 { sdst, .. } => match name {
            // EXEC = S & EXEC, a subset of the old EXEC, which D now holds.
            "s_and_saveexec_b64" => {
                if let Some(dl) = pair_of(sdst) {
                    if dl != exec_lo {
                        c.flow.within.insert(exec_lo, dl);
                        if let Some(b) = before {
                            c.flow.within.insert(dl, b);
                        }
                    }
                }
            }
            "s_mov_b64" => {
                if let (Some(dl), Body::Sop1 { ssrc0, .. }) = (pair_of(sdst), i.body) {
                    if let Some(sl) = pair_of(ssrc0) {
                        if dl != sl {
                            c.flow.within.insert(dl, sl);
                        }
                    }
                }
            }
            _ => {}
        },
        Body::Sop2 { sdst, ssrc0, ssrc1 } => {
            // EXEC & X and EXEC & !X are subsets of the old EXEC: its bound stays.
            let keep = matches!(sdst, Operand::ExecLo)
                && match name {
                    "s_and_b64" => ssrc0 == Operand::ExecLo || ssrc1 == Operand::ExecLo,
                    "s_andn2_b64" => ssrc0 == Operand::ExecLo,
                    _ => false,
                };
            if keep {
                if let Some(b) = before {
                    c.flow.within.insert(exec_lo, b);
                }
            }
        }
        _ => {}
    }
}

/// After `s_mov_b32`/`s_movk_i32` of a constant: the SGPR's value is known (a call target,
/// `flow.rs`).
fn track_const(c: &mut Ctx, i: &Instruction) {
    let (d, v) = match (i.name(), i.body) {
        ("s_mov_b32", Body::Sop1 { sdst, ssrc0 }) => (
            sdst,
            match ssrc0 {
                Operand::Int(v) => v as i32 as u32,
                Operand::Literal(v) => v,
                _ => return,
            },
        ),
        ("s_movk_i32", Body::Sopk { sdst, simm16, .. }) => (sdst, simm16 as i16 as i32 as u32),
        _ => return,
    };
    if let Operand::Sgpr(n) = d {
        if c.divergent() == 0 {
            c.flow.consts.insert(StateReg::Sgpr(n), v);
        }
    }
}

fn scalar(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    match i.body {
        Body::Sop2 { sdst, ssrc0, ssrc1 } => sop2(c, o, i, sdst, ssrc0, ssrc1),
        Body::Sopk {
            sdst,
            simm16,
            imm32,
        } => sopk(c, o, i, sdst, simm16, imm32),
        Body::Sop1 { sdst, ssrc0 } => sop1(c, o, i, sdst, ssrc0),
        Body::Sopc { ssrc0, ssrc1 } => sopc(c, o, i, ssrc0, ssrc1),
        Body::Sopp { simm16 } => sopp(c, o, i, simm16),
        _ => Err(unsupported(o, i, "not a scalar ALU body")),
    }
}

/// Bit-field extract as `interp::salu::bfe`, on `u64` (`bits` is 32 or 64): width 0 gives
/// 0; the width is clamped to `bits`; `signed` sign-extends from the field's top bit.
fn bfe(c: &mut Ctx, x: Word, off: Word, width: Word, bits: u32, signed: bool) -> CResult<Word> {
    let s = &mut c.s;
    let u64 = s.u64();
    let v = s.shr(u64, x, off)?;
    let limit = s.u32c(bits);
    let lt = s.cmp(Op::ULessThan, width, limit)?;
    let w = s.select(s.t.u32, lt, width, limit)?;
    let c64 = s.u32c(64);
    let full = s.cmp(Op::UGreaterThanEqual, w, c64)?;
    let one = s.u64c(1);
    let zero_w = s.u32c(0);
    // (1 << w) - 1, with w = 64 handled by the select (a shift by 64 is undefined).
    let w_safe = s.select(s.t.u32, full, zero_w, w)?;
    let p = s.shl(u64, one, w_safe)?;
    let m = s.sub(u64, p, one)?;
    let all = s.u64c(u64::MAX);
    let mask = s.select(u64, full, all, m)?;
    let mut r = s.and(u64, v, mask)?;
    if signed {
        // Sign bit of the field: r >> (w - 1) & 1, for 0 < w < 64. For w = 0 or w = 64
        // the shift amount is 0, never w - 1 = 0xffffffff or 63 + 1: a shift by 64 or
        // more is undefined in SPIR-V even when the result is discarded.
        let wz = s.cmp(Op::IEqual, w, zero_w)?;
        let keep = s.op2(Op::LogicalOr, s.t.bool, full, wz)?;
        let one32 = s.u32c(1);
        let wm1 = s.sub(s.t.u32, w, one32)?;
        let wm1_safe = s.select(s.t.u32, keep, zero_w, wm1)?;
        let top = s.shr(u64, r, wm1_safe)?;
        let topb = s.and(u64, top, one)?;
        let neg = s.nz64(topb)?;
        let nkeep = s.op1(Op::LogicalNot, s.t.bool, keep)?;
        let ext = s.op2(Op::LogicalAnd, s.t.bool, neg, nkeep)?;
        let nmask = s.not(u64, mask)?;
        let rs = s.or(u64, r, nmask)?;
        r = s.select(u64, ext, rs, r)?;
    }
    let wz = s.cmp(Op::IEqual, width, zero_w)?;
    let z = s.u64c(0);
    Ok(s.select(u64, wz, z, r)?)
}

/// Index of the first bit from the MSB (bit `bits - 1`) that differs from the sign bit,
/// `u32::MAX` when there is none (`s_flbit_i32`, `s_flbit_i32_i64`): the leading zeros of
/// `x ^ sign mask`. `x` is a `(lo, hi)` pair for 64 bits.
fn flbit_signed(c: &mut Ctx, lo: Word, hi: Option<Word>) -> CResult<Word> {
    let s = &mut c.s;
    let u32 = s.t.u32;
    let top_of = hi.unwrap_or(lo);
    let k31 = s.u32c(31);
    let top = s.shr(u32, top_of, k31)?;
    let z = s.u32c(0);
    let sign = s.sub(u32, z, top)?;
    let ylo = s.xor(u32, lo, sign)?;
    match hi {
        None => lz32(c, ylo),
        Some(h) => {
            let yhi = c.s.xor(u32, h, sign)?;
            lz64(c, ylo, yhi)
        }
    }
}

/// Leading zeros of a nonzero `u32`, `u32::MAX` for zero (`s_flbit_i32_b32`).
fn lz32(c: &mut Ctx, x: Word) -> CResult<Word> {
    let s = &mut c.s;
    let (u32, i32) = (s.t.u32, s.t.i32);
    let msb = s.ext(i32, glsl::FIND_U_MSB, &[x])?;
    let msb = s.as_u32(msb)?;
    let k31 = s.u32c(31);
    let lz = s.sub(u32, k31, msb)?;
    let z = s.nz(x)?;
    let max = s.u32c(u32::MAX);
    Ok(s.select(u32, z, lz, max)?)
}

/// Leading zeros of `hi:lo` over 64 bits, `u32::MAX` for zero.
fn lz64(c: &mut Ctx, lo: Word, hi: Word) -> CResult<Word> {
    let lzh = lz32(c, hi)?;
    let lzl = lz32(c, lo)?;
    let s = &mut c.s;
    let u32 = s.t.u32;
    let k32 = s.u32c(32);
    let lo_part = s.add(u32, k32, lzl)?;
    let lnz = s.nz(lo)?;
    let max = s.u32c(u32::MAX);
    let low = s.select(u32, lnz, lo_part, max)?;
    let hnz = s.nz(hi)?;
    Ok(s.select(u32, hnz, lzh, low)?)
}

/// Trailing zeros of a `u32`, `u32::MAX` for zero (FindILsb gives -1).
fn tz32(c: &mut Ctx, x: Word) -> CResult<Word> {
    let s = &mut c.s;
    let i32 = s.t.i32;
    let r = s.ext(i32, glsl::FIND_I_LSB, &[x])?;
    Ok(s.as_u32(r)?)
}

/// Trailing zeros of `hi:lo`, `u32::MAX` for zero.
fn tz64(c: &mut Ctx, lo: Word, hi: Word) -> CResult<Word> {
    let tl = tz32(c, lo)?;
    let th = tz32(c, hi)?;
    let s = &mut c.s;
    let u32 = s.t.u32;
    let k32 = s.u32c(32);
    let hp = s.add(u32, k32, th)?;
    let hnz = s.nz(hi)?;
    let max = s.u32c(u32::MAX);
    let high = s.select(u32, hnz, hp, max)?;
    let lnz = s.nz(lo)?;
    Ok(s.select(u32, lnz, tl, high)?)
}

fn popcount(c: &mut Ctx, x: Word) -> CResult<Word> {
    let u32 = c.s.t.u32;
    Ok(c.s.op1(Op::BitCount, u32, x)?)
}

/// `s_wqm`: every nibble with a bit set becomes 0xF. `x` is `u32` or `u64` (`ty`).
fn wqm(c: &mut Ctx, ty: Word, x: Word, wide: bool) -> CResult<Word> {
    let t = nibble_any(c, ty, x, wide)?;
    let s = &mut c.s;
    let mut r = t;
    for k in 1..4u32 {
        let kk = s.u32c(k);
        let sh = s.shl(ty, t, kk)?;
        r = s.or(ty, r, sh)?;
    }
    Ok(r)
}

/// Bit 0 of every nibble: whether the nibble has any bit set.
fn nibble_any(c: &mut Ctx, ty: Word, x: Word, wide: bool) -> CResult<Word> {
    let s = &mut c.s;
    let mut t = x;
    for k in 1..4u32 {
        let kk = s.u32c(k);
        let sh = s.shr(ty, x, kk)?;
        t = s.or(ty, t, sh)?;
    }
    let m = if wide {
        s.u64c(0x1111_1111_1111_1111)
    } else {
        s.u32c(0x1111_1111)
    };
    Ok(s.and(ty, t, m)?)
}

/// `s_quadmask`: bit q of the result is whether nibble q has a bit set.
fn quadmask(c: &mut Ctx, ty: Word, x: Word, wide: bool) -> CResult<Word> {
    let t = nibble_any(c, ty, x, wide)?;
    let s = &mut c.s;
    let mut r = if wide { s.u64c(0) } else { s.u32c(0) };
    let one = if wide { s.u64c(1) } else { s.u32c(1) };
    for q in 0..if wide { 16u32 } else { 8 } {
        let at = s.u32c(4 * q);
        let b = s.shr(ty, t, at)?;
        let b = s.and(ty, b, one)?;
        let to = s.u32c(q);
        let b = s.shl(ty, b, to)?;
        r = s.or(ty, r, b)?;
    }
    Ok(r)
}

fn sop2(
    c: &mut Ctx,
    o: usize,
    i: &Instruction,
    d: Operand,
    s0: Operand,
    s1: Operand,
) -> CResult<()> {
    let name = i.name();
    if name.ends_with("_b64") || name.ends_with("_u64") || name.ends_with("_i64") {
        let lit = if name.ends_with("_i64") {
            Wide::Sign
        } else {
            Wide::Zero
        };
        // The EXEC restore after a selection or loop: `s_or_b64 exec, exec, b` with EXEC
        // known to be a subset of `b` in every lane is `exec = b`, read from `b` alone (so
        // EXEC's per-lane path does not reach the result).
        let exec_lo = StateReg::Exec(Half::Lo);
        let restore = match (name, d, s0, s1) {
            ("s_or_b64", Operand::ExecLo, Operand::ExecLo, Operand::Sgpr(n))
            | ("s_or_b64", Operand::ExecLo, Operand::Sgpr(n), Operand::ExecLo)
                if n % 2 == 0 && c.within(exec_lo, StateReg::Sgpr(n)) =>
            {
                Some(Operand::Sgpr(n))
            }
            _ => None,
        };
        if let Some(b) = restore {
            let v = c.src64(o, i, b, Wide::Zero)?;
            let bound = pair_of(b).and_then(|r| c.flow.within.get(&r).copied());
            c.dst64(o, i, d, v)?;
            if let Some(x) = bound {
                c.flow.within.insert(exec_lo, x);
            }
            return write_scc(c, o, v, Scc::NonZero, true);
        }
        let a = c.src64(o, i, s0, lit)?;
        let b32 = matches!(
            name,
            "s_lshl_b64" | "s_lshr_b64" | "s_ashr_i64" | "s_bfe_u64" | "s_bfe_i64"
        );
        let u64 = c.s.u64();
        let b = if b32 {
            let v = c.src(o, i, s1)?;
            c.s.op1(Op::UConvert, u64, v)?
        } else if name == "s_bfm_b64" {
            c.s.u64c(0)
        } else {
            c.src64(o, i, s1, lit)?
        };
        let k63 = c.s.u64c(63);
        let (r, scc) = match name {
            "s_and_b64" => (c.s.and(u64, a, b)?, Scc::NonZero),
            "s_or_b64" => (c.s.or(u64, a, b)?, Scc::NonZero),
            "s_xor_b64" => (c.s.xor(u64, a, b)?, Scc::NonZero),
            "s_andn2_b64" => {
                let nb = c.s.not(u64, b)?;
                (c.s.and(u64, a, nb)?, Scc::NonZero)
            }
            "s_orn2_b64" => {
                let nb = c.s.not(u64, b)?;
                (c.s.or(u64, a, nb)?, Scc::NonZero)
            }
            "s_nand_b64" => {
                let x = c.s.and(u64, a, b)?;
                (c.s.not(u64, x)?, Scc::NonZero)
            }
            "s_nor_b64" => {
                let x = c.s.or(u64, a, b)?;
                (c.s.not(u64, x)?, Scc::NonZero)
            }
            "s_xnor_b64" => {
                let x = c.s.xor(u64, a, b)?;
                (c.s.not(u64, x)?, Scc::NonZero)
            }
            "s_lshl_b64" | "s_lshr_b64" | "s_ashr_i64" => {
                let sh = c.s.and(u64, b, k63)?;
                let r = match name {
                    "s_lshl_b64" => c.s.shl(u64, a, sh)?,
                    "s_lshr_b64" => c.s.shr(u64, a, sh)?,
                    _ => c.s.sar(u64, a, sh)?,
                };
                (r, Scc::NonZero)
            }
            "s_bfm_b64" => {
                let w = c.src(o, i, s0)?;
                let off = c.src(o, i, s1)?;
                let (u32, k63) = (c.s.t.u32, c.s.u32c(63));
                let w = c.s.and(u32, w, k63)?;
                let off = c.s.and(u32, off, k63)?;
                let one = c.s.u64c(1);
                let p = c.s.shl(u64, one, w)?;
                let m = c.s.sub(u64, p, one)?;
                (c.s.shl(u64, m, off)?, Scc::Keep)
            }
            "s_bfe_u64" | "s_bfe_i64" => {
                let (lo, _) = c.s.split(b)?;
                let u32 = c.s.t.u32;
                let k63 = c.s.u32c(63);
                let off = c.s.and(u32, lo, k63)?;
                let k16 = c.s.u32c(16);
                let k7f = c.s.u32c(0x7f);
                let w = c.s.shr(u32, lo, k16)?;
                let w = c.s.and(u32, w, k7f)?;
                (bfe(c, a, off, w, 64, name == "s_bfe_i64")?, Scc::NonZero)
            }
            "s_cselect_b64" => {
                let cc = c.scc()?;
                (c.s.select(u64, cc, a, b)?, Scc::Keep)
            }
            _ => return Err(unimplemented(o, i, "SOP2 64-bit opcode")),
        };
        c.dst64(o, i, d, r)?;
        // Provenance for s_cbranch_vcc* (flow.rs): EXEC AND a wave-wide value.
        // The wave-wide value must be 0 or all ones: then in every lane in EXEC the bit
        // is the same, and this lane's bit is the wave's answer.
        let wave = |c: &Ctx, op: Operand| -> bool {
            match op {
                Operand::Int(0 | -1) => true,
                Operand::Sgpr(n) => {
                    c.flow.full.contains(&StateReg::Sgpr(n))
                        && [StateReg::Sgpr(n), StateReg::Sgpr(n + 1)]
                            .iter()
                            .all(|&r| c.spread(r) == crate::abi::Spread::Wave && !c.diverged(r))
                }
                _ => false,
            }
        };
        let ex = |op: Operand| op == Operand::ExecLo;
        // Only where EXEC is known not to be 0 (reviews R1 and C4): in the arm of an EXEC
        // test that the lanes in EXEC take, with EXEC unchanged since its entry. Every
        // invocation there is a lane in EXEC, so "EXEC AND U != 0" is "U != 0" exactly.
        let and_exec = c.exec_nonzero()
            && match name {
                "s_and_b64" => ex(s0) && wave(c, s1) || ex(s1) && wave(c, s0),
                "s_andn2_b64" => ex(s0) && wave(c, s1),
                _ => false,
            };
        if and_exec {
            let lo = match d {
                Operand::VccLo => Some(StateReg::Vcc(Half::Lo)),
                Operand::Sgpr(n) => Some(StateReg::Sgpr(n)),
                _ => None,
            };
            if let Some(lo) = lo {
                // The wave-wide answer "some lane in EXEC has the bit", assuming some lane
                // is in EXEC: whether the 0-or-all-ones value is all ones.
                let u = if ex(s0) { s1 } else { s0 };
                let uv = c.src64(o, i, u, Wide::Zero)?;
                let ones = c.s.nz64(uv)?;
                let set = if name == "s_andn2_b64" {
                    let bt = c.s.t.bool;
                    c.s.op1(Op::LogicalNot, bt, ones)?
                } else {
                    ones
                };
                let bit = c.s.bit(set)?;
                let var = c.shadow(lo);
                c.s.store(var, bit)?;
                c.flow.exec_and.insert(lo);
            }
        }
        return write_scc(c, o, r, scc, true);
    }
    let a = c.src(o, i, s0)?;
    let b = c.src(o, i, s1)?;
    let (u32, u64) = (c.s.t.u32, c.s.u64());
    let k31 = c.s.u32c(31);
    let (r, scc) = match name {
        "s_add_u32" => {
            let r = c.s.add(u32, a, b)?;
            let cy = c.s.cmp(Op::ULessThan, r, a)?;
            (r, Scc::Set(cy))
        }
        "s_sub_u32" => {
            let r = c.s.sub(u32, a, b)?;
            let bw = c.s.cmp(Op::ULessThan, a, b)?;
            (r, Scc::Set(bw))
        }
        "s_add_i32" | "s_sub_i32" => {
            let add = name == "s_add_i32";
            let r = if add {
                c.s.add(u32, a, b)?
            } else {
                c.s.sub(u32, a, b)?
            };
            // Signed overflow: add: (a ^ r) & (b ^ r) < 0; sub: (a ^ b) & (a ^ r) < 0.
            let x1 = if add {
                c.s.xor(u32, a, r)?
            } else {
                c.s.xor(u32, a, b)?
            };
            let x2 = if add {
                c.s.xor(u32, b, r)?
            } else {
                c.s.xor(u32, a, r)?
            };
            let x = c.s.and(u32, x1, x2)?;
            let xi = c.s.as_i32(x)?;
            let z = c.s.i32c(0);
            let ov = c.s.cmp(Op::SLessThan, xi, z)?;
            (r, Scc::Set(ov))
        }
        "s_addc_u32" | "s_subb_u32" => {
            let cin = c.get(StateReg::Scc)?;
            let a64 = c.s.op1(Op::UConvert, u64, a)?;
            let b64 = c.s.op1(Op::UConvert, u64, b)?;
            let c64 = c.s.op1(Op::UConvert, u64, cin)?;
            if name == "s_addc_u32" {
                let t = c.s.add(u64, a64, b64)?;
                let t = c.s.add(u64, t, c64)?;
                let (lo, hi) = c.s.split(t)?;
                let cy = c.s.nz(hi)?;
                (lo, Scc::Set(cy))
            } else {
                let need = c.s.add(u64, b64, c64)?;
                let bw = c.s.cmp(Op::ULessThan, a64, need)?;
                let r = c.s.sub(u32, a, b)?;
                let r = c.s.sub(u32, r, cin)?;
                (r, Scc::Set(bw))
            }
        }
        "s_min_i32" | "s_max_i32" | "s_min_u32" | "s_max_u32" => {
            let (ai, bi) = (c.s.as_i32(a)?, c.s.as_i32(b)?);
            let win = match name {
                "s_min_i32" => c.s.cmp(Op::SLessThan, ai, bi)?,
                "s_max_i32" => c.s.cmp(Op::SGreaterThan, ai, bi)?,
                "s_min_u32" => c.s.cmp(Op::ULessThan, a, b)?,
                _ => c.s.cmp(Op::UGreaterThan, a, b)?,
            };
            (c.s.select(u32, win, a, b)?, Scc::Set(win))
        }
        "s_cselect_b32" => {
            let cc = c.scc()?;
            (c.s.select(u32, cc, a, b)?, Scc::Keep)
        }
        "s_and_b32" => (c.s.and(u32, a, b)?, Scc::NonZero),
        "s_or_b32" => (c.s.or(u32, a, b)?, Scc::NonZero),
        "s_xor_b32" => (c.s.xor(u32, a, b)?, Scc::NonZero),
        "s_andn2_b32" => {
            let nb = c.s.not(u32, b)?;
            (c.s.and(u32, a, nb)?, Scc::NonZero)
        }
        "s_orn2_b32" => {
            let nb = c.s.not(u32, b)?;
            (c.s.or(u32, a, nb)?, Scc::NonZero)
        }
        "s_nand_b32" => {
            let x = c.s.and(u32, a, b)?;
            (c.s.not(u32, x)?, Scc::NonZero)
        }
        "s_nor_b32" => {
            let x = c.s.or(u32, a, b)?;
            (c.s.not(u32, x)?, Scc::NonZero)
        }
        "s_xnor_b32" => {
            let x = c.s.xor(u32, a, b)?;
            (c.s.not(u32, x)?, Scc::NonZero)
        }
        "s_lshl_b32" | "s_lshr_b32" | "s_ashr_i32" => {
            let sh = c.s.and(u32, b, k31)?;
            let r = match name {
                "s_lshl_b32" => c.s.shl(u32, a, sh)?,
                "s_lshr_b32" => c.s.shr(u32, a, sh)?,
                _ => {
                    let i32 = c.s.t.i32;
                    let ai = c.s.as_i32(a)?;
                    let r = c.s.sar(i32, ai, sh)?;
                    c.s.as_u32(r)?
                }
            };
            (r, Scc::NonZero)
        }
        "s_bfm_b32" => {
            let w = c.s.and(u32, a, k31)?;
            let off = c.s.and(u32, b, k31)?;
            let one = c.s.u32c(1);
            let p = c.s.shl(u32, one, w)?;
            let m = c.s.sub(u32, p, one)?;
            (c.s.shl(u32, m, off)?, Scc::Keep)
        }
        "s_mul_i32" => (c.s.op2(Op::IMul, u32, a, b)?, Scc::Keep),
        "s_bfe_u32" | "s_bfe_i32" => {
            let off = c.s.and(u32, b, k31)?;
            let k16 = c.s.u32c(16);
            let k7f = c.s.u32c(0x7f);
            let w = c.s.shr(u32, b, k16)?;
            let w = c.s.and(u32, w, k7f)?;
            let a64 = c.s.op1(Op::UConvert, u64, a)?;
            let r = bfe(c, a64, off, w, 32, name == "s_bfe_i32")?;
            let (lo, _) = c.s.split(r)?;
            (lo, Scc::NonZero)
        }
        "s_absdiff_i32" => {
            let dlt = c.s.sub(u32, a, b)?;
            (abs(c, dlt)?, Scc::NonZero)
        }
        _ => return Err(unimplemented(o, i, "SOP2 opcode")),
    };
    c.dst(o, i, d, r)?;
    write_scc(c, o, r, scc, false)
}

/// Wrapping absolute value of an `i32` held as `u32`.
fn abs(c: &mut Ctx, x: Word) -> CResult<Word> {
    let s = &mut c.s;
    let u32 = s.t.u32;
    let xi = s.as_i32(x)?;
    let z = s.i32c(0);
    let neg = s.cmp(Op::SLessThan, xi, z)?;
    let zu = s.u32c(0);
    let nx = s.sub(u32, zu, x)?;
    Ok(s.select(u32, neg, nx, x)?)
}

fn write_scc(c: &mut Ctx, o: usize, r: Word, scc: Scc, wide: bool) -> CResult<()> {
    match scc {
        Scc::Keep => Ok(()),
        Scc::Set(b) => c.set_scc(b),
        Scc::NonZero => {
            let b = if wide {
                mask::scc_of(c, o, r)?
            } else {
                c.s.nz(r)?
            };
            c.set_scc(b)
        }
    }
}

fn compare(c: &mut Ctx, op: &str, signed: bool, a: Word, b: Word) -> Option<CResult<Word>> {
    let o = match (op, signed) {
        ("eq", _) => Op::IEqual,
        ("lg", _) => Op::INotEqual,
        ("gt", true) => Op::SGreaterThan,
        ("ge", true) => Op::SGreaterThanEqual,
        ("lt", true) => Op::SLessThan,
        ("le", true) => Op::SLessThanEqual,
        ("gt", false) => Op::UGreaterThan,
        ("ge", false) => Op::UGreaterThanEqual,
        ("lt", false) => Op::ULessThan,
        ("le", false) => Op::ULessThanEqual,
        _ => return None,
    };
    Some((|| {
        let (a, b) = if signed {
            (c.s.as_i32(a)?, c.s.as_i32(b)?)
        } else {
            (a, b)
        };
        Ok(c.s.cmp(o, a, b)?)
    })())
}

fn sopk(
    c: &mut Ctx,
    o: usize,
    i: &Instruction,
    d: Operand,
    k: u16,
    imm32: Option<u32>,
) -> CResult<()> {
    let name = i.name();
    let ks = c.s.u32c(k as i16 as i32 as u32);
    let ku = c.s.u32c(u32::from(k));
    if let Some(cmp) = name.strip_prefix("s_cmpk_") {
        let v = c.src(o, i, d)?;
        let (op, ty) = cmp.split_at(2);
        let signed = ty == "_i32";
        let imm = if signed { ks } else { ku };
        let r =
            compare(c, op, signed, v, imm).ok_or_else(|| unimplemented(o, i, "SOPK compare"))??;
        return c.set_scc(r);
    }
    let u32 = c.s.t.u32;
    match name {
        "s_movk_i32" => c.dst(o, i, d, ks),
        "s_cmovk_i32" => {
            let cc = c.scc()?;
            let old = c.src(o, i, d)?;
            let v = c.s.select(u32, cc, ks, old)?;
            c.dst(o, i, d, v)
        }
        "s_addk_i32" => {
            let v = c.src(o, i, d)?;
            let r = c.s.add(u32, v, ks)?;
            let x1 = c.s.xor(u32, v, r)?;
            let x2 = c.s.xor(u32, ks, r)?;
            let x = c.s.and(u32, x1, x2)?;
            let xi = c.s.as_i32(x)?;
            let z = c.s.i32c(0);
            let ov = c.s.cmp(Op::SLessThan, xi, z)?;
            c.dst(o, i, d, r)?;
            c.set_scc(ov)
        }
        "s_mulk_i32" => {
            let v = c.src(o, i, d)?;
            let r = c.s.op2(Op::IMul, u32, v, ks)?;
            c.dst(o, i, d, r)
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
            let mode = c.get(StateReg::Mode)?;
            if name == "s_getreg_b32" {
                let (offc, maskc) = (c.s.u32c(off), c.s.u32c(mask));
                let v = c.s.shr(u32, mode, offc)?;
                let v = c.s.and(u32, v, maskc)?;
                c.dst(o, i, d, v)
            } else {
                let v = match imm32 {
                    Some(v) => c.s.u32c(v),
                    None => c.src(o, i, d)?,
                };
                let field = mask << off;
                // The float fields (9:0) the VALU lowering depends on: known after a
                // constant write, unknown after a write from a register.
                if field & 0x3ff != 0 {
                    c.flow.mode = match (c.flow.mode, imm32) {
                        (Some(m), Some(v)) => Some((m & !field | v << off & field) & 0x3ff),
                        _ => None,
                    };
                }
                let (offc, fc, nfc) = (c.s.u32c(off), c.s.u32c(field), c.s.u32c(!field));
                let keep = c.s.and(u32, mode, nfc)?;
                let sh = c.s.shl(u32, v, offc)?;
                let put = c.s.and(u32, sh, fc)?;
                let m = c.s.or(u32, keep, put)?;
                c.set(StateReg::Mode, m)
            }
        }
        _ => Err(unimplemented(o, i, "SOPK opcode")),
    }
}

fn sop1(c: &mut Ctx, o: usize, i: &Instruction, d: Operand, s0: Operand) -> CResult<()> {
    let name = i.name();
    if name == "s_wqm_b64" {
        if let Some(lo) = pair_of(s0) {
            let hi =
                crate::regs::pair_hi(lo).ok_or_else(|| unsupported(o, i, "WQM source pair"))?;
            if c.spread(lo) == Spread::Lane || c.spread(hi) == Spread::Lane {
                // Quad expansion cannot be performed on a lane's isolated mask word.
                // Never widen a parked region's visit (8c R-a/R-b).
                if c.divergent() != 0 {
                    return Err(unsupported(
                        o,
                        i,
                        "WQM expansion under per-lane control flow",
                    ));
                }
                let bit = c.lane_bit(o, lo, hi)?;
                let bit = c.s.bit(bit)?;
                let mut any = c.s.boolc(false);
                for m in 0..4 {
                    let v = c
                        .abi
                        .quad_broadcast(&mut c.s, bit, m)
                        .map_err(abi(Some(o)))?;
                    let v = c.s.nz(v)?;
                    any = c.s.op2(Op::LogicalOr, c.s.t.bool, any, v)?;
                }
                let value = c.lane_mask(o, any)?;
                c.dst64(o, i, d, value)?;
                c.set_scc(any)?;
                // salu_end marks the mask Lane and SCC Any; no whole-wave reduction.
                c.lane_read = true;
                return Ok(());
            }
        }
    }
    let (u32, u64) = (c.s.t.u32, c.s.u64());
    if let Some(op) = name.strip_suffix("_saveexec_b64") {
        let s = c.src64(o, i, s0, Wide::Zero)?;
        let e = c.exec()?;
        let n = match &op[2..] {
            "and" => c.s.and(u64, s, e)?,
            "or" => c.s.or(u64, s, e)?,
            "xor" => c.s.xor(u64, s, e)?,
            "andn2" => {
                let ne = c.s.not(u64, e)?;
                c.s.and(u64, s, ne)?
            }
            "orn2" => {
                let ne = c.s.not(u64, e)?;
                c.s.or(u64, s, ne)?
            }
            "nand" => {
                let x = c.s.and(u64, s, e)?;
                c.s.not(u64, x)?
            }
            "nor" => {
                let x = c.s.or(u64, s, e)?;
                c.s.not(u64, x)?
            }
            "xnor" => {
                let x = c.s.xor(u64, s, e)?;
                c.s.not(u64, x)?
            }
            _ => return Err(unimplemented(o, i, "saveexec opcode")),
        };
        c.dst64(o, i, d, e)?;
        c.set64(StateReg::Exec(Half::Lo), StateReg::Exec(Half::Hi), n)?;
        let nz = mask::scc_of(c, o, n)?;
        return c.set_scc(nz);
    }
    match name {
        "s_getpc_b64" => {
            let base = c.code_va(o)?;
            let k = c.s.u64c(4 * (o as u64 + 1));
            let pc = c.s.add(u64, base, k)?;
            return c.dst64(o, i, d, pc);
        }
        "s_movrels_b32" | "s_movreld_b32" | "s_movrels_b64" | "s_movreld_b64" => {
            return movrel(c, o, i, d, s0);
        }
        _ => {}
    }
    if name.ends_with("_b64") || name.ends_with("_i64") {
        let a = c.src64(o, i, s0, Wide::Zero)?;
        enum Res {
            W64(Word),
            W32(Word),
        }
        let (r, scc) = match name {
            "s_mov_b64" => (Res::W64(a), Scc::Keep),
            "s_cmov_b64" => {
                let cc = c.scc()?;
                let old = c.src64(o, i, d, Wide::Zero)?;
                (Res::W64(c.s.select(u64, cc, a, old)?), Scc::Keep)
            }
            "s_not_b64" => {
                // SCC = result != 0 (guide 12-27): through `mask::scc_of`, which keeps the
                // lane's bit when the source is a per-lane mask.
                let r = c.s.not(u64, a)?;
                (Res::W64(r), Scc::NonZero)
            }
            "s_wqm_b64" => {
                let r = wqm(c, u64, a, true)?;
                let nz = c.s.nz64(r)?;
                (Res::W64(r), Scc::Set(nz))
            }
            "s_quadmask_b64" => {
                let r = quadmask(c, u64, a, true)?;
                let nz = c.s.nz64(r)?;
                (Res::W64(r), Scc::Set(nz))
            }
            "s_brev_b64" => {
                let (lo, hi) = c.s.split(a)?;
                let rlo = c.s.op1(Op::BitReverse, u32, hi)?;
                let rhi = c.s.op1(Op::BitReverse, u32, lo)?;
                (Res::W64(c.s.pack(rlo, rhi)?), Scc::Keep)
            }
            "s_bcnt0_i32_b64" | "s_bcnt1_i32_b64" => {
                let (lo, hi) = c.s.split(a)?;
                let pl = popcount(c, lo)?;
                let ph = popcount(c, hi)?;
                let ones = c.s.add(u32, pl, ph)?;
                let r = if name == "s_bcnt1_i32_b64" {
                    ones
                } else {
                    let k64 = c.s.u32c(64);
                    c.s.sub(u32, k64, ones)?
                };
                let nz = c.s.nz(r)?;
                (Res::W32(r), Scc::Set(nz))
            }
            "s_ff0_i32_b64" | "s_ff1_i32_b64" => {
                let x = if name == "s_ff0_i32_b64" {
                    c.s.not(u64, a)?
                } else {
                    a
                };
                let (lo, hi) = c.s.split(x)?;
                (Res::W32(tz64(c, lo, hi)?), Scc::Keep)
            }
            "s_flbit_i32_b64" => {
                let (lo, hi) = c.s.split(a)?;
                (Res::W32(lz64(c, lo, hi)?), Scc::Keep)
            }
            "s_flbit_i32_i64" => {
                let (lo, hi) = c.s.split(a)?;
                (Res::W32(flbit_signed(c, lo, Some(hi))?), Scc::Keep)
            }
            "s_bitset0_b64" | "s_bitset1_b64" => {
                let bit = c.src(o, i, s0)?;
                let k63 = c.s.u32c(63);
                let bit = c.s.and(u32, bit, k63)?;
                let cur = c.src64(o, i, d, Wide::Zero)?;
                let one = c.s.u64c(1);
                let m = c.s.shl(u64, one, bit)?;
                let r = if name == "s_bitset1_b64" {
                    c.s.or(u64, cur, m)?
                } else {
                    let nm = c.s.not(u64, m)?;
                    c.s.and(u64, cur, nm)?
                };
                (Res::W64(r), Scc::Keep)
            }
            _ => return Err(unimplemented(o, i, "SOP1 64-bit opcode")),
        };
        let (r, wide) = match r {
            Res::W64(r) => {
                c.dst64(o, i, d, r)?;
                (r, true)
            }
            Res::W32(r) => {
                c.dst(o, i, d, r)?;
                (r, false)
            }
        };
        return write_scc(c, o, r, scc, wide);
    }
    let a = c.src(o, i, s0)?;
    let k31 = c.s.u32c(31);
    let (r, scc) = match name {
        "s_mov_b32" => (a, Scc::Keep),
        "s_cmov_b32" => {
            let cc = c.scc()?;
            let old = c.src(o, i, d)?;
            (c.s.select(u32, cc, a, old)?, Scc::Keep)
        }
        "s_not_b32" => (c.s.not(u32, a)?, Scc::NonZero),
        "s_wqm_b32" => (wqm(c, u32, a, false)?, Scc::NonZero),
        "s_quadmask_b32" => (quadmask(c, u32, a, false)?, Scc::NonZero),
        "s_brev_b32" => (c.s.op1(Op::BitReverse, u32, a)?, Scc::Keep),
        "s_bcnt0_i32_b32" => {
            let n = c.s.not(u32, a)?;
            (popcount(c, n)?, Scc::NonZero)
        }
        "s_bcnt1_i32_b32" => (popcount(c, a)?, Scc::NonZero),
        "s_ff0_i32_b32" => {
            let n = c.s.not(u32, a)?;
            (tz32(c, n)?, Scc::Keep)
        }
        "s_ff1_i32_b32" => (tz32(c, a)?, Scc::Keep),
        "s_flbit_i32_b32" => (lz32(c, a)?, Scc::Keep),
        "s_flbit_i32" => (flbit_signed(c, a, None)?, Scc::Keep),
        "s_sext_i32_i8" | "s_sext_i32_i16" => {
            let i32 = c.s.t.i32;
            let ai = c.s.as_i32(a)?;
            let z = c.s.u32c(0);
            let w = c.s.u32c(if name == "s_sext_i32_i8" { 8 } else { 16 });
            let r = c.s.b.bit_field_s_extract(i32, None, ai, z, w)?;
            (c.s.as_u32(r)?, Scc::Keep)
        }
        "s_bitset0_b32" | "s_bitset1_b32" => {
            let cur = c.src(o, i, d)?;
            let bit = c.s.and(u32, a, k31)?;
            let one = c.s.u32c(1);
            let m = c.s.shl(u32, one, bit)?;
            let r = if name == "s_bitset1_b32" {
                c.s.or(u32, cur, m)?
            } else {
                let nm = c.s.not(u32, m)?;
                c.s.and(u32, cur, nm)?
            };
            (r, Scc::Keep)
        }
        "s_abs_i32" => (abs(c, a)?, Scc::NonZero),
        _ => return Err(unimplemented(o, i, "SOP1 opcode")),
    };
    c.dst(o, i, d, r)?;
    write_scc(c, o, r, scc, false)
}

/// `s_movrels`/`s_movreld` (as `interp::salu::movrel`): the SGPR index is the register
/// number plus M0; out of range is at or past the wave's SGPR allocation
/// ([`HostAbi::sgpr_allocation`](crate::HostAbi::sgpr_allocation)); a source out of range
/// reads SGPR0, a destination out of range writes nothing (guide 3.6.1). The index is a
/// runtime value, so the read selects among the allocated SGPRs and the write updates
/// each one conditionally.
fn movrel(c: &mut Ctx, o: usize, i: &Instruction, d: Operand, s0: Operand) -> CResult<()> {
    let name = i.name();
    let (Operand::Sgpr(dn), Operand::Sgpr(sn)) = (d, s0) else {
        return Err(unsupported(o, i, "s_movrel with a non-SGPR operand"));
    };
    let m0 = c.get(StateReg::M0)?;
    let wide = name.ends_with("_b64");
    let reads = name.starts_with("s_movrels");
    let u32 = c.s.t.u32;
    // Guide 3.6.1: out of range is `sgpr >= sgpr_size`, the wave's allocation.
    let size = (c.launch.sgprs as usize).clamp(1, 104);
    // The register named directly (every dword of it) must be in the allocation.
    let direct = usize::from(if reads { dn } else { sn }) + usize::from(wide);
    if direct >= size {
        return Err(unsupported(o, i, "SGPR outside the wave's allocation"));
    }
    let all: Vec<Word> = (0..size as u8)
        .map(|n| c.get(StateReg::Sgpr(n)))
        .collect::<CResult<_>>()?;
    // A 64-bit move partly out of range is handled dword by dword (ASSUMED: the guide is
    // silent; console question in F1).
    let n = if wide { 2 } else { 1 };
    let mut vals = Vec::new();
    for k in 0..n {
        let v = if reads {
            let idx = index(c, u32::from(sn) + k, m0)?;
            let mut v = all[0];
            for (r, &w) in all.iter().enumerate() {
                let rc = c.s.u64c(r as u64);
                let eq = c.s.cmp(Op::IEqual, idx, rc)?;
                v = c.s.select(u32, eq, w, v)?;
            }
            v
        } else {
            match all.get(usize::from(sn) + k as usize) {
                Some(&w) => w,
                None => all[0],
            }
        };
        vals.push(v);
    }
    if reads {
        for (k, v) in vals.into_iter().enumerate() {
            let dst = usize::from(dn) + k;
            if dst < size {
                c.set(StateReg::Sgpr(dst as u8), v)?;
            }
        }
    } else {
        // One pass over the register file: the second dword of a 64-bit move must not be
        // undone by the first one's pass.
        let idx: Vec<Word> = (0..n)
            .map(|k| index(c, u32::from(dn) + k, m0))
            .collect::<CResult<_>>()?;
        for (r, &old) in all.iter().enumerate() {
            let rc = c.s.u64c(r as u64);
            let mut nv = old;
            for (k, &v) in vals.iter().enumerate().rev() {
                let eq = c.s.cmp(Op::IEqual, idx[k], rc)?;
                nv = c.s.select(u32, eq, v, nv)?;
            }
            c.set(StateReg::Sgpr(r as u8), nv)?;
        }
    }
    Ok(())
}

/// `base + M0` as `u64`, so that a large M0 does not wrap back into the register file.
fn index(c: &mut Ctx, base: u32, m0: Word) -> CResult<Word> {
    let u64 = c.s.u64();
    let m = c.s.op1(Op::UConvert, u64, m0)?;
    let b = c.s.u64c(u64::from(base));
    Ok(c.s.add(u64, b, m)?)
}

fn sopc(c: &mut Ctx, o: usize, i: &Instruction, s0: Operand, s1: Operand) -> CResult<()> {
    let name = i.name();
    let u32 = c.s.t.u32;
    if name == "s_setvskip" {
        let a = c.src(o, i, s0)?;
        let b = c.src(o, i, s1)?;
        let k31 = c.s.u32c(31);
        let sh = c.s.and(u32, b, k31)?;
        let bit = c.s.shr(u32, a, sh)?;
        let one = c.s.u32c(1);
        let bit = c.s.and(u32, bit, one)?;
        let k28 = c.s.u32c(28);
        let bit = c.s.shl(u32, bit, k28)?;
        let mode = c.get(StateReg::Mode)?;
        let clr = c.s.u32c(!(1 << 28));
        let m = c.s.and(u32, mode, clr)?;
        let m = c.s.or(u32, m, bit)?;
        return c.set(StateReg::Mode, m);
    }
    if name.starts_with("s_bitcmp") {
        let wide = name.ends_with("_b64");
        let u64 = c.s.u64();
        let a = if wide {
            c.src64(o, i, s0, Wide::Zero)?
        } else {
            let v = c.src(o, i, s0)?;
            c.s.op1(Op::UConvert, u64, v)?
        };
        let b = c.src(o, i, s1)?;
        let m = c.s.u32c(if wide { 63 } else { 31 });
        let b = c.s.and(u32, b, m)?;
        let bit = c.s.shr(u64, a, b)?;
        let one = c.s.u64c(1);
        let bit = c.s.and(u64, bit, one)?;
        let set = c.s.nz64(bit)?;
        let r = if name.starts_with("s_bitcmp1") {
            set
        } else {
            let bt = c.s.t.bool;
            c.s.op1(Op::LogicalNot, bt, set)?
        };
        return c.set_scc(r);
    }
    let a = c.src(o, i, s0)?;
    let b = c.src(o, i, s1)?;
    let Some(rest) = name.strip_prefix("s_cmp_") else {
        return Err(unimplemented(o, i, "SOPC opcode"));
    };
    let (op, ty) = rest.split_at(2);
    let r =
        compare(c, op, ty == "_i32", a, b).ok_or_else(|| unimplemented(o, i, "SOPC compare"))??;
    c.set_scc(r)
}

fn sopp(c: &mut Ctx, o: usize, i: &Instruction, simm16: u16) -> CResult<()> {
    match i.name() {
        "s_sendmsg" => {
            // A message is sent once by the wave; under per-lane control flow each
            // invocation would send its own (review R3).
            if c.divergent() > 0 {
                return Err(unsupported(o, i, "s_sendmsg under per-lane control flow"));
            }
            let m0 = c.get(StateReg::M0)?;
            let lo = c.get(StateReg::Exec(Half::Lo))?;
            let hi = c.get(StateReg::Exec(Half::Hi))?;
            let m = Message {
                offset: o,
                index: c.messages,
                simm16,
            };
            c.messages += 1;
            c.abi
                .message(&mut c.s, &m, m0, [lo, hi])
                .map_err(abi(Some(o)))
        }
        "s_sendmsghalt" | "s_sethalt" => Err(unimplemented(o, i, "halting the wave")),
        "s_setkill" => Err(unimplemented(o, i, "the KILL bit")),
        _ => Err(unimplemented(o, i, "SOPP opcode")),
    }
}
