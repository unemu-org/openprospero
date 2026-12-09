// SPDX-License-Identifier: BSD-2-Clause
//! Host-decoded image formats (S35 port batches 4a/4b/4c): block-compressed
//! BC1..BC7, packed 2:10:10:10 UNORM, 10:11:11 FLOAT and RGBA8 sRGB.
//! The host's native Vulkan format
//! decodes the texels; there is no software decoder and no software fallback.
//! The shader keeps GCN's LOD selection (implicit LOD, bias, clamps, point or
//! quantized linear mip weight) and hands one explicit level per tap to the
//! texture unit. Every other feature refuses by name.
//!
//! The (DATA_FORMAT, NUM_FORMAT) pairs are Mesa's forward translation read
//! backwards (`src/amd/common/ac_formats.c` at fbae286f in mesa-ps4):
//! `ac_translate_tex_dataformat` maps S3TC DXT1/3/5 to BC1/2/3, RGTC1/2 to
//! BC4/5, BPTC RGBA/SRGBA to BC7, BPTC RGB FLOAT/UFLOAT to BC6 and
//! R10G10B10A2 to 2_10_10_10; `ac_translate_tex_numformat` selects SRGB for
//! the sRGB variants, SNORM for RGTC SNORM and for BPTC_RGB_FLOAT ("implies
//! float, so use SNORM/UNORM to determine whether data is signed or not") and
//! UNORM otherwise. No other pair is produced by that translation, so no other
//! pair is admitted here for those formats. The LN17 additions use the CI ISA
//! DATA_FORMAT/NUM_FORMAT table: (6,7) is unsigned packed 11/11/10 float
//! in X/Y/Z order; (10,9) is RGBA8 sRGB (alpha stays linear UNORM).
use super::*;

/// A host-decoded T# format. The Vulkan counterpart is chosen by the backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HostFormat {
    /// BC1 (DXT1, punch-through alpha always decoded), UNORM or sRGB.
    Bc1 {
        /// NUM_FORMAT SRGB rather than UNORM.
        srgb: bool,
    },
    /// BC2 (DXT3, explicit 4-bit alpha), UNORM or sRGB.
    Bc2 {
        /// NUM_FORMAT SRGB rather than UNORM.
        srgb: bool,
    },
    /// BC3 (DXT5, interpolated alpha), UNORM or sRGB.
    Bc3 {
        /// NUM_FORMAT SRGB rather than UNORM.
        srgb: bool,
    },
    /// BC4 (RGTC1), one channel.
    Bc4 {
        /// NUM_FORMAT SNORM rather than UNORM.
        signed: bool,
    },
    /// BC5 (RGTC2), two channels.
    Bc5 {
        /// NUM_FORMAT SNORM rather than UNORM.
        signed: bool,
    },
    /// BC6H, three half-float channels; `signed` is SF16 (NUM_FORMAT SNORM).
    Bc6 {
        /// NUM_FORMAT SNORM rather than UNORM.
        signed: bool,
    },
    /// BC7 (BPTC), UNORM or sRGB.
    Bc7 {
        /// NUM_FORMAT SRGB rather than UNORM.
        srgb: bool,
    },
    /// 2_10_10_10 UNORM: X in bits 9:0, Y 19:10, Z 29:20, W 31:30.
    Rgb10A2,
    /// X/Y are unsigned 11-bit floats, Z an unsigned 10-bit float.
    Rgb11Float,
    /// RGBA8 with sRGB RGB conversion and linear UNORM alpha.
    Rgba8Srgb,
}

