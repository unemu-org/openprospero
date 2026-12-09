// SPDX-License-Identifier: BSD-2-Clause
//! Authored regressions for native Grad LOD bounds and exact filter weights.
use super::*;
use opgpu_gcn_spirv::rspirv::{
    dr::Operand,
    spirv::{ImageOperands, Op},
};

const XY: [f32; 2] = [(0.5 + 1. / 1024.) / 64., 0.5 / 64.];

fn gradient_case(name: &'static str, t: [u32; 8], s: [u32; 4], clamp: f32) -> Case {
    let parts: Vec<_> = name.split('_').collect();
    let mut addr = Vec::new();
    if parts.contains(&"c") {
        addr.push(0.5f32.to_bits());
    }
    if parts.contains(&"d") || parts.contains(&"cd") {
        addr.extend([1. / 64., 0., 0., 1. / 64.].map(f32::to_bits));
    }
    addr.extend(XY.map(f32::to_bits));
    if parts.contains(&"cl") {
        addr.push(clamp.to_bits());
    }
    let mut code = initial();
    for (i, v) in addr.into_iter().enumerate() {
        code[i * 2..i * 2 + 2].copy_from_slice(&mov(i as u32, v));
    }
    let site = code.len();
    let op = opcodes::MIMG.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
    code.extend([0xf000_0000 | op << 18 | 1 << 8, 4 << 8 | 2 << 21]);
    let r = Resource::new(&t).unwrap();
    let raw = vec![0; r.surface().bytes as usize];
    Case {
        code: finish(code),
        sites: vec![site],
        bindings: Bindings {
            resources: vec![r],
            samplers: vec![Sampler::new(s).unwrap()],
        },
        raw,
        name,
    }
}

#[test]
fn native_min_lod_is_bounded_by_the_effective_sampler_and_view_limit() {
    for name in [
        "image_sample_d_cl",
        "image_sample_cd_cl",
        "image_sample_cl",
        "image_sample_c_d_cl",
        "image_sample_c_cd_cl",
        "image_sample_c_cl",
    ] {
        // Plain colour, real depth, and host-decoded single/multiple mip views.
        for (dfmt, nfmt, levels, mip, sampler_max) in [
            (4, 7, 1, 0, 15.),
            (4, 7, 1, 1, 0.),
            (35, 0, 1, 2, 15.),
            (35, 0, 4, 0, 0.5),
            (35, 0, 4, 1, 15.),
            (35, 0, 4, 2, 3.),
        ] {
            if name.contains("_c_") && dfmt != 4 {
                continue;
            }
            let t = tsharp(dfmt, nfmt, 64, 64, levels, THIN_1D);
            let mut s = sampler(false, mip, 2, 0);
            s[1] = ((sampler_max * 256.) as u32) << 12;
            for clamp in [-1., 1., 16.] {
                let c = gradient_case(name, t, s, clamp);
                let (compiled, textures) = advanced_compile(&c, true);
                assert_eq!(textures.len(), 1);
                let m = opgpu_gcn_spirv::rspirv::dr::load_words(&compiled.words).unwrap();
                let inst = m
                    .all_inst_iter()
                    .find(|i| {
                        matches!(
                            i.class.opcode,
                            Op::ImageSampleExplicitLod | Op::ImageSampleDrefExplicitLod
                        )
                    })
                    .unwrap();
                assert!(inst.operands.contains(&Operand::ImageOperands(
                    ImageOperands::GRAD | ImageOperands::MIN_LOD
                )));
                let id = inst.operands.last().unwrap().unwrap_id_ref();
                let bound = m.all_inst_iter().find(|i| i.result_id == Some(id)).unwrap();
                assert_eq!(bound.class.opcode, Op::ExtInst, "{name}: {bound:?}");
                assert_eq!(bound.operands[1], Operand::LiteralExtInstInteger(43)); // GLSL FClamp
                let constant = |operand: &Operand| {
                    let id = operand.unwrap_id_ref();
                    let v = m.all_inst_iter().find(|i| i.result_id == Some(id)).unwrap();
                    assert_eq!(v.class.opcode, Op::Constant);
                    f32::from_bits(v.operands[0].unwrap_literal_bit32())
                };
                assert_eq!(constant(&bound.operands[3]), 0.);
                let upper = constant(&bound.operands[4]);
                let expected = if mip == 0 { 0. } else { (levels - 1) as f32 };
                assert_eq!(upper, expected, "{name} levels={levels} mip={mip}");
                assert!(upper <= textures[0].sampler.max_level as f32);
                assert!(upper <= sampler_max);
            }
        }
    }
}

