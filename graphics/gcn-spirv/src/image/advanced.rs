// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Gather/explicit-gradient routes. The exact unit remains the fallback for
//! unpacked formats; host-decoded formats must have an expressible native route.
use super::*;
use rspirv::{
    dr::Operand,
    spirv::{Capability, ImageOperands},
};

fn refusal(o: usize, why: &'static str) -> crate::CompileError {
    crate::CompileError::Abi {
        offset: Some(o),
        error: crate::AbiError::Unsupported(why),
    }
}

/// The supplied vectors use the same footprint and integer log2 as quad LOD.
pub(super) fn gradient_lod(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    addr: &[Word],
    unnormalized: bool,
    go: Word,
) -> CResult<Word> {
    let t = c.s.t.u32;
    let axes = Operation::axes(r);
    let mut length = [c.s.u32c(0); 2];
    for (axis, sum) in length.iter_mut().enumerate() {
        for k in 0..axes {
            let f = finite(c, o, addr[op.prefix() + axis * axes + k], go)?;
            let mut d = c.s.op1(Op::Bitcast, t, f)?;
            if !unnormalized {
                let size = r.parameter(c, o, r.raw.len() + k)?;
                let scale = c.s.op1(Op::ConvertUToF, c.s.t.f32, size)?;
                let scale = c.s.op1(Op::Bitcast, t, scale)?;
                d = sampling::arithmetic(&mut c.s, d, scale, true)?;
            }
            let square = sampling::arithmetic(&mut c.s, d, d, true)?;
            *sum = sampling::arithmetic(&mut c.s, *sum, square, false)?;
        }
    }
    let rho = c.s.ext(t, crate::spv::glsl::U_MAX, &length)?;
    let lod = sampling::log_lod(&mut c.s, rho)?;
    Ok(c.s.op1(Op::Bitcast, c.s.t.f32, lod)?)
}

/// Native Grad requires a numeric hardware view and matching address modes.
/// Offsets are applied at each selected mip by the exact path: baking them into
/// normalized coordinates would shift by the wrong texel size at other mips.
pub(super) fn native_grad_reason(op: Operation, r: &Resource, s: &Sampler) -> Option<NativeReason> {
    let Ok(modes) = opgpu_gcn::interp::texture::Sampler::decode_native(s.words()) else {
        return Some(NativeReason::SamplerFeature);
    };
    let depth = op.compare
        && r.bits == 32
        && r.components == 1
        && r.desc.num_format() == 7
        && r.desc.dst_sel()[0] == 4
        && r.desc.last_level() == 0;
    if !(op.gradient || (op.clamp && !op.gather))
        || (op.compare && !depth)
        || op.offset
        || op.bias
        || r.shaped()
        || matches!(r.desc.num_format(), 2 | 3 | 4 | 5 | 6)
        || modes.xy[0] != modes.xy[1]
        || modes.clamp[..Operation::axes(r)]
            .iter()
            .any(|m| !matches!(m, 0 | 1 | 2 | 6))
        || (!depth && r.components < 4 && modes.clamp[..Operation::axes(r)].contains(&6))
        || modes.bias != 0.0
        || modes.lod[0] != 0.0
        || r.desc.min_lod() != 0
        || (modes.mip != 0 && modes.lod[1] < r.desc.last_level() as f32)
    {
        return Some(NativeReason::GradientFeature);
    }
    // Unpacked views retain the exact filter contract, including
    // DISABLE_LSB_CEIL's weight quantization and FP32 intermediate rounding.
    // This also applies to linear depth comparison (per-tap PCF weights).
    // Host-decoded formats keep their established hardware-only profile.
    if r.host.is_none() && modes.xy.contains(&1) {
        return Some(NativeReason::ExactFiltering);
    }
    None
}

