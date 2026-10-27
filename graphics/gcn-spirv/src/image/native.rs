// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! The deliberately bounded native-image profile (op-xe1.13). Selection is
//! per admitted T#/S#/instruction; all other combinations keep the software unit.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
/// Component type of the native sampled image.
pub enum SampleType {
    /// Normalized or floating-point.
    Float,
    /// Unsigned integer.
    Uint,
    /// Signed integer.
    Sint,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
/// Admitted unpacked format with a native Vulkan counterpart.
pub struct NativeFormat {
    /// Bits per component.
    pub bits: u32,
    /// Number of components.
    pub components: u32,
    /// GFX7 numeric conversion class.
    pub number: u32,
}
impl NativeFormat {
    /// SPIR-V sampled component type.
    pub fn sample_type(self) -> SampleType {
        // Read the original component bits through a UINT view, including
        // normalized/float formats. Conversion then uses the software unit's
        // exact quotient/half conversion rather than driver rounding.
        SampleType::Uint
    }
}

/// Select the native profile or return its named software-fallback reason.
pub fn native_format(
    i: &Instruction,
    r: &Resource,
    sampler: Option<&Sampler>,
) -> Result<NativeFormat, &'static str> {
    let op = Operation::parse(i.name()).ok_or("native_opcode")?;
    if !matches!(r.desc.rsrc_type(), 8 | 9) {
        return Err("native_image_type");
    }
    // Multi-level LOD and comparisons retain the exact software model until
    // their native differential gate establishes the accepted precision bound.
    if op.load || op.query || op.compare {
        return Err("native_load_query_compare");
    }
    if r.desc.last_level() != 0 {
        return Err("native_multilevel_lod");
    }
    let s = opgpu_gcn::interp::texture::Sampler::decode(sampler.ok_or("native_sampler")?.words())
        .map_err(|_| "native_sampler")?;
    let dimensions = if r.desc.rsrc_type() == 8 { 1 } else { 2 };
    if s.clamp[..dimensions]
        .iter()
        .any(|m| !matches!(m, 0 | 1 | 2 | 6))
    {
        return Err("native_address_mode");
    }
    if s.xy[0] != s.xy[1] {
        return Err("native_mixed_min_mag");
    }
    if matches!(r.desc.num_format(), 2 | 3 | 6) {
        return Err("native_number_format");
    }
    if matches!(r.desc.num_format(), 4 | 5) && (s.xy.contains(&1) || s.mip == 2) {
        return Err("native_integer_filter");
    }
    Ok(NativeFormat {
        bits: r.bits,
        components: r.components,
        number: r.desc.num_format(),
    })
}

