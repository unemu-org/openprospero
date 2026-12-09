// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! The deliberately bounded native-image profile (op-xe1.13). Selection is
//! per admitted T#/S#/instruction. Other combinations use the software unit
//! when implemented; anisotropy requires this native profile or a named refusal.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
/// Component type of the native sampled image.
pub enum SampleType {
    /// Hardware sampling from a normalized or floating-point image.
    NativeFloat,
    /// Over-budget normalized image; hardware filtering may differ by 1 LSB/channel.
    CompactNativeFloat,
    /// Hardware point sampling from unsigned integer storage.
    NativeUint,
    /// Hardware point sampling from signed integer storage.
    NativeSint,
    /// Normalized or floating-point.
    Float,
    /// Exactly converted finite values bounded away from FP32 under/overflow.
    FloatBounded,
    /// Compact unsigned guest bits; perform exact GCN conversion after fetch.
    Raw,
    /// Unsigned integer.
    Uint,
    /// Signed integer.
    Sint,
    /// D32_SFLOAT view paired with the GCN comparison function.
    NativeDepth,
}

#[derive(Clone, Copy)]
pub(super) struct FetchImage {
    pub handle: Word,
    pub raw: bool,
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
    /// Scalar type for the converted hybrid fallback. Hardware views use the
    /// separate Native* variants chosen alongside their Vulkan image format.
    pub fn sample_type(self) -> SampleType {
        // Float images contain the CPU unit's exact converted values, never
        // the driver's UNORM/SNORM quotient. Integers keep their raw UINT view.
        if matches!(self.number, 4 | 5) {
            SampleType::Uint
        } else {
            SampleType::Float
        }
    }
}

/// Select the native profile or return its named software-fallback reason.
pub fn native_format(
    i: &Instruction,
    r: &Resource,
    sampler: Option<&Sampler>,
) -> Result<NativeFormat, &'static str> {
    native_format_reason(i, r, sampler).map_err(NativeReason::label)
}

/// Typed native-image admission; native filtering and exact hybrid fetching
/// have separate contracts. A host view contains only mip zero, except for an
/// anisotropic sample of a mip chain, whose view holds the chain levels the
/// Vulkan sampler may select (`host_sampler_levels`).
pub fn native_format_reason(
    i: &Instruction,
    r: &Resource,
    sampler: Option<&Sampler>,
) -> Result<NativeFormat, NativeReason> {
    use NativeReason as N;
    if r.shaped() {
        // Arrays, cubes, volumes and BASE_LEVEL views (any format) have one
        // route, the hardware sample of shaped.rs; the runtime plans it separately.
        shaped::route_reason(i, r, sampler)?;
        return Ok(NativeFormat {
            bits: r.bits,
            components: r.components,
            number: r.desc.num_format(),
        });
    }
    if r.host.is_some() {
        // Host-decoded formats have one route; the runtime plans it separately.
        host::route_reason(i, r, sampler)?;
        return Ok(NativeFormat {
            bits: r.bits,
            components: r.components,
            number: r.desc.num_format(),
        });
    }
    let op = Operation::parse(i.name()).ok_or(N::Opcode)?;
    if !matches!(r.desc.rsrc_type(), 8 | 9) {
        return Err(N::ImageType);
    }
    if op.query {
        return Err(N::Query);
    }
    // Load without a supplied mip always addresses zero. Sample LZ/mip-disabled
    // forms also select zero, even when the guest descriptor has more levels.
    if op.load {
        if op.lod && r.desc.last_level() != 0 {
            return Err(N::Multilevel);
        }
    } else {
        let sampler = sampler.ok_or(N::SamplerFeature)?;
        let s = opgpu_gcn::interp::texture::Sampler::decode_native(sampler.words())
            .map_err(|_| N::SamplerFeature)?;
        let aniso = opgpu_gcn::interp::texture::Sampler::anisotropy(sampler.words())
            .map_err(|_| N::SamplerFeature)?;
        // Isotropic sampling of a mip chain keeps GCN's level selection in the
        // shader, which needs the levels in the host view: refuse unless the
        // form can only address level zero.
        if r.desc.last_level() != 0 && aniso == 0 && !(op.zero || s.mip == 0) {
            return Err(N::Multilevel);
        }
        if aniso != 0 {
            // The hardware-anisotropy quality profile. A mip chain is admitted
            // under the same rule as the host-format route (host.rs
            // `route_reason`): the Vulkan sampler states the LOD range, so no
            // bias, no lower clamp, and an upper clamp at or above the last
            // level. The runtime then binds the whole chain (S35 ln25,
            // docs/research/s35-aniso-route.md).
            if matches!(i.body, Body::Mimg { unorm: true, .. })
                || r.desc.rsrc_type() != 9
                || matches!(r.desc.num_format(), 4 | 5)
                || op.advanced()
                || op.compare
                || op.bias
                || op.lod
                || op.zero
                || op.offset
                || s.bias != 0.0
                || s.lod[0] != 0.0
                || r.desc.min_lod() != 0
                || (s.mip != 0 && s.lod[1] < r.desc.last_level() as f32)
            {
                return Err(N::Anisotropy);
            }
            let dimensions = if r.desc.rsrc_type() == 8 { 1 } else { 2 };
            if s.clamp[..dimensions]
                .iter()
                .any(|m| !matches!(m, 0 | 1 | 2 | 6))
            {
                return Err(N::AddressMode);
            }
            if matches!(r.desc.num_format(), 2 | 3 | 6) {
                return Err(N::NumberFormat);
            }
        }
        // This is also a software refusal, not permission to invent integer
        // filtering/comparison semantics by selecting a native sampler.
        if matches!(r.desc.num_format(), 4 | 5) && (s.xy.contains(&1) || s.mip == 2 || op.compare) {
            return Err(N::IntegerFiltering);
        }
    }
    Ok(NativeFormat {
        bits: r.bits,
        components: r.components,
        number: r.desc.num_format(),
    })
}

