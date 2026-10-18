// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Exports and interpolation, both through the host ABI.
//!
//! The recompiler does not decide where an `exp` goes or how a parameter is
//! interpolated: it hands the ABI the instruction's fields, the raw VGPR words and this
//! lane's EXEC bit ([`HostAbi::export`], [`HostAbi::interpolate`]). What the
//! interpreter records for an `exp` (all four source VGPRs, zero outside EXEC; the
//! fields) is what the ABI receives.

use opgpu_gcn::decode::{Body, Instruction};
use rspirv::spirv::Word;

use crate::abi::{ExportSite, Fault, Interp, InterpOp, StateReg};
use crate::regs::{abi, unimplemented, unsupported, CResult, Ctx};

/// Every vector instruction: MODE.VSKIP (bit 28) skips it on the hardware; that is not
/// modelled, so it is a runtime [`Fault::VectorSkip`].
pub(crate) fn vector(c: &mut Ctx, o: usize) -> CResult<()> {
    let mode = c.get(StateReg::Mode)?;
    let u32 = c.s.t.u32;
    let k = c.s.u32c(1 << 28);
    let b = c.s.and(u32, mode, k)?;
    let on = c.s.nz(b)?;
    c.abi
        .fault(&mut c.s, Fault::VectorSkip, o, on)
        .map_err(abi(Some(o)))
}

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
    vector(c, o)?;
    let mut data = [0; 4];
    for (k, v) in vsrc.iter().enumerate() {
        data[k] = c.get(StateReg::Vgpr(*v))?;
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
    // register as VDST" (v_interp_mov's VSRC is a selector). As `gcn::interp`.
    if attr > 32 {
        return Err(unsupported(o, i, "v_interp attribute above 32"));
    }
    if i.name() != "v_interp_mov_f32" && vsrc == vdst {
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
    vector(c, o)?;
    let m0 = c.get(StateReg::M0)?;
    let s: Word = match op {
        InterpOp::Mov(_) => c.s.u32c(0),
        _ => c.get(StateReg::Vgpr(vsrc))?,
    };
    let d = c.get(StateReg::Vgpr(vdst))?;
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
    };
    let r = c.abi.interpolate(&mut c.s, &req).map_err(abi(Some(o)))?;
    let u32 = c.s.t.u32;
    let v = c.s.select(u32, live, r, d)?;
    c.set(StateReg::Vgpr(vdst), v)
}