pub(super) fn evaluate(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    sampler: &Sampler,
    image: Word,
    addr: &[Word],
    xy: [Word; 2],
    unorm: bool,
    go: Word,
) -> CResult<[Word; 4]> {
    let modes =
        opgpu_gcn::interp::texture::Sampler::decode(sampler.words()).expect("admitted sampler");
    let t = c.s.t.u32;
    let dimensions = if r.desc.rsrc_type() == 8 { 1 } else { 2 };
    let mut coords = [fc(&mut c.s, 0.0); 2];
    let mut size = [c.s.u32c(1); 2];
    for k in 0..dimensions {
        size[k] = r.parameter(c, o, r.raw.len() + k)?;
        let mut value = finite(c, o, xy[k], go)?;
        if !(unorm || modes.unnormalized) {
            let scale = c.s.op1(Op::ConvertUToF, c.s.t.f32, size[k])?;
            value = fop(&mut c.s, Op::FMul, value, scale)?;
        }
        // Guard both raw and texel-domain coordinates before address wrapping,
        // just as sampling::level_sample does, including the linear path.
        let bits = c.s.op1(Op::Bitcast, t, value)?;
        value = finite(c, o, bits, go)?;
        if op.offset {
            let sh = c.s.u32c((26 - 8 * k) as u32);
            let v = c.s.shl(t, addr[0], sh)?;
            let v = c.s.as_i32(v)?;
            let sh = c.s.u32c(26);
            let off = c.s.sar(c.s.t.i32, v, sh)?;
            let off = c.s.op1(Op::ConvertSToF, c.s.t.f32, off)?;
            value = fop(&mut c.s, Op::FAdd, value, off)?;
        }
        coords[k] = value;
    }
    // Single-level sampling still validates explicitly supplied LOD/bias.
    if op.bias {
        finite(c, o, addr[usize::from(op.offset)], go)?;
    }
    if op.lod {
        finite(c, o, *addr.last().unwrap(), go)?;
    }
    let image_ty = c.s.b.type_image(
        t,
        rspirv::spirv::Dim::Dim2D,
        0,
        0,
        0,
        1,
        rspirv::spirv::ImageFormat::Unknown,
        None,
    );
    let raw_image = c.s.b.image(image_ty, None, image)?;
    let v4 = c.s.b.type_vector(t, 4);
    let zero = c.s.u32c(0);
    let empty = c.s.b.constant_composite(v4, [zero; 4]);
    let head = c.s.label();
    let (then, merge) = (c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(go, then, merge, [])?;
    c.s.b.begin_block(Some(then))?;
    // One function per structural sampler/format profile, shared by all sites.
    // Only native texel reads differ from software: map_texel, weight, conversion
    // and lerp are the same routines, including border taps and zero weights.
    let name = format!(
        "native_texels_{}_{}_{}_{:?}_{}_{}_{}",
        r.bits,
        r.desc.num_format(),
        dimensions,
        &modes.clamp[..dimensions],
        modes.border,
        modes.xy[0],
        modes.disable_lsb_ceil
    );
    let args = [
        (image_ty, raw_image),
        (c.s.t.f32, coords[0]),
        (c.s.t.f32, coords[1]),
        (t, size[0]),
        (t, size[1]),
    ];
    let value = c.s.helper(&name, v4, &args, |s, p| {
        native_texels(s, p, r.bits, r.desc.num_format(), dimensions, modes)
    })?;
    let tail = c.s.label();
    c.s.b.branch(merge)?;
    c.s.b.begin_block(Some(merge))?;
    let value = c.s.b.phi(v4, None, [(value, tail), (empty, head)])?;
    let integer = matches!(r.desc.num_format(), 4 | 5);
    let one = c.s.u32c(if integer { 1 } else { 1f32.to_bits() });
    let mut out = [zero; 4];
    for (k, sel) in r.desc.dst_sel().into_iter().enumerate() {
        out[k] = match sel {
            0 => zero,
            1 => one,
            n => c.s.b.composite_extract(t, None, value, [n - 4])?,
        };
    }
    Ok(out)
}

fn native_texels(
    s: &mut Spv,
    p: &[Word],
    bits: u32,
    number: u32,
    dimensions: usize,
    modes: opgpu_gcn::interp::texture::Sampler,
) -> R<Word> {
    let t = s.t.u32;
    let linear = modes.xy[0] == 1;
    let mut base = [s.i32c(0); 2];
    let zero = s.u32c(0);
    let one = s.u32c(if matches!(number, 4 | 5) {
        1
    } else {
        1f32.to_bits()
    });
    let mut weights = [zero; 2];
    for k in 0..dimensions {
        let mut value = p[k + 1];
        if linear {
            let half = fc(s, 0.5);
            value = fop(s, Op::FSub, value, half)?;
        }
        let floor = s.ext(s.t.f32, crate::spv::glsl::FLOOR, &[value])?;
        base[k] = s.op1(Op::ConvertFToS, s.t.i32, floor)?;
        if linear {
            let frac = fop(s, Op::FSub, value, floor)?;
            weights[k] = sampling::weight(s, frac, modes.disable_lsb_ceil)?;
        }
    }
    let v4 = s.b.type_vector(t, 4);
    let v2 = s.b.type_vector(s.t.i32, 2);
    let empty = s.b.constant_composite(v4, [zero; 4]);
    let mut taps = [[zero; 4]; 4];
    for (tap, got) in taps
        .iter_mut()
        .enumerate()
        .take(if linear { 1 << dimensions } else { 1 })
    {
        let mut read = s.boolc(true);
        let mut coord = [0; 2];
        for k in 0..2 {
            let step = ((tap >> k) & 1) as u32;
            let unwanted = s.u32c(if step == 0 { 1f32.to_bits() } else { 0 });
            let active = s.cmp(Op::INotEqual, weights[k], unwanted)?;
            read = and(s, read, active)?;
            let step = s.i32c(step as i32);
            let x = s.add(s.t.i32, base[k], step)?;
            let mode = if k < dimensions { modes.clamp[k] } else { 2 };
            let (x, inside) = sampling::map_texel(s, x, p[3 + k], mode)?;
            coord[k] = s.as_i32(x)?;
            read = and(s, read, inside)?;
        }
        let coord = s.b.composite_construct(v2, None, coord)?;
        let head = s.label();
        let (then, merge) = (s.b.id(), s.b.id());
        s.b.selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
        s.b.branch_conditional(read, then, merge, [])?;
        s.b.begin_block(Some(then))?;
        let lod = s.u32c(0);
        let value = s.b.image_fetch(
            v4,
            None,
            p[0],
            coord,
            Some(rspirv::spirv::ImageOperands::LOD),
            [rspirv::dr::Operand::IdRef(lod)],
        )?;
        let tail = s.label();
        s.b.branch(merge)?;
        s.b.begin_block(Some(merge))?;
        let value = s.b.phi(v4, None, [(value, tail), (empty, head)])?;
        for (k, v) in got.iter_mut().enumerate() {
            let raw = s.b.composite_extract(t, None, value, [k as u32])?;
            let converted = mem::image_to_reg(s, raw, bits, number)?;
            let border = if modes.border == 2 || (modes.border == 1 && k == 3) {
                one
            } else {
                zero
            };
            *v = s.select(t, read, converted, border)?;
        }
    }
    let mut out = taps[0];
    if linear {
        for (k, v) in out.iter_mut().enumerate() {
            let a = sampling::lerp(s, taps[0][k], taps[1][k], weights[0])?;
            *v = if dimensions == 1 {
                a
            } else {
                let b = sampling::lerp(s, taps[2][k], taps[3][k], weights[0])?;
                sampling::lerp(s, a, b, weights[1])?
            };
        }
    }
    s.b.composite_construct(v4, None, out)
}