pub(super) fn evaluate(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    sampler: &Sampler,
    image: Option<Word>,
    ri: usize,
    si: usize,
    addr: &[Word],
    xy: [Word; 2],
    quad: Option<Quad>,
    unorm: bool,
    go: Word,
) -> CResult<[Word; 4]> {
    if r.shaped() {
        return Err(refusal(
            o,
            "gather/gradient/clamp has no native route for this image shape",
        ));
    }
    if op.coarse {
        let q = quad.expect("coarse gradient quad");
        let partial = not(&mut c.s, q.complete)?;
        let bad = and(&mut c.s, go, partial)?;
        c.fault_stop(Fault::ImageQuad, o, bad)?;
    }
    let modes = opgpu_gcn::interp::texture::Sampler::decode_native(sampler.words())
        .expect("admitted sampler");
    let raw = c.abi.native_image_raw(o, ri, si);
    let hardware = c.abi.native_image_hardware(o, ri, si);
    let dref = c.abi.native_image_dref(o, ri, si);
    if op.gather && r.desc.rsrc_type() != 9 {
        return Err(refusal(
            o,
            "GFX7 gather requires a 2D, array or cube resource",
        ));
    }
    if let Some(image) = image {
        // A core SPIR-V gather always reads the base mip. Other levels retain
        // the exact unit, or refuse for BC rather than enabling an AMD extension.
        if op.gather
            && !raw
            && r.desc.last_level() == 0
            && !matches!(r.desc.num_format(), 4 | 5)
            && modes.clamp[..2].iter().all(|m| matches!(m, 0 | 1 | 2 | 6))
            && (dref || !(r.components < 4 && modes.clamp[..2].contains(&6)))
        {
            return gather(c, o, op, r, modes, image, addr, xy, unorm, go, dref);
        }
        if hardware && native_grad_reason(op, r, sampler).is_none() {
            return gradient(c, o, op, r, modes, image, addr, xy, quad, unorm, go, dref);
        }
    }
    if r.host.is_some() {
        return Err(refusal(
            o,
            "gather/gradient/clamp has no native route for this BC/packed format",
        ));
    }
    if opgpu_gcn::interp::texture::Sampler::anisotropy(sampler.words()).unwrap() != 0 {
        return Err(refusal(
            o,
            "gather/gradient/clamp anisotropy has no native route",
        ));
    }
    if let Some(image) = image.filter(|_| r.desc.last_level() == 0) {
        sampling::evaluate_native(
            c,
            o,
            op,
            r,
            Some(sampler),
            addr,
            xy,
            quad,
            unorm,
            go,
            native::FetchImage { handle: image, raw },
        )
    } else {
        sampling::evaluate(c, o, op, r, Some(sampler), addr, xy, quad, unorm, go)
    }
}

fn compare(c: &mut Ctx, func: u32, reference: Word, depth: Word) -> CResult<Word> {
    Ok(match func {
        0 => c.s.boolc(false),
        7 => c.s.boolc(true),
        f => c.s.cmp(
            [
                Op::FOrdLessThan,
                Op::FOrdEqual,
                Op::FOrdLessThanEqual,
                Op::FOrdGreaterThan,
                Op::FUnordNotEqual,
                Op::FOrdGreaterThanEqual,
            ][(f - 1) as usize],
            reference,
            depth,
        )?,
    })
}