fn rounding_case(name: &'static str, disable: bool) -> Case {
    let mut s = sampler(true, 0, 2, 0);
    s[2] |= u32::from(disable) << 29;
    let mut c = gradient_case(name, tsharp(4, 7, 64, 64, 1, THIN_1D), s, 1.);
    let r = &c.bindings.resources[0];
    // At XY, the horizontal taps are 1024 and 66560 with weight 1/1024. The
    // eight-bit weight is 1/256 (ceil) or 0 (RTE), so the exact results are
    // 1024 + 65536/256 = 1280 and 1024. Neither is zero, which an unwritten
    // target or a missing texel read would produce.
    let layout = &r.surface().levels[0].layout;
    for y in 0..64 {
        for x in 0..64 {
            let at = layout.offset(x, y, 0) as usize;
            let v = if x == 1 { 66560f32 } else { 1024f32 };
            c.raw[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    c
}

fn rounding_expected(disable: bool) -> f32 {
    if disable {
        1024.
    } else {
        1280.
    }
}

#[test]
fn linear_unpacked_gradients_preserve_filter_rounding() {
    for name in [
        "image_sample_d",
        "image_sample_cd",
        "image_sample_d_cl",
        "image_sample_cd_cl",
        "image_sample_cl",
        "image_sample_c_d",
        "image_sample_c_cd",
        "image_sample_c_d_cl",
        "image_sample_c_cd_cl",
        "image_sample_c_cl",
    ] {
        for disable in [false, true] {
            let c = rounding_case(name, disable);
            let p = Program::build(&c.code, Kind::Shader).unwrap();
            let i = &p.insts.iter().find(|(at, _)| *at == c.sites[0]).unwrap().1;
            assert_eq!(
                opgpu_gcn_spirv::image::native_gradient_reason(
                    i,
                    &c.bindings.resources[0],
                    Some(&c.bindings.samplers[0])
                ),
                Some(NativeReason::ExactFiltering),
                "{name} disable={disable}"
            );
            let (compiled, textures) = advanced_compile(&c, true);
            assert!(!textures[0].sampler.linear && !textures[0].sampler.mag_linear);
            assert_eq!(image_ops(&compiled.words, Op::ImageSampleExplicitLod), 0);
            assert_eq!(
                image_ops(&compiled.words, Op::ImageSampleDrefExplicitLod),
                0
            );
            assert!(image_ops(&compiled.words, Op::ImageFetch) > 0);
            assert_eq!(compiled.shape.lowering.hybrid_samples, 1);
            let m = opgpu_gcn_spirv::rspirv::dr::load_words(&compiled.words).unwrap();
            let round = if disable { 2 } else { 9 }; // GLSL RoundEven / Ceil
            assert!(m.all_inst_iter().any(|i| i.class.opcode == Op::ExtInst
                && i.operands[1] == Operand::LiteralExtInstInteger(round)));
            // Even a caller-supplied hardware binding must retain the exact unit.
            let mut a = abi()
                .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
                .with_native_images(BTreeMap::from([(
                    (c.sites[0], 0, 0),
                    (0, SampleType::NativeFloat),
                )]))
                .with_shader_resource_min_lod(true);
            let forced = build(&c.code, &mut a);
            assert_eq!(image_ops(&forced.words, Op::ImageSampleExplicitLod), 0);
            assert_eq!(image_ops(&forced.words, Op::ImageSampleDrefExplicitLod), 0);

            if !name.contains("_c_") {
                // The independent CPU sampler accepts the equivalent mip-zero LZ
                // request. Check the reviewed numeric example against both raw
                // storage and the runtime's actual converted native snapshot.
                let mut q = super::super::request(&c, XY);
                q.name = "image_sample_lz";
                q.addr = XY.map(f32::to_bits).to_vec();
                q.quad_addr = q.addr.iter().map(|&v| [v; 4]).collect();
                for native in [None, Some(textures[0].data.as_ref())] {
                    let got = opgpu_gcn::interp::texture::sample(
                        &mut super::super::Pixels { case: &c, native },
                        &q,
                    )
                    .unwrap();
                    assert_eq!(got[0], rounding_expected(disable).to_bits());
                }
            }
        }
    }
}

#[test]
fn converted_unpacked_linear_gradients_retain_exact_weights() {
    for (dfmt, nfmt) in [(10, 0), (12, 1), (12, 7)] {
        for name in [
            "image_sample_d",
            "image_sample_cd",
            "image_sample_d_cl",
            "image_sample_cl",
        ] {
            let c = gradient_case(
                name,
                tsharp(dfmt, nfmt, 64, 64, 1, THIN_1D),
                sampler(true, 0, 2, 0),
                1.,
            );
            let (compiled, textures) = advanced_compile(&c, true);
            assert!(!textures[0].sampler.linear && !textures[0].sampler.mag_linear);
            assert_eq!(image_ops(&compiled.words, Op::ImageSampleExplicitLod), 0);
            assert!(image_ops(&compiled.words, Op::ImageFetch) > 0);
        }
    }
}

#[test]
#[ignore = "requires Vulkan; exact Grad filter weights must preserve both rounding modes"]
fn linear_gradient_rounding_values_on_gpu() {
    let gpu = opgpu_vulkan::Vk::new().expect("Vulkan driver required");
    for name in ["image_sample_d", "image_sample_cd"] {
        for disable in [false, true] {
            let mut c = rounding_case(name, disable);
            super::super::pack_result_bits(&mut c);
            // pack_result_bits exports the little-endian bytes as RGBA; the
            // B8G8R8A8 target is read back without a swizzle.
            let [r, g, b, a] = rounding_expected(disable).to_bits().to_le_bytes();
            let expected = [b, g, r, a];
            for native in [false, true] {
                // The native case must really take the hybrid route: a host
                // view is bound, and the exact unit still filters in the shader.
                let (compiled, _, textures) = super::super::compile_case(&c, native);
                assert_eq!(
                    textures.len(),
                    usize::from(native),
                    "{name} native={native}"
                );
                assert_eq!(
                    compiled.shape.lowering.hybrid_samples,
                    usize::from(native),
                    "{name} native={native}"
                );
                assert_eq!(image_ops(&compiled.words, Op::ImageSampleExplicitLod), 0);
                let pixels = super::super::render_pixels(&gpu, &c, native);
                assert!(
                    pixels.chunks_exact(4).all(|p| p == expected),
                    "{name} disable={disable} native={native}: first pixel {:?}, expected {expected:?}",
                    &pixels[..4]
                );
            }
        }
    }
}