/// Why an admitted image still needs shader sampling. Runtime format selection
/// and translator emission share this decision; image compactness is unrelated
/// to whether filtering is performed by the hardware sampler.
pub fn hardware_sampling_reason(
    i: &Instruction,
    r: &Resource,
    sampler: Option<&Sampler>,
) -> Option<NativeReason> {
    if let Err(reason) = native_format_reason(i, r, sampler) {
        return Some(reason);
    }
    if r.host.is_some() || r.shaped() {
        return None;
    }
    let op = Operation::parse(i.name()).expect("admitted operation");
    if op.load {
        return Some(NativeReason::Load);
    }
    let sampler = sampler.expect("admitted sampler");
    let modes = opgpu_gcn::interp::texture::Sampler::decode_native(sampler.words()).unwrap();
    // Missing-component defaults from a compact R/RG hardware view must not
    // override transparent/opaque/white border taps. The common GCN sampler
    // applies defaults first, then the border, before swizzle and filtering.
    let dimensions = if r.desc.rsrc_type() == 8 { 1 } else { 2 };
    if r.components < 4 && modes.clamp[..dimensions].contains(&6) {
        return Some(NativeReason::ExactFiltering);
    }
    if opgpu_gcn::interp::texture::Sampler::anisotropy(sampler.words()).unwrap() != 0 {
        return None;
    }
    exact_fetch_reason(op, r, modes).or_else(|| {
        // Signed-zero endpoints and FP32 intermediate rounding are part of the
        // exact float filter contract. Vulkan interpolation cannot express it.
        (r.desc.num_format() == 7 && modes.xy.contains(&1)).then_some(NativeReason::ExactFiltering)
    })
}