fn gather(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    modes: opgpu_gcn::interp::texture::Sampler,
    image: Word,
    addr: &[Word],
    xy: [Word; 2],
    unorm: bool,
    go: Word,
    dref: bool,
) -> CResult<[Word; 4]> {
    c.s.shape.native_samples += 1;
    let f = c.s.t.f32;
    let t = c.s.t.u32;
    let mut uv = [fc(&mut c.s, 0.0); 2];
    for k in 0..2 {
        let size = r.parameter(c, o, r.raw.len() + k)?;
        let size = c.s.op1(Op::ConvertUToF, f, size)?;
        let mut v = finite(c, o, xy[k], go)?;
        if !(unorm || modes.unnormalized) {
            v = fop(&mut c.s, Op::FMul, v, size)?;
        }
        if op.offset {
            let shift = c.s.u32c((26 - 8 * k) as u32);
            let vbits = c.s.shl(t, addr[0], shift)?;
            let vbits = c.s.as_i32(vbits)?;
            let shift = c.s.u32c(26);
            let off = c.s.sar(c.s.t.i32, vbits, shift)?;
            let off = c.s.op1(Op::ConvertSToF, f, off)?;
            v = fop(&mut c.s, Op::FAdd, v, off)?;
        }
        let bits = c.s.op1(Op::Bitcast, t, v)?;
        let v = finite(c, o, bits, go)?;
        uv[k] = fop(&mut c.s, Op::FDiv, v, size)?;
    }
    // Even on a one-level resource, consume/validate all explicit inputs.
    if op.bias {
        finite(c, o, addr[usize::from(op.offset)], go)?;
    }
    if op.lod || op.clamp {
        finite(c, o, *addr.last().unwrap(), go)?;
    }
    let reference = if op.compare {
        Some(finite(c, o, addr[op.prefix() - 1], go)?)
    } else {
        None
    };
    let v2 = c.s.b.type_vector(f, 2);
    let coord = c.s.b.composite_construct(v2, None, uv)?;
    let v4 = c.s.b.type_vector(f, 4);
    let selected = r.desc.dst_sel()[op.component];
    let component = c.s.u32c(selected.saturating_sub(4));
    let head = c.s.label();
    let (then, merge) = (c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(go, then, merge, [])?;
    c.s.b.begin_block(Some(then))?;
    let got = if dref {
        c.s.b.image_dref_gather(
            v4,
            None,
            image,
            coord,
            reference.expect("comparison route"),
            None,
            [],
        )?
    } else {
        c.s.b
            .image_gather(v4, None, image, coord, component, None, [])?
    };
    let tail = c.s.label();
    c.s.b.branch(merge)?;
    c.s.b.begin_block(Some(merge))?;
    let empty = c.s.b.constant_null(v4);
    let got = c.s.b.phi(v4, None, [(got, tail), (empty, head)])?;
    let mut out = [c.s.u32c(0); 4];
    for (k, v) in out.iter_mut().enumerate() {
        let d = if !dref && selected < 4 {
            fc(&mut c.s, selected as f32)
        } else {
            c.s.b.composite_extract(f, None, got, [k as u32])?
        };
        *v = if let Some(reference) = reference.filter(|_| !dref) {
            let pass = compare(c, modes.compare, reference, d)?;
            let (one, zero) = (c.s.u32c(1f32.to_bits()), c.s.u32c(0));
            c.s.select(t, pass, one, zero)?
        } else {
            c.s.op1(Op::Bitcast, t, d)?
        };
    }
    Ok(out)
}

fn gradient(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    modes: opgpu_gcn::interp::texture::Sampler,
    image: Word,
    addr: &[Word],
    xy: [Word; 2],
    quad: Option<Quad>,
    unorm: bool,
    go: Word,
    dref: bool,
) -> CResult<[Word; 4]> {
    c.s.shape.native_samples += 1;
    let f = c.s.t.f32;
    let axes = Operation::axes(r);
    let mut uv = [fc(&mut c.s, 0.0); 2];
    let mut gradients = [uv; 2];
    let mut supplied = [[c.s.u32c(0); 2]; 2];
    if op.gradient {
        for (axis, grad) in supplied.iter_mut().enumerate() {
            for k in 0..axes {
                grad[k] = addr[op.prefix() + axis * axes + k];
            }
        }
    } else if let Some(q) = quad {
        let partial = not(&mut c.s, q.complete)?;
        let bad = and(&mut c.s, go, partial)?;
        c.fault_stop(Fault::ImageQuad, o, bad)?;
        let lane = c.lane(o)?;
        let (one, two) = (c.s.u32c(1), c.s.u32c(2));
        let row = c.s.and(c.s.t.u32, lane, two)?;
        let row = c.s.nz(row)?;
        let col = c.s.and(c.s.t.u32, lane, one)?;
        let col = c.s.nz(col)?;
        for k in 0..axes {
            let qv = q.xy[k];
            // Validate every member before subtracting shared gradient inputs.
            for v in qv {
                finite(c, o, v, go)?;
            }
            let x0 = c.s.select(c.s.t.u32, row, qv[2], qv[0])?;
            let x1 = c.s.select(c.s.t.u32, row, qv[3], qv[1])?;
            let y0 = c.s.select(c.s.t.u32, col, qv[1], qv[0])?;
            let y1 = c.s.select(c.s.t.u32, col, qv[3], qv[2])?;
            supplied[0][k] = sampling::sub(&mut c.s, x1, x0)?;
            supplied[1][k] = sampling::sub(&mut c.s, y1, y0)?;
        }
    }
    for k in 0..axes {
        let size = r.parameter(c, o, r.raw.len() + k)?;
        let size = c.s.op1(Op::ConvertUToF, f, size)?;
        uv[k] = finite(c, o, xy[k], go)?;
        let texel = if unorm || modes.unnormalized {
            uv[k]
        } else {
            fop(&mut c.s, Op::FMul, uv[k], size)?
        };
        let bits = c.s.op1(Op::Bitcast, c.s.t.u32, texel)?;
        finite(c, o, bits, go)?;
        if unorm || modes.unnormalized {
            uv[k] = fop(&mut c.s, Op::FDiv, uv[k], size)?;
        }
        for (axis, grad) in gradients.iter_mut().enumerate() {
            grad[k] = finite(c, o, supplied[axis][k], go)?;
            if unorm || modes.unnormalized {
                grad[k] = fop(&mut c.s, Op::FDiv, grad[k], size)?;
            }
            // A sampler with no mip filter always addresses mip zero.
            if modes.mip == 0 {
                grad[k] = fc(&mut c.s, 0.0);
            }
        }
    }
    let v2 = c.s.b.type_vector(f, 2);
    let coord = c.s.b.composite_construct(v2, None, uv)?;
    let dx = c.s.b.composite_construct(v2, None, gradients[0])?;
    let dy = c.s.b.composite_construct(v2, None, gradients[1])?;
    let mut operands = ImageOperands::GRAD;
    let mut args = vec![Operand::IdRef(dx), Operand::IdRef(dy)];
    if op.clamp {
        c.s.need(Capability::MinLod);
        operands |= ImageOperands::MIN_LOD;
        let min = finite(c, o, *addr.last().unwrap(), go)?;
        // Vulkan leaves sampling undefined when MinLod exceeds sampler.maxLod.
        // Mip-disabled samplers address only level zero, even on a larger view.
        let upper = if modes.mip == 0 {
            0.0
        } else {
            modes.lod[1].min(r.desc.last_level() as f32)
        };
        let (zero, upper) = (fc(&mut c.s, 0.0), fc(&mut c.s, upper));
        let min = c.s.ext(f, crate::spv::glsl::FCLAMP, &[min, zero, upper])?;
        args.push(Operand::IdRef(min));
    }
    let v4 = c.s.b.type_vector(f, 4);
    let result_type = if dref { f } else { v4 };
    let reference = if dref {
        Some(finite(c, o, addr[op.prefix() - 1], go)?)
    } else {
        None
    };
    let head = c.s.label();
    let (then, merge) = (c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(go, then, merge, [])?;
    c.s.b.begin_block(Some(then))?;
    let got = if let Some(reference) = reference {
        c.s.b
            .image_sample_dref_explicit_lod(f, None, image, coord, reference, operands, args)?
    } else {
        c.s.b
            .image_sample_explicit_lod(v4, None, image, coord, operands, args)?
    };
    let tail = c.s.label();
    c.s.b.branch(merge)?;
    c.s.b.begin_block(Some(merge))?;
    let empty = c.s.b.constant_null(result_type);
    let got = c.s.b.phi(result_type, None, [(got, tail), (empty, head)])?;
    let mut out = [c.s.u32c(0); 4];
    if dref {
        out[0] = c.s.op1(Op::Bitcast, c.s.t.u32, got)?;
        return Ok(out);
    }
    for (v, select) in out.iter_mut().zip(r.desc.dst_sel()) {
        let val = if select < 4 {
            fc(&mut c.s, select as f32)
        } else {
            c.s.b.composite_extract(f, None, got, [select - 4])?
        };
        *v = c.s.op1(Op::Bitcast, c.s.t.u32, val)?;
    }
    Ok(out)
}
