// SPDX-License-Identifier: BSD-2-Clause
//! CI ISA 8.2.2/table 8.8 and 12.16: GET_RESINFO consumes one integer mip,
//! no S#, and returns integer width/height/depth/level count before DMASK.
//! No sampled view, texel address calculation or format conversion is involved.
use super::*;

pub(super) fn emit(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    let Body::Mimg {
        dmask,
        r128,
        tfe,
        lwe,
        srsrc,
        vaddr,
        vdata,
        ..
    } = i.body
    else {
        unreachable!()
    };
    if tfe || lwe || dmask == 0 {
        return Err(unsupported(o, i, "GET_RESINFO DMASK/TFE/LWE"));
    }
    let mut bindings = c.abi.images(o).map_err(abi(Some(o)))?;
    bindings.assign_parameters();
    if bindings.resources.is_empty() || bindings.resources.len() > 32 {
        return Err(unsupported(
            o,
            i,
            "GET_RESINFO descriptor catalogue (1..=32)",
        ));
    }
    // Keep view-relative array/cube/volume and BASE_LEVEL rules outside this
    // initial admission. Plain 1D/2D has no slice or face interpretation.
    if bindings.resources.iter().any(Resource::shaped) {
        return Err(unsupported(
            o,
            i,
            "GET_RESINFO requires a base-zero 1D/2D T#",
        ));
    }
    let mut res = Vec::new();
    for k in 0..if r128 { 4 } else { 8 } {
        res.push(c.get(StateReg::Sgpr(register(srsrc, k, o, i)?))?);
    }
    // Snapshot the sole source before writing any packed/aliased destination.
    let mip = c.get(StateReg::Vgpr(vaddr))?;
    for k in 0..dmask.count_ones() as usize {
        c.check(StateReg::Vgpr(register(vdata, k, o, i)?))?;
    }
    let live = c.live(o)?;
    let t = c.s.t.u32;
    let zero = c.s.u32c(0);
    let one = c.s.u32c(1);
    // A nonmatching descriptor may carry any mip bits. Never emit an undefined
    // SPIR-V shift, even when that candidate is inactive.
    let limit = c.s.u32c(31);
    let shift = c.s.ext(t, crate::spv::glsl::U_MIN, &[mip, limit])?;
    let mut found = c.s.boolc(false);
    let mut result = [zero; 4];
    for r in &bindings.resources {
        if r.raw.len() != res.len() {
            continue;
        }
        let expected = (0..r.raw.len())
            .map(|k| r.parameter(c, o, k))
            .collect::<CResult<Vec<_>>>()?;
        let matched = matches(&mut c.s, &res, &expected)?;
        found = or(&mut c.s, found, matched)?;
        let go = and(&mut c.s, live, matched)?;
        let last = c.s.u32c(r.desc.last_level());
        // The published CI description does not specify out-of-chain sizes.
        // Refuse them explicitly rather than inventing a driver-dependent size.
        if dmask & 7 != 0 {
            let bad_mip = c.s.cmp(Op::UGreaterThan, mip, last)?;
            let bad = and(&mut c.s, go, bad_mip)?;
            c.fault_stop(Fault::ImageCoordinate, o, bad)?;
        }
        let mut got = [zero; 4];
        for (k, value) in
            got.iter_mut()
                .enumerate()
                .take(if r.desc.rsrc_type() == 8 { 1 } else { 2 })
        {
            let extent = r.parameter(c, o, r.raw.len() + k)?;
            let size = c.s.shr(t, extent, shift)?;
            *value = c.s.ext(t, crate::spv::glsl::U_MAX, &[size, one])?;
        }
        got[3] = c.s.add(t, last, one)?;
        for k in 0..4 {
            result[k] = c.s.select(t, matched, got[k], result[k])?;
        }
    }
    let missing = not(&mut c.s, found)?;
    let bad = and(&mut c.s, live, missing)?;
    c.fault_stop(Fault::ImageDescriptor, o, bad)?;
    for (dst, k) in (0..4).filter(|k| dmask >> k & 1 != 0).enumerate() {
        let reg = StateReg::Vgpr(register(vdata, dst, o, i)?);
        let value = if c.proven_active() && !c.vskip_possible {
            result[k]
        } else {
            let old = c.get(reg)?;
            c.s.select(t, live, result[k], old)?
        };
        c.set(reg, value)?;
    }
    c.flow.lane_fault = true;
    Ok(())
}
