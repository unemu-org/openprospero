// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Per-lane masks (design note, section 5; `regs.rs` has the representation).
//!
//! A vector compare or carry-out writes a 64-bit mask whose bits come from different
//! lanes. With one invocation per lane, each invocation computes only its own bit, so the
//! register holds `1 << lane` or 0 and is marked [`Spread::Lane`]. That is exact for every
//! consumer that reads only this lane's bit (`v_cndmask_b32`, `v_addc_u32`, the EXEC test
//! of a write) and for bitwise 64-bit scalar operations, whose bit `L` depends only on
//! bit `L` of the sources. The SCC such an operation writes ("result != 0") is an OR over
//! the lanes; each invocation keeps its own bit of the result and SCC is marked
//! [`Spread::Any`]. Any other read of such a register needs the whole wave and is a named
//! error in `Ctx::get` (classes W2, W3), until the wave-64 emulation of the design note. A
//! branch on such an SCC is translated when `scc_mask.rs` proves that one side can stand
//! for both (`flow::cond`).

use rspirv::spirv::Word;

use crate::abi::{Spread, StateReg};
use crate::regs::{CResult, Ctx};

/// Scalar operations whose result bit `L` depends only on bit `L` of the sources (and on
/// a wave-wide SCC): they keep a per-lane mask a per-lane mask.
const BITWISE: &[&str] = &[
    "s_and_b64",
    "s_or_b64",
    "s_xor_b64",
    "s_andn2_b64",
    "s_orn2_b64",
    "s_nand_b64",
    "s_nor_b64",
    "s_xnor_b64",
    "s_mov_b64",
    "s_not_b64",
    "s_cmov_b64",
    "s_cselect_b64",
    "s_and_saveexec_b64",
    "s_or_saveexec_b64",
    "s_xor_saveexec_b64",
    "s_andn2_saveexec_b64",
    "s_orn2_saveexec_b64",
    "s_nand_saveexec_b64",
    "s_nor_saveexec_b64",
    "s_xnor_saveexec_b64",
];

/// Before a scalar instruction: whether it may read per-lane masks.
pub(crate) fn salu_begin(c: &mut Ctx, name: &str) {
    c.lane_ok = BITWISE.contains(&name);
}

/// After a scalar instruction: if it read a per-lane mask, everything it wrote is one
/// (SCC: a per-lane SCC, see [`scc_of`]).
pub(crate) fn salu_end(c: &mut Ctx) {
    if c.lane_read {
        for r in c.touched.clone() {
            let sp = if r == StateReg::Scc {
                Spread::Any
            } else {
                Spread::Lane
            };
            c.mark(r, sp);
        }
    }
    c.lane_ok = false;
}

/// After a scalar instruction: whether its 64-bit destination is 0 or all ones (for the
/// VCC-branch provenance in `flow.rs`): constants 0 and -1, and bitwise operations,
/// moves and selects of such values.
pub(crate) fn track_full(c: &mut Ctx, i: &opgpu_gcn::decode::Instruction) {
    use opgpu_gcn::decode::Body;
    use opgpu_gcn::Operand;
    let lo = |op: Operand| match op {
        Operand::Sgpr(n) => Some(StateReg::Sgpr(n)),
        Operand::VccLo => Some(StateReg::Vcc(crate::abi::Half::Lo)),
        Operand::ExecLo => Some(StateReg::Exec(crate::abi::Half::Lo)),
        _ => None,
    };
    let full = |c: &Ctx, op: Operand| match op {
        Operand::Int(0 | -1) => true,
        o => lo(o).is_some_and(|r| c.flow.full.contains(&r)),
    };
    let name = i.name();
    let (d, yes) = match i.body {
        Body::Sop1 { sdst, ssrc0 } => match name {
            "s_mov_b64" | "s_not_b64" => (sdst, full(c, ssrc0)),
            "s_cmov_b64" => (sdst, full(c, ssrc0) && full(c, sdst)),
            _ => return,
        },
        Body::Sop2 { sdst, ssrc0, ssrc1 } => match name {
            "s_and_b64" | "s_or_b64" | "s_xor_b64" | "s_andn2_b64" | "s_orn2_b64"
            | "s_nand_b64" | "s_nor_b64" | "s_xnor_b64" | "s_cselect_b64" => {
                (sdst, full(c, ssrc0) && full(c, ssrc1))
            }
            _ => return,
        },
        _ => return,
    };
    if let (Some(r), true) = (lo(d), yes) {
        c.flow.full.insert(r);
    }
}

/// SCC = `r != 0` for the 64-bit result `r` of a bitwise operation: the comparison when
/// the operation read only wave-wide values, this lane's bit of `r` when it read a
/// per-lane mask (the SCC is then marked [`Spread::Any`] by [`salu_end`]).
pub(crate) fn scc_of(c: &mut Ctx, o: usize, r: Word) -> CResult<Word> {
    if !c.lane_read {
        return Ok(c.s.nz64(r)?);
    }
    let l = c.lane(o)?;
    let (u32, k63) = (c.s.t.u32, c.s.u32c(63));
    let l = c.s.and(u32, l, k63)?;
    let u64 = c.s.u64();
    let sh = c.s.shr(u64, r, l)?;
    let one = c.s.u64c(1);
    let b = c.s.and(u64, sh, one)?;
    Ok(c.s.nz64(b)?)
}

/// Write the per-lane mask bit `bit` (bool) of a vector instruction to the 64-bit scalar
/// destination `lo`/`hi` (VCC, EXEC or an SGPR pair).
pub(crate) fn write_lane(
    c: &mut Ctx,
    o: usize,
    lo: StateReg,
    hi: StateReg,
    bit: Word,
) -> CResult<()> {
    let m = c.lane_mask(o, bit)?;
    c.set64(lo, hi, m)?;
    c.mark(lo, Spread::Lane);
    c.mark(hi, Spread::Lane);
    Ok(())
}