impl HostFormat {
    /// Classify a T# format. `Ok(None)` is an ordinary unpacked format;
    /// `Err` names a host-decoded data format with an unadmitted number format.
    pub fn classify(data_format: u32, num_format: u32) -> Result<Option<Self>, &'static str> {
        use opgpu_drawstate::regs::enums::{img_data_format as d, img_num_format as n};
        let srgb = match num_format {
            n::IMG_NUM_FORMAT_UNORM => Some(false),
            n::IMG_NUM_FORMAT_SRGB => Some(true),
            _ => None,
        };
        let signed = match num_format {
            n::IMG_NUM_FORMAT_UNORM => Some(false),
            n::IMG_NUM_FORMAT_SNORM => Some(true),
            _ => None,
        };
        const BAD: &str = "block-compressed image NUM_FORMAT outside Mesa's BCn translation";
        Ok(Some(match data_format {
            d::IMG_DATA_FORMAT_BC1 => Self::Bc1 { srgb: srgb.ok_or(BAD)? },
            d::IMG_DATA_FORMAT_BC2 => Self::Bc2 { srgb: srgb.ok_or(BAD)? },
            d::IMG_DATA_FORMAT_BC3 => Self::Bc3 { srgb: srgb.ok_or(BAD)? },
            d::IMG_DATA_FORMAT_BC4 => Self::Bc4 { signed: signed.ok_or(BAD)? },
            d::IMG_DATA_FORMAT_BC5 => Self::Bc5 { signed: signed.ok_or(BAD)? },
            d::IMG_DATA_FORMAT_BC6 => Self::Bc6 { signed: signed.ok_or(BAD)? },
            d::IMG_DATA_FORMAT_BC7 => Self::Bc7 { srgb: srgb.ok_or(BAD)? },
            d::IMG_DATA_FORMAT_2_10_10_10 => {
                if num_format != n::IMG_NUM_FORMAT_UNORM {
                    return Err("packed 2_10_10_10 image NUM_FORMAT other than UNORM");
                }
                Self::Rgb10A2
            }
            d::IMG_DATA_FORMAT_10_11_11 => {
                if num_format != n::IMG_NUM_FORMAT_FLOAT {
                    return Err("packed 10_11_11 image NUM_FORMAT other than FLOAT");
                }
                Self::Rgb11Float
            }
            d::IMG_DATA_FORMAT_8_8_8_8 if num_format == n::IMG_NUM_FORMAT_SRGB => Self::Rgba8Srgb,
            _ => return Ok(None),
        }))
    }
    /// Channels the format stores; missing ones read as (0, 0, 0, 1).
    pub fn components(self) -> u32 {
        match self {
            Self::Bc4 { .. } => 1,
            Self::Bc5 { .. } => 2,
            Self::Bc6 { .. } | Self::Rgb11Float => 3,
            _ => 4,
        }
    }
    /// Whether the format is a 4x4 block format.
    pub fn is_block(self) -> bool {
        matches!(
            self,
            Self::Bc1 { .. }
                | Self::Bc2 { .. }
                | Self::Bc3 { .. }
                | Self::Bc4 { .. }
                | Self::Bc5 { .. }
                | Self::Bc6 { .. }
                | Self::Bc7 { .. }
        )
    }
}

/// Whether the admitted host route can execute this instruction and sampler.
/// Runtime planning and translation share this decision.
pub(super) fn route_reason(
    i: &Instruction,
    r: &Resource,
    sampler: Option<&Sampler>,
) -> Result<(), NativeReason> {
    use NativeReason as N;
    let op = Operation::parse(i.name()).ok_or(N::Opcode)?;
    if !matches!(r.desc.rsrc_type(), 8 | 9) {
        return Err(N::ImageType);
    }
    if op.query {
        return Err(N::Query);
    }
    if op.load {
        return Err(N::Load);
    }
    if op.advanced() {
        let sampler = sampler.ok_or(N::SamplerFeature)?;
        if op.gradient || (op.clamp && !op.gather) {
            if let Some(reason) = advanced::native_grad_reason(op, r, sampler) {
                return Err(reason);
            }
        } else if !op.gather || r.desc.last_level() != 0 {
            return Err(N::GradientFeature);
        }
    } else if op.compare {
        return Err(N::Comparison);
    }
    let sampler = sampler.ok_or(N::SamplerFeature)?;
    let s = opgpu_gcn::interp::texture::Sampler::decode_native(sampler.words())
        .map_err(|_| N::SamplerFeature)?;
    let aniso = opgpu_gcn::interp::texture::Sampler::anisotropy(sampler.words())
        .map_err(|_| N::SamplerFeature)?;
    let dimensions = if r.desc.rsrc_type() == 8 { 1 } else { 2 };
    if s.clamp[..dimensions]
        .iter()
        .any(|m| !matches!(m, 0 | 1 | 2 | 6))
    {
        return Err(N::AddressMode);
    }
    if s.xy[0] != s.xy[1] {
        return Err(N::MixedMinMag);
    }
    // A border tap of an R/RG/RGB format: GCN replaces all four components
    // with the border colour, then applies DST_SEL (sampling.rs `texel`).
    // Vulkan replaces exactly the format's components (spec "Border
    // Replacement", table "Border Texel Components After Replacement"); the
    // components the format lacks then take the format defaults, not the
    // border colour. The two agree on every component the format stores, so
    // the route is exact when DST_SEL reads only those (or constants) and the
    // shader applies DST_SEL itself (`sample`). A selected missing component,
    // and gathers/gradients, keep the refusal (S35 ln21, s35-bcn-route.md).
    if r.components < 4
        && s.clamp[..dimensions].contains(&6)
        && (op.advanced() || !reads_only_stored(r))
    {
        return Err(N::HostFormatFeature);
    }
    if aniso != 0 {
        // The existing hardware-anisotropy quality profile, extended to a mip
        // chain whose LOD range the Vulkan sampler can state: no bias, no
        // lower clamp and an upper clamp at or above the last level.
        if matches!(i.body, Body::Mimg { unorm: true, .. })
            || r.desc.rsrc_type() != 9
            || s.unnormalized
            || op.advanced()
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
    }
    Ok(())
}