/// Features requiring the common exact sampler rather than the bounded fast
/// hybrid gather. Hardware addressing is never used for these routes.
pub(super) fn exact_fetch_reason(
    op: Operation,
    r: &Resource,
    modes: opgpu_gcn::interp::texture::Sampler,
) -> Option<NativeReason> {
    if op.load {
        return Some(NativeReason::Load);
    }
    if op.compare {
        return Some(NativeReason::Comparison);
    }
    let dimensions = if r.desc.rsrc_type() == 8 { 1 } else { 2 };
    if modes.clamp[..dimensions]
        .iter()
        .any(|m| !matches!(m, 0 | 1 | 2 | 6))
    {
        return Some(NativeReason::AddressMode);
    }
    if modes.xy[0] != modes.xy[1] {
        return Some(NativeReason::MixedMinMag);
    }
    if matches!(r.desc.num_format(), 2 | 3 | 6) {
        return Some(NativeReason::NumberFormat);
    }
    None
}

pub(super) fn evaluate(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    sampler: &Sampler,
    image: Word,
    bounded: bool,
    raw: bool,
    hardware: bool,
    route_reason: Option<NativeReason>,
    addr: &[Word],
    xy: [Word; 2],
    quad: Option<Quad>,
    unorm: bool,
    go: Word,
) -> CResult<[Word; 4]> {
    if op.query {
        // A supplied view must not turn a size-only LOD query into a sample.
        return sampling::evaluate(c, o, op, r, Some(sampler), addr, xy, quad, unorm, go);
    }
    if r.host.is_some() {
        if !hardware {
            return Err(crate::CompileError::Abi {
                offset: Some(o),
                error: crate::AbiError::Unsupported(
                    "host-decoded image (BCn/2_10_10_10) without its hardware route",
                ),
            });
        }
        return host::sample(c, o, op, r, sampler, image, addr, xy, quad, unorm, go);
    }
    let modes = opgpu_gcn::interp::texture::Sampler::decode_native(sampler.words())
        .expect("admitted sampler");
    if opgpu_gcn::interp::texture::Sampler::anisotropy(sampler.words()).expect("admitted sampler")
        != 0
    {
        c.s.shape.native_samples += 1;
        return anisotropic(
            c,
            o,
            r,
            image,
            xy,
            quad.expect("anisotropy derivatives"),
            go,
        );
    }
    if hardware {
        c.s.shape.native_samples += 1;
        return hardware_sample(c, o, op, r, modes, image, addr, xy, unorm, go);
    }
    // Border replacement must follow missing-component defaults for every tap.
    // Use the same explicit border selection as software, including float views.
    if let Some(reason) = exact_fetch_reason(op, r, modes).or(modes.clamp[..2]
        .contains(&6)
        .then_some(NativeReason::ExactFiltering))
    {
        c.s.shape
            .hybrid_reasons
            .record(route_reason.unwrap_or(reason));
        return sampling::evaluate_native(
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
            FetchImage { handle: image, raw },
        );
    }
    c.s.shape.hybrid_samples += 1;
    c.s.shape
        .hybrid_reasons
        .record(route_reason.unwrap_or(NativeReason::ExactFiltering));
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
    let scalar = if raw || matches!(r.desc.num_format(), 4 | 5) {
        t
    } else {
        c.s.t.f32
    };
    let image_ty = c.s.b.type_image(
        scalar,
        rspirv::spirv::Dim::Dim2D,
        0,
        0,
        0,
        1,
        rspirv::spirv::ImageFormat::Unknown,
        None,
    );
    let sampled_ty = c.s.b.type_sampled_image(image_ty);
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
        "native_texels_{}_{}_{}_{}_{:?}_{}_{}_{}_{}_{}",
        r.bits,
        r.components,
        r.desc.num_format(),
        dimensions,
        &modes.clamp[..dimensions],
        modes.border,
        modes.xy[0],
        modes.disable_lsb_ceil,
        bounded,
        raw
    );
    let args = [
        (sampled_ty, image),
        (c.s.t.f32, coords[0]),
        (c.s.t.f32, coords[1]),
        (t, size[0]),
        (t, size[1]),
    ];
    let value = c.s.helper(&name, v4, &args, |s, p| {
        native_texels(
            s,
            p,
            r.bits,
            r.components,
            r.desc.num_format(),
            dimensions,
            modes,
            bounded,
            raw,
        )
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

#[allow(clippy::too_many_arguments)]
fn hardware_sample(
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
) -> CResult<[Word; 4]> {
    let dimensions = if r.desc.rsrc_type() == 8 { 1 } else { 2 };
    let t = c.s.t.u32;
    let mut uv = [fc(&mut c.s, 0.5); 2];
    for k in 0..dimensions {
        let size = r.parameter(c, o, r.raw.len() + k)?;
        let size = c.s.op1(Op::ConvertUToF, c.s.t.f32, size)?;
        let mut value = finite(c, o, xy[k], go)?;
        if !(unorm || modes.unnormalized) {
            value = fop(&mut c.s, Op::FMul, value, size)?;
        }
        let bits = c.s.op1(Op::Bitcast, t, value)?;
        value = finite(c, o, bits, go)?;
        if op.offset {
            let shift = c.s.u32c((26 - 8 * k) as u32);
            let offset = c.s.shl(t, addr[0], shift)?;
            let offset = c.s.as_i32(offset)?;
            let shift = c.s.u32c(26);
            let offset = c.s.sar(c.s.t.i32, offset, shift)?;
            let offset = c.s.op1(Op::ConvertSToF, c.s.t.f32, offset)?;
            value = fop(&mut c.s, Op::FAdd, value, offset)?;
        }
        if modes.xy[0] == 1 {
            // Match GCN's quantized weight before handing interpolation to the
            // texture unit. The image and sampler still perform the texel
            // reads, numeric conversion, addressing and bilinear filtering.
            let half = fc(&mut c.s, 0.5);
            let at = fop(&mut c.s, Op::FSub, value, half)?;
            let floor = c.s.ext(c.s.t.f32, crate::spv::glsl::FLOOR, &[at])?;
            let frac = fop(&mut c.s, Op::FSub, at, floor)?;
            let weight = sampling::weight(&mut c.s, frac, modes.disable_lsb_ceil)?;
            let weight = c.s.op1(Op::Bitcast, c.s.t.f32, weight)?;
            value = fop(&mut c.s, Op::FAdd, floor, half)?;
            value = fop(&mut c.s, Op::FAdd, value, weight)?;
        }
        uv[k] = fop(&mut c.s, Op::FDiv, value, size)?;
    }
    if op.bias {
        finite(c, o, addr[usize::from(op.offset)], go)?;
    }
    if op.lod {
        finite(c, o, *addr.last().unwrap(), go)?;
    }
    let integer = matches!(r.desc.num_format(), 4 | 5);
    let scalar = match r.desc.num_format() {
        4 => t,
        5 => c.s.t.i32,
        _ => c.s.t.f32,
    };
    let v4 = c.s.b.type_vector(scalar, 4);
    let v2 = c.s.b.type_vector(c.s.t.f32, 2);
    let coords = c.s.b.composite_construct(v2, None, uv)?;
    let empty = c.s.b.constant_null(v4);
    let head = c.s.label();
    let (then, merge) = (c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(go, then, merge, [])?;
    c.s.b.begin_block(Some(then))?;
    let lod = fc(&mut c.s, 0.);
    let value = c.s.b.image_sample_explicit_lod(
        v4,
        None,
        image,
        coords,
        rspirv::spirv::ImageOperands::LOD,
        [rspirv::dr::Operand::IdRef(lod)],
    )?;
    let tail = c.s.label();
    c.s.b.branch(merge)?;
    c.s.b.begin_block(Some(merge))?;
    let value = c.s.b.phi(v4, None, [(value, tail), (empty, head)])?;
    let zero = c.s.u32c(0);
    let one = c.s.u32c(if integer { 1 } else { 1f32.to_bits() });
    let mut out = [zero; 4];
    for (k, sel) in r.desc.dst_sel().into_iter().enumerate() {
        out[k] = match sel {
            0 => zero,
            1 => one,
            n => {
                let component = c.s.b.composite_extract(scalar, None, value, [n - 4])?;
                if scalar == t {
                    component
                } else {
                    c.s.op1(Op::Bitcast, t, component)?
                }
            }
        };
    }
    Ok(out)
}

// READ: Vulkan Image Operands Grad carries the pre-divergence fine-quad
// footprint to samplerAnisotropy. No implicit derivatives run inside a guest
// descriptor/EXEC branch. ASSUMED: Vulkan's implementation-dependent tap kernel
// is an acceptable native quality profile, not a bit-exact GFX7 filter oracle.
// https://registry.khronos.org/vulkan/specs/latest/html/vkspec.html#textures-anisotropic-filtering
pub(super) fn anisotropic(
    c: &mut Ctx,
    o: usize,
    r: &Resource,
    image: Word,
    xy: [Word; 2],
    quad: Quad,
    go: Word,
) -> CResult<[Word; 4]> {
    let missing = not(&mut c.s, quad.complete)?;
    let bad = and(&mut c.s, go, missing)?;
    c.fault_stop(Fault::ImageQuad, o, bad)?;
    let lane = c.lane(o)?;
    let one = c.s.u32c(1);
    let two = c.s.u32c(2);
    let row = c.s.and(c.s.t.u32, lane, two)?;
    let row = c.s.nz(row)?;
    let col = c.s.and(c.s.t.u32, lane, one)?;
    let col = c.s.nz(col)?;
    let mut coordinates = [0; 2];
    let mut dx = [0; 2];
    let mut dy = [0; 2];
    for k in 0..2 {
        coordinates[k] = finite(c, o, xy[k], go)?;
        let extent = r.parameter(c, o, r.raw.len() + k)?;
        let extent = c.s.op1(Op::ConvertUToF, c.s.t.f32, extent)?;
        let texel = fop(&mut c.s, Op::FMul, coordinates[k], extent)?;
        let texel = c.s.op1(Op::Bitcast, c.s.t.u32, texel)?;
        finite(c, o, texel, go)?;
        let mut values = [0; 4];
        for (value, bits) in values.iter_mut().zip(quad.xy[k]) {
            *value = finite(c, o, bits, go)?;
        }
        let x0 = c.s.select(c.s.t.f32, row, values[2], values[0])?;
        let x1 = c.s.select(c.s.t.f32, row, values[3], values[1])?;
        let y0 = c.s.select(c.s.t.f32, col, values[1], values[0])?;
        let y1 = c.s.select(c.s.t.f32, col, values[3], values[2])?;
        dx[k] = fop(&mut c.s, Op::FSub, x1, x0)?;
        dy[k] = fop(&mut c.s, Op::FSub, y1, y0)?;
    }
    let v2 = c.s.b.type_vector(c.s.t.f32, 2);
    let coord = c.s.b.composite_construct(v2, None, coordinates)?;
    let dx = c.s.b.composite_construct(v2, None, dx)?;
    let dy = c.s.b.composite_construct(v2, None, dy)?;
    let v4 = c.s.b.type_vector(c.s.t.f32, 4);
    let value = c.s.b.image_sample_explicit_lod(
        v4,
        None,
        image,
        coord,
        rspirv::spirv::ImageOperands::GRAD,
        [
            rspirv::dr::Operand::IdRef(dx),
            rspirv::dr::Operand::IdRef(dy),
        ],
    )?;
    let zero = c.s.u32c(0);
    let one = c.s.u32c(1f32.to_bits());
    let mut out = [zero; 4];
    for (k, selector) in r.desc.dst_sel().into_iter().enumerate() {
        out[k] = match selector {
            0 => zero,
            1 => one,
            n => {
                let value = c.s.b.composite_extract(c.s.t.f32, None, value, [n - 4])?;
                c.s.op1(Op::Bitcast, c.s.t.u32, value)?
            }
        };
    }
    Ok(out)
}

/// Exact pre-swizzle level-zero texel access for the common sampler. Address,
/// tap activity, border, comparison and filtering remain in sampling.rs.
pub(super) fn fetch(
    c: &mut Ctx,
    r: &Resource,
    image: FetchImage,
    xy: [Word; 2],
    read: Word,
) -> CResult<[Word; 4]> {
    let s = &mut c.s;
    let t = s.t.u32;
    let integer = matches!(r.desc.num_format(), 4 | 5);
    let scalar = if integer || image.raw { t } else { s.t.f32 };
    let ty = s.b.type_image(
        scalar,
        rspirv::spirv::Dim::Dim2D,
        0,
        0,
        0,
        1,
        rspirv::spirv::ImageFormat::Unknown,
        None,
    );
    let v4 = s.b.type_vector(scalar, 4);
    let zero = s.u32c(0);
    let empty = s.b.constant_null(v4);
    let head = s.label();
    let (then, merge) = (s.b.id(), s.b.id());
    s.b.selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    s.b.branch_conditional(read, then, merge, [])?;
    s.b.begin_block(Some(then))?;
    let raw_image = s.b.image(ty, None, image.handle)?;
    let v2 = s.b.type_vector(t, 2);
    let coords = s.b.composite_construct(v2, None, xy)?;
    let value = s.b.image_fetch(
        v4,
        None,
        raw_image,
        coords,
        Some(rspirv::spirv::ImageOperands::LOD),
        [rspirv::dr::Operand::IdRef(zero)],
    )?;
    let tail = s.label();
    s.b.branch(merge)?;
    s.b.begin_block(Some(merge))?;
    let value = s.b.phi(v4, None, [(value, tail), (empty, head)])?;
    let one = s.u32c(if integer { 1 } else { 1f32.to_bits() });
    let mut out = [zero, zero, zero, one];
    // Vulkan supplies numeric alpha=1 for missing components; a raw UNORM
    // alpha=1 would convert to 1/255. Keep GCN's default channels explicitly.
    for (k, v) in out.iter_mut().enumerate().take(r.components as usize) {
        let raw = s.b.composite_extract(scalar, None, value, [k as u32])?;
        *v = if integer || image.raw {
            mem::image_to_reg(s, raw, r.bits, r.desc.num_format())?
        } else {
            s.op1(Op::Bitcast, t, raw)?
        };
    }
    Ok(out)
}

fn native_texels(
    s: &mut Spv,
    p: &[Word],
    bits: u32,
    components: u32,
    number: u32,
    dimensions: usize,
    modes: opgpu_gcn::interp::texture::Sampler,
    bounded: bool,
    raw: bool,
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
    let mut taps = [[zero; 4]; 4];
    let integer = matches!(number, 4 | 5);
    let scalar = if integer || raw { t } else { s.t.f32 };
    let fetch_v4 = s.b.type_vector(scalar, 4);
    let scalar_zero = if integer || raw { zero } else { fc(s, 0.) };
    let fetch_empty = s.b.constant_composite(fetch_v4, [scalar_zero; 4]);
    if linear && dimensions == 2 {
        // Gather uses hardware addressing once per footprint/component. Sample
        // at the integer texel boundary, safely half a texel from the gather
        // footprint's decision boundary even for NPOT sizes. GFX7's quantized
        // weights below remain independent of the hardware interpolation unit.
        let mut uv = [0; 2];
        for k in 0..2 {
            let one = s.i32c(1);
            let next = s.add(s.t.i32, base[k], one)?;
            let next = s.op1(Op::ConvertSToF, s.t.f32, next)?;
            let size = s.op1(Op::ConvertUToF, s.t.f32, p[3 + k])?;
            uv[k] = fop(s, Op::FDiv, next, size)?;
        }
        let vf2 = s.b.type_vector(s.t.f32, 2);
        let uv = s.b.composite_construct(vf2, None, uv)?;
        for k in 0..4 {
            if k >= components as usize && !modes.clamp[..dimensions].contains(&6) {
                for tap in &mut taps {
                    tap[k] = if k == 3 { one } else { zero };
                }
                continue;
            }
            let component = s.u32c(k as u32);
            let gathered =
                s.b.image_gather(fetch_v4, None, p[0], uv, component, None, [])?;
            for (tap, index) in [3, 2, 0, 1].into_iter().enumerate() {
                let v = s.b.composite_extract(scalar, None, gathered, [index])?;
                taps[tap][k] = if integer || raw {
                    mem::image_to_reg(s, v, bits, number)?
                } else {
                    s.op1(Op::Bitcast, t, v)?
                };
            }
        }
    } else {
        let image_ty = s.b.type_image(
            scalar,
            rspirv::spirv::Dim::Dim2D,
            0,
            0,
            0,
            1,
            rspirv::spirv::ImageFormat::Unknown,
            None,
        );
        let raw_image = s.b.image(image_ty, None, p[0])?;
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
                fetch_v4,
                None,
                raw_image,
                coord,
                Some(rspirv::spirv::ImageOperands::LOD),
                [rspirv::dr::Operand::IdRef(lod)],
            )?;
            let tail = s.label();
            s.b.branch(merge)?;
            s.b.begin_block(Some(merge))?;
            let value =
                s.b.phi(fetch_v4, None, [(value, tail), (fetch_empty, head)])?;
            for (k, v) in got.iter_mut().enumerate() {
                let component = s.b.composite_extract(scalar, None, value, [k as u32])?;
                let converted = if k >= components as usize {
                    if k == 3 {
                        one
                    } else {
                        zero
                    }
                } else if integer || raw {
                    mem::image_to_reg(s, component, bits, number)?
                } else {
                    s.op1(Op::Bitcast, t, component)?
                };
                let border = if modes.border == 2 || (modes.border == 1 && k == 3) {
                    one
                } else {
                    zero
                };
                *v = s.select(t, read, converted, border)?;
            }
        }
    }
    if linear
        && dimensions == 2
        && bounded
        && bits == 8
        && components == 4
        && number == 0
        && modes.clamp[..2] == [2, 2]
    {
        // RGBA8 UNORM snapshots contain the software unit's exact nonnegative
        // conversions. Quantized weights are multiples of 1/256. All nonzero
        // intermediates stay normal and zero is always +0; endpoint arithmetic
        // already returns the endpoint exactly. No signed-zero/NaN/FTZ dispatch
        // or per-component endpoint selects are needed for this profile.
        return positive_bilinear4(s, taps, weights);
    }
    let mut out = taps[0];
    if linear {
        for (k, v) in out.iter_mut().enumerate() {
            let a = native_lerp(s, taps[0][k], taps[1][k], weights[0], bounded)?;
            *v = if dimensions == 1 {
                a
            } else {
                let b = native_lerp(s, taps[2][k], taps[3][k], weights[0], bounded)?;
                native_lerp(s, a, b, weights[1], bounded)?
            };
        }
    }
    s.b.composite_construct(v4, None, out)
}

fn positive_bilinear4(s: &mut Spv, taps: [[Word; 4]; 4], weights: [Word; 2]) -> R<Word> {
    let u4 = s.b.type_vector(s.t.u32, 4);
    let f4 = s.b.type_vector(s.t.f32, 4);
    let mut values = [0; 4];
    for (out, tap) in values.iter_mut().zip(taps) {
        let bits = s.b.composite_construct(u4, None, tap)?;
        *out = s.op1(Op::Bitcast, f4, bits)?;
    }
    let mut w = [0; 2];
    let mut inv = [0; 2];
    for k in 0..2 {
        let weight = s.op1(Op::Bitcast, s.t.f32, weights[k])?;
        let one = fc(s, 1.);
        let inverse = fop(s, Op::FSub, one, weight)?;
        w[k] = s.b.composite_construct(f4, None, [weight; 4])?;
        inv[k] = s.b.composite_construct(f4, None, [inverse; 4])?;
    }
    fn lerp(s: &mut Spv, ty: Word, a: Word, b: Word, w: Word, inv: Word) -> R<Word> {
        let x = s.op2(Op::FMul, ty, a, inv)?;
        s.b.decorate(x, rspirv::spirv::Decoration::NoContraction, []);
        let y = s.op2(Op::FMul, ty, b, w)?;
        s.b.decorate(y, rspirv::spirv::Decoration::NoContraction, []);
        let v = s.op2(Op::FAdd, ty, x, y)?;
        s.b.decorate(v, rspirv::spirv::Decoration::NoContraction, []);
        Ok(v)
    }
    let a = lerp(s, f4, values[0], values[1], w[0], inv[0])?;
    let b = lerp(s, f4, values[2], values[3], w[0], inv[0])?;
    let value = lerp(s, f4, a, b, w[1], inv[1])?;
    s.op1(Op::Bitcast, u4, value)
}

// Admitted bounded samples are zero or within [2^-30,2^30] in magnitude.
// Two interpolation axes with 8-bit weights and FP32 significands cannot
// approach FP32 underflow or overflow, even after cancellation. RTE operations without contraction are
// therefore exactly the generic FTZ/NaN unit, including endpoint selection.
fn native_lerp(s: &mut Spv, a: Word, b: Word, w: Word, bounded: bool) -> R<Word> {
    if !bounded {
        return sampling::lerp(s, a, b, w);
    }
    let (a_f, b_f, w_f) = (
        s.op1(Op::Bitcast, s.t.f32, a)?,
        s.op1(Op::Bitcast, s.t.f32, b)?,
        s.op1(Op::Bitcast, s.t.f32, w)?,
    );
    let one = fc(s, 1.);
    let inv = fop(s, Op::FSub, one, w_f)?;
    let x = fop(s, Op::FMul, a_f, inv)?;
    let y = fop(s, Op::FMul, b_f, w_f)?;
    let v = fop(s, Op::FAdd, x, y)?;
    let mut v = s.op1(Op::Bitcast, s.t.u32, v)?;
    // Metal can discard the sign of zero. An exact sum is -0 only when
    // both weighted operands are -0; cancellation under RTE is +0.
    let abs = s.u32c(0x7fffffff);
    let magnitude = s.and(s.t.u32, v, abs)?;
    let zero_bits = s.u32c(0);
    let is_zero = s.cmp(Op::IEqual, magnitude, zero_bits)?;
    let sign = s.u32c(0x80000000);
    let both = s.and(s.t.u32, a, b)?;
    let both = s.and(s.t.u32, both, sign)?;
    v = s.select(s.t.u32, is_zero, both, v)?;
    let (zero, one) = (s.u32c(0), s.u32c(1f32.to_bits()));
    let wz = s.cmp(Op::IEqual, w, zero)?;
    let wo = s.cmp(Op::IEqual, w, one)?;
    let v = s.select(s.t.u32, wz, a, v)?;
    s.select(s.t.u32, wo, b, v)
}

#[cfg(test)]
mod tests {
    #[test]
    fn positive_unorm_weighting_needs_no_endpoint_or_zero_repair() {
        use opgpu_gcn::interp::texture::{component, lerp};
        fn positive(a: u32, b: u32, w: f32) -> u32 {
            let left = f32::from_bits(a) * (1. - w);
            let right = f32::from_bits(b) * w;
            (left + right).to_bits()
        }
        let values: Vec<_> = (0..256).map(|v| component(v, 8, 0).unwrap()).collect();
        for &a in &values {
            for &b in &values {
                for units in 0..=256 {
                    let w = units as f32 / 256.;
                    assert_eq!(positive(a, b, w), lerp(a, b, w));
                }
            }
        }
        // The second axis sees interpolated values, not just source codes.
        let mut random = 1u32;
        for _ in 0..65536 {
            let mut next = || {
                random = random.wrapping_mul(1664525).wrapping_add(1013904223);
                random
            };
            let p = [next(), next(), next(), next()].map(|v| values[(v >> 24) as usize]);
            let x = (next() % 257) as f32 / 256.;
            let y = (next() % 257) as f32 / 256.;
            let a = positive(p[0], p[1], x);
            let b = positive(p[2], p[3], x);
            assert_eq!(
                positive(a, b, y),
                lerp(lerp(p[0], p[1], x), lerp(p[2], p[3], x), y)
            );
        }
    }
}
