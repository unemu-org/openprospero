// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Exports and interpolation, both through the host ABI.
//!
//! The recompiler does not decide where an `exp` goes or how a parameter is
//! interpolated: it hands the ABI the instruction's fields, the raw VGPR words and this
//! lane's EXEC bit ([`HostAbi::export`], [`HostAbi::interpolate`]). What the
//! interpreter records for an `exp` (all four source VGPRs, zero outside EXEC or
//! for NULL/zero-enable completions; the fields) is what the ABI receives.

use opgpu_gcn::decode::{Body, ExportTarget, Instruction};
use rspirv::spirv::Word;

use crate::abi::{ExportSite, Interp, InterpOp, StateReg};
use crate::regs::{abi, unimplemented, unsupported, CResult, Ctx};

/// `exp`.
pub(crate) fn exp(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    let Body::Exp {
        en,
        target,
        compr,
        done,
        vm,
        vsrc,
    } = i.body
    else {
        return Err(unsupported(o, i, "not an EXP body"));
    };
    let mut data = [0; 4];
    if en == 0 || target == ExportTarget::Null {
        // A mask-only completion has no VGPR dependencies, even when its
        // ignored source fields name registers outside the allocation.
        data.fill(c.s.u32c(0));
    } else {
        for (k, v) in vsrc.iter().enumerate() {
            data[k] = c.get(StateReg::Vgpr(*v))?;
        }
    }
    let live = c.live(o)?;
    let site = ExportSite {
        offset: o,
        index: c.exports,
        target,
        en,
        compr,
        done,
        vm,
    };
    c.exports += 1;
    c.abi
        .export(&mut c.s, &site, data, live)
        .map_err(abi(Some(o)))
}

/// `v_interp_p1_f32`, `v_interp_p2_f32`, `v_interp_mov_f32`. Lanes outside EXEC keep
/// their destination.
pub(crate) fn vintrp(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    let Body::Vintrp {
        vdst,
        vsrc,
        attr,
        chan,
    } = i.body
    else {
        return Err(unsupported(o, i, "not a VINTRP body"));
    };
    // Guide 10.3.2, table 10.1: "Attribute number: 0 to 32"; "VSRC must not be the same
    // register as VDST". P1 in-place is nevertheless emitted by AMD's compiler
    // (GPUOpen GDC 2019 RE ENGINE listing); sample S before writing D. Keep
    // P2's restriction until that form has an independent oracle.
    if attr > 32 {
        return Err(unsupported(o, i, "v_interp attribute above 32"));
    }
    if i.name() == "v_interp_p2_f32" && vsrc == vdst {
        return Err(unsupported(o, i, "v_interp with VSRC = VDST"));
    }
    let op = match i.name() {
        "v_interp_p1_f32" => InterpOp::P1,
        "v_interp_p2_f32" => InterpOp::P2,
        "v_interp_mov_f32" => {
            if vsrc > 2 {
                return Err(unsupported(o, i, "v_interp_mov selector 3"));
            }
            InterpOp::Mov(vsrc)
        }
        _ => return Err(unimplemented(o, i, "VINTRP opcode")),
    };
    let env = if matches!(op, InterpOp::Mov(_)) {
        crate::valu::fp::Env {
            m: crate::valu::fp::Mode::of(0),
            nan: c.launch.nan,
        }
    } else {
        crate::valu::base_env(c, o, i)?
    };
    let float = crate::float::FloatEnv::of(env, c.flow.mode.unwrap_or(0));
    let m0 = c.get(StateReg::M0)?;
    let s: Word = match op {
        InterpOp::Mov(_) => c.s.u32c(0),
        _ => c.get(StateReg::Vgpr(vsrc))?,
    };
    // P1 and MOV overwrite D under full EXEC. P2 alone consumes its old D.
    // Keep the ordinary undefined-source check whenever inactive lanes or VSKIP
    // can preserve the destination.
    let d = if c.proven_active() && !c.vskip_possible && !matches!(op, InterpOp::P2) {
        c.s.u32c(0)
    } else if matches!(op, InterpOp::P2) {
        c.get(StateReg::Vgpr(vdst))?
    } else {
        // P1 and MOV read D only as the value lanes outside EXEC keep.
        c.kept(StateReg::Vgpr(vdst))?
    };
    let live = c.live(o)?;
    let req = Interp {
        offset: o,
        op,
        attr,
        chan,
        m0,
        s,
        d,
        live,
        float,
    };
    let (r, bad) = c.abi.interpolate(&mut c.s, &req).map_err(abi(Some(o)))?;
    if let Some(bad) = bad {
        // Review 8d round 4, M1: as every other fault (the wave's mark, the stop).
        let u32 = c.s.t.bool;
        let bad = c.s.op2(rspirv::spirv::Op::LogicalAnd, u32, bad, live)?;
        c.fault_stop(crate::abi::Fault::Interp, o, bad)?;
        c.flow.lane_fault = true;
    }
    let u32 = c.s.t.u32;
    let v = c.s.select(u32, live, r, d)?;
    c.set(StateReg::Vgpr(vdst), v)
}