/// Whether every DST_SEL is a constant (SEL_0/SEL_1) or a component the
/// format stores (SEL_X.. below the format's component count). Reserved
/// selects 2/3 never reach here (resource.rs refuses them).
fn reads_only_stored(r: &Resource) -> bool {
    r.desc
        .dst_sel()
        .iter()
        .all(|&sel| sel <= 1 || sel - 4 < r.components)
}

/// Vulkan sampler state the host route requires: the highest level the view
/// may select, and whether hardware (anisotropic) sampling blends levels.
pub fn host_sampler_levels(r: &Resource, sampler: Option<&Sampler>) -> (u32, bool) {
    let Some(sampler) = sampler else {
        return (0, false);
    };
    let s = opgpu_gcn::interp::texture::Sampler::decode_native(sampler.words())
        .expect("admitted sampler");
    if s.mip == 0 {
        (0, false)
    } else {
        (r.desc.last_level(), s.mip == 2)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn sample(
    c: &mut Ctx,
    o: usize,
    op: Operation,
    r: &Resource,
    sampler: &Sampler,
    image: Word,
    addr: &[Word],
    xy: [Word; 2],
    quad: Option<Quad>,
    unorm: bool,
    go: Word,
) -> CResult<[Word; 4]> {
    let modes = opgpu_gcn::interp::texture::Sampler::decode_native(sampler.words())
        .expect("admitted sampler");
    c.s.shape.native_samples += 1;
    if opgpu_gcn::interp::texture::Sampler::anisotropy(sampler.words()).expect("admitted sampler")
        != 0
    {
        // The Vulkan sampler carries the mip mode and level range (route_reason).
        let quad = quad.expect("anisotropy derivatives");
        return native::anisotropic(c, o, r, image, xy, quad, go);
    }
    let t = c.s.t.u32;
    let f32t = c.s.t.f32;
    let dimensions = if r.desc.rsrc_type() == 8 { 1 } else { 2 };
    let unnormalized = unorm || modes.unnormalized;
    // Validate coordinates and level-zero texel coordinates exactly as the
    // other hardware route does, before any descriptor-dependent branch.
    let mut size0 = [c.s.u32c(1); 2];
    let mut coords = [fc(&mut c.s, 0.0); 2];
    let mut offsets = [fc(&mut c.s, 0.0); 2];
    for k in 0..dimensions {
        size0[k] = r.parameter(c, o, r.raw.len() + k)?;
        let value = finite(c, o, xy[k], go)?;
        let texel = if unnormalized {
            value
        } else {
            let size = c.s.op1(Op::ConvertUToF, f32t, size0[k])?;
            fop(&mut c.s, Op::FMul, value, size)?
        };
        let bits = c.s.op1(Op::Bitcast, t, texel)?;
        finite(c, o, bits, go)?;
        coords[k] = value;
        if op.offset {
            let shift = c.s.u32c((26 - 8 * k) as u32);
            let offset = c.s.shl(t, addr[0], shift)?;
            let offset = c.s.as_i32(offset)?;
            let shift = c.s.u32c(26);
            let offset = c.s.sar(c.s.t.i32, offset, shift)?;
            offsets[k] = c.s.op1(Op::ConvertSToF, f32t, offset)?;
        }
    }
    // GCN LOD: the same computation, clamps and level choice as the common
    // software sampler (sampling.rs evaluate_backend), but only the selected
    // levels are read, by the host texture unit.
    let single = op.zero || modes.mip == 0 || r.desc.last_level() == 0;
    let mut raw = fc(&mut c.s, 0.0);
    if let Some(q) = quad.filter(|_| !single && !op.lod) {
        let partial = not(&mut c.s, q.complete)?;
        let bad = and(&mut c.s, go, partial)?;
        c.fault_stop(Fault::ImageQuad, o, bad)?;
        raw = sampling::implicit_lod(c, o, r, q.xy, unnormalized, go)?;
    }
    if op.bias {
        let b = finite(c, o, addr[usize::from(op.offset)], go)?;
        raw = fop(&mut c.s, Op::FAdd, raw, b)?;
    }
    if op.lod {
        raw = finite(c, o, *addr.last().unwrap(), go)?;
    }
    let zero = c.s.u32c(0);
    let (l0, l1, weight) = if single {
        (zero, zero, None)
    } else {
        if !op.lod {
            let b = sampler.parameter(c, o, 6)?;
            let b = c.s.op1(Op::Bitcast, f32t, b)?;
            raw = fop(&mut c.s, Op::FAdd, raw, b)?;
        }
        let clamped = sampling::clamp(c, o, r, sampler, raw)?;
        if modes.mip == 1 {
            let half = fc(&mut c.s, 0.5);
            let round = if modes.preclamp {
                let v = fop(&mut c.s, Op::FAdd, raw, half)?;
                sampling::clamp(c, o, r, sampler, v)?
            } else {
                fop(&mut c.s, Op::FAdd, clamped, half)?
            };
            let l = c.s.op1(Op::ConvertFToU, t, round)?;
            (l, l, None)
        } else {
            let floor = c.s.ext(f32t, crate::spv::glsl::FLOOR, &[clamped])?;
            let l = c.s.op1(Op::ConvertFToU, t, floor)?;
            let one = c.s.u32c(1);
            let next = c.s.add(t, l, one)?;
            let last = c.s.u32c(r.desc.last_level());
            let next = c.s.ext(t, crate::spv::glsl::U_MIN, &[next, last])?;
            let frac = fop(&mut c.s, Op::FSub, clamped, floor)?;
            let w = sampling::weight(&mut c.s, frac, modes.disable_lsb_ceil)?;
            (l, next, Some(w))
        }
    };
    let v4 = c.s.b.type_vector(f32t, 4);
    let empty = c.s.b.constant_null(v4);
    let head = c.s.label();
    let (then, merge) = (c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(go, then, merge, [])?;
    c.s.b.begin_block(Some(then))?;
    let mut levels = vec![l0];
    if weight.is_some() {
        levels.push(l1);
    }
    let mut values = Vec::new();
    for &level in &levels {
        let mut uv = [fc(&mut c.s, 0.5); 2];
        for k in 0..dimensions {
            // max(size >> level, 1): the level extents of resource.rs parameters.
            let size = c.s.shr(t, size0[k], level)?;
            let one = c.s.u32c(1);
            let size = c.s.ext(t, crate::spv::glsl::U_MAX, &[size, one])?;
            let size = c.s.op1(Op::ConvertUToF, f32t, size)?;
            let mut value = if unnormalized {
                coords[k]
            } else {
                fop(&mut c.s, Op::FMul, coords[k], size)?
            };
            if op.offset {
                value = fop(&mut c.s, Op::FAdd, value, offsets[k])?;
            }
            if modes.xy[0] == 1 {
                // GCN's quantized bilinear weight at this level's texel grid.
                let half = fc(&mut c.s, 0.5);
                let at = fop(&mut c.s, Op::FSub, value, half)?;
                let floor = c.s.ext(f32t, crate::spv::glsl::FLOOR, &[at])?;
                let frac = fop(&mut c.s, Op::FSub, at, floor)?;
                let w = sampling::weight(&mut c.s, frac, modes.disable_lsb_ceil)?;
                let w = c.s.op1(Op::Bitcast, f32t, w)?;
                value = fop(&mut c.s, Op::FAdd, floor, half)?;
                value = fop(&mut c.s, Op::FAdd, value, w)?;
            }
            uv[k] = fop(&mut c.s, Op::FDiv, value, size)?;
        }
        let v2 = c.s.b.type_vector(f32t, 2);
        let coord = c.s.b.composite_construct(v2, None, uv)?;
        let lod = c.s.op1(Op::ConvertUToF, f32t, level)?;
        values.push(c.s.b.image_sample_explicit_lod(
            v4,
            None,
            image,
            coord,
            rspirv::spirv::ImageOperands::LOD,
            [rspirv::dr::Operand::IdRef(lod)],
        )?);
    }
    let value = if let Some(w) = weight {
        // GCN's exact mip lerp on the two host-filtered levels.
        let mut out = [zero; 4];
        for (k, v) in out.iter_mut().enumerate() {
            let a = c.s.b.composite_extract(f32t, None, values[0], [k as u32])?;
            let a = c.s.op1(Op::Bitcast, t, a)?;
            let b = c.s.b.composite_extract(f32t, None, values[1], [k as u32])?;
            let b = c.s.op1(Op::Bitcast, t, b)?;
            let mixed = sampling::lerp(&mut c.s, a, b, w)?;
            *v = c.s.op1(Op::Bitcast, f32t, mixed)?;
        }
        c.s.b.composite_construct(v4, None, out)?
    } else {
        values[0]
    };
    let tail = c.s.label();
    c.s.b.branch(merge)?;
    c.s.b.begin_block(Some(merge))?;
    let value = c.s.b.phi(v4, None, [(value, tail), (empty, head)])?;
    let one = c.s.u32c(1f32.to_bits());
    let mut out = [zero; 4];
    for (k, sel) in r.desc.dst_sel().into_iter().enumerate() {
        out[k] = match sel {
            0 => zero,
            1 => one,
            n => {
                let component = c.s.b.composite_extract(f32t, None, value, [n - 4])?;
                c.s.op1(Op::Bitcast, t, component)?
            }
        };
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::HostFormat;

    #[test]
    fn classification_is_mesa_translation_read_backwards() {
        // (dfmt, nfmt) pairs produced by ac_translate_tex_{data,num}format.
        let admitted = [
            (35, 0, HostFormat::Bc1 { srgb: false }),
            (35, 9, HostFormat::Bc1 { srgb: true }),
            (36, 0, HostFormat::Bc2 { srgb: false }),
            (36, 9, HostFormat::Bc2 { srgb: true }),
            (37, 0, HostFormat::Bc3 { srgb: false }),
            (37, 9, HostFormat::Bc3 { srgb: true }),
            (38, 0, HostFormat::Bc4 { signed: false }),
            (38, 1, HostFormat::Bc4 { signed: true }),
            (39, 0, HostFormat::Bc5 { signed: false }),
            (39, 1, HostFormat::Bc5 { signed: true }),
            (40, 0, HostFormat::Bc6 { signed: false }),
            (40, 1, HostFormat::Bc6 { signed: true }),
            (41, 0, HostFormat::Bc7 { srgb: false }),
            (41, 9, HostFormat::Bc7 { srgb: true }),
            (9, 0, HostFormat::Rgb10A2),
            (6, 7, HostFormat::Rgb11Float),
            (10, 9, HostFormat::Rgba8Srgb),
        ];
        for (d, n, f) in admitted {
            assert_eq!(HostFormat::classify(d, n), Ok(Some(f)));
        }
        for d in [6, 9, 35, 36, 37, 38, 39, 40, 41] {
            for n in 0..16 {
                if admitted.iter().any(|&(ad, an, _)| (ad, an) == (d, n)) {
                    continue;
                }
                assert!(HostFormat::classify(d, n).is_err(), "dfmt {d} nfmt {n}");
            }
        }
        // sRGB on a signed-capable block, FLOAT on BC6 and SNORM on BC1 are
        // not produced by Mesa and must not be guessed.
        assert!(HostFormat::classify(38, 9).is_err());
        assert!(HostFormat::classify(40, 7).is_err());
        assert!(HostFormat::classify(35, 1).is_err());
        for d in [1, 2, 3, 4, 5, 10, 12, 14] {
            assert_eq!(HostFormat::classify(d, 0), Ok(None));
        }
        assert_eq!(HostFormat::Bc4 { signed: false }.components(), 1);
        assert_eq!(HostFormat::Bc5 { signed: true }.components(), 2);
        assert_eq!(HostFormat::Bc6 { signed: false }.components(), 3);
        assert_eq!(HostFormat::Bc7 { srgb: true }.components(), 4);
        assert!(!HostFormat::Rgb10A2.is_block());
    }
}
