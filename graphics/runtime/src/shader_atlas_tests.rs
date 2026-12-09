// SPDX-License-Identifier: BSD-2-Clause
//! Authored compact-image and atlas regressions. No capture inputs.
use super::*;

fn packed_bgra(bits: u32) -> [u8; 4] {
    // pack_result_bits exports the little-endian bytes as RGBA components.
    // Vk's B8G8R8A8_UNORM target is copied to the host without a swizzle.
    let [r, g, b, a] = bits.to_le_bytes();
    [b, g, r, a]
}

fn assert_readback(c: &Case, actual: &[u8], expected: &[u8], route: &str) {
    let r = &c.bindings.resources[0];
    let (bits, channels) = r.component_layout();
    let d = r.descriptor();
    let case = format!(
        "{route} data_format={} num_format={} bits={bits} channels={channels}",
        d.data_format(),
        d.num_format(),
    );
    assert_eq!(actual.len(), 64 * 64 * 4, "{case}: readback extent");
    assert!(
        expected.len() == 4 || expected.len() == actual.len(),
        "{case}: expected extent"
    );
    // A four-byte reference is a uniform CPU pixel; a full image is the
    // software GPU render. Both comparisons stay exact for every byte.
    if let Some((index, (got, want))) = actual
        .chunks_exact(4)
        .zip(expected.chunks_exact(4).cycle())
        .enumerate()
        .find(|(_, (got, want))| got != want)
    {
        panic!("{case}: first differing pixel x={} y={} actual_bgra={got:02x?} expected_bgra={want:02x?}", index % 64, index / 64);
    }
}

pub(super) fn sized_case(bits: u32, number: u32, components: u32, width: u32, height: u32) -> Case {
    let mut c = case(
        "image_sample_l",
        bits.min(16),
        number,
        2,
        false,
        0,
        [0.25, 0.75],
    );
    let mut words = c.bindings.resources[0].words().to_vec();
    let dfmt = match (bits, components) {
        (8, 1) => 1,
        (8, 2) => 3,
        (8, 4) => 10,
        (16, 1) => 2,
        (16, 2) => 5,
        (16, 4) => 12,
        (32, 1) => 4,
        (32, 2) => 11,
        (32, 4) => 14,
        _ => unreachable!(),
    };
    words[1] = dfmt << 20 | number << 26;
    words[2] = (width - 1) | (height - 1) << 14;
    words[4] = (width - 1) << 13;
    c.bindings.resources[0] = Resource::new(&words).unwrap();
    c.raw = (0..c.bindings.resources[0].surface().bytes as usize)
        .map(|i| (i.wrapping_mul(37) ^ i >> 9 ^ i >> 19) as u8)
        .collect();
    if number == 7 && bits == 16 {
        // Exact signed zero and finite normal half values, including negative.
        for (i, pair) in c.raw.chunks_exact_mut(2).enumerate() {
            pair.copy_from_slice(&[0x0000u16, 0x8000, 0x0400, 0xbc00, 0x7bff][i % 5].to_le_bytes());
        }
    }
    if number == 7 && bits == 32 {
        for (i, bytes) in c.raw.chunks_exact_mut(4).enumerate() {
            bytes.copy_from_slice(
                &[0f32, -0., 0.25, -1., 65536.][i % 5]
                    .to_bits()
                    .to_le_bytes(),
            );
        }
    }
    c
}

fn compare_pixels(c: &Case, native: &TextureData) -> usize {
    let mut count = 0;
    for linear in [0, 1] {
        for xy in [
            [-0.25, 1.125],
            [0., 0.],
            [0.5 / 4096., 0.5 / 4096.],
            [0.12345, 0.54321],
            [0.25, 0.75],
            [0.9999, 0.0001],
            [1., 1.],
        ] {
            let mut q = request(c, xy);
            let mut sampler = q.sampler.unwrap();
            sampler[2] = (sampler[2] & !(15 << 20)) | linear << 20 | linear << 22;
            q.sampler = Some(sampler);
            let software = texture::sample(
                &mut Pixels {
                    case: c,
                    native: None,
                },
                &q,
            )
            .unwrap();
            let hybrid = texture::sample(
                &mut Pixels {
                    case: c,
                    native: Some(native),
                },
                &q,
            )
            .unwrap();
            assert_eq!(software, hybrid, "compact CPU reference pixels differ");
            count += 1;
        }
    }
    count
}

#[test]
fn large_rgba8_atlas_selects_compact_native_and_matches_software_pixels() {
    let mut c = sized_case(8, 0, 4, 4096, 4096);
    let compact_format = opgpu_vulkan::texture_format(8, 4, 0).unwrap();
    assert_eq!(c.raw.len(), 64 * 1024 * 1024);
    for last in [0, 12] {
        let mut descriptor = c.bindings.resources[0].words().to_vec();
        descriptor[3] = (descriptor[3] & !(15 << 16)) | last << 16;
        c.bindings.resources[0] = Resource::new(&descriptor).unwrap();
        // Only the base level is mapped. Mip-disabled sampling cannot fetch
        // the other 12 levels and must not snapshot or budget their bytes.
        assert_eq!(
            c.bindings.resources[0].surface().levels[0].size,
            c.raw.len() as u64
        );
        for gpu_tiling in [false, true] {
            // Pretend the device supports only this compact format. A 256 MiB
            // RGBA32 image cannot be used to make this test pass.
            let (routes, textures, reasons, stats) =
                plan_supported_stats(&c, gpu_tiling, |f, _, _, _| f == compact_format);
            assert_eq!(stats.compact_native_sites, 1);
            assert!(
                reasons.is_empty(),
                "atlas must no longer fail TextureBudget"
            );
            assert_eq!(
                routes[&(c.sites[0], 0, 0)].1,
                opgpu_gcn_spirv::image::SampleType::CompactNativeFloat
            );
            let data = &textures[0].data;
            assert_eq!(data.format, compact_format);
            let comparisons = if let Some(tiled) = &data.tiled {
                assert_eq!(tiled.plan.output_bytes(), 64 * 1024 * 1024);
                assert!(tiled.plan.conversion.is_none());
                assert!(tiled.lookup.is_empty());
                // CPU execution of the raw detile plan, independently of Cache's
                // row refresh/conversion implementation, for the sampling oracle.
                let mut pixels = vec![0; tiled.plan.output_bytes()];
                tiled
                    .plan
                    .layout
                    .detile(&tiled.bytes, 4096, 4096, 1, &mut pixels)
                    .unwrap();
                let mut linear = (**data).clone();
                linear.pixels = pixels.into();
                linear.tiled = None;
                compare_pixels(&c, &linear)
            } else {
                assert_eq!(data.pixels.len(), 64 * 1024 * 1024);
                compare_pixels(&c, data)
            };
            let mut a = abi()
                .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
                .with_native_images(routes);
            let compiled = build(&c.code, &mut a);
            assert_eq!(compiled.shape.lowering.native_samples, 1);
            assert_eq!(compiled.shape.lowering.compact_native_sites, 1);
            assert_eq!(compiled.shape.lowering.hybrid_samples, 0);
            assert_eq!(compiled.shape.lowering.software_samples, 0);
            assert!(compiled.shape.spirv.image > 0);
            eprintln!("synthetic_atlas width=4096 height=4096 last_level={last} gpu_tiling={gpu_tiling} old_expanded_bytes=268435456 image_bytes=67108864 cpu_exact_pixel_comparisons={comparisons} spirv_bytes={}", compiled.words.len() * 4);
        }
    }
}

#[test]
fn compact_channels_formats_and_expanded_device_fallback_match_software() {
    let mut comparisons = 0;
    for bits in [8, 16, 32] {
        for number in [0, 1, 2, 3, 6, 7] {
            if (bits == 8 && number == 7) || (bits == 32 && number != 7) {
                continue;
            }
            for components in [1, 2, 4] {
                let c = sized_case(bits, number, components, 64, 64);
                let compact = opgpu_vulkan::texture_format(
                    bits,
                    components,
                    if number == 7 { number } else { 4 },
                )
                .unwrap();
                let expanded = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
                let (routes, textures, reasons) =
                    plan_supported(&c, false, |f, _, _, _| f == compact);
                assert!(reasons
                    .values()
                    .all(|r| *r == NativeReason::DeviceCapability));
                assert_eq!(
                    routes[&(c.sites[0], 0, 0)].1,
                    if number == 7 {
                        opgpu_gcn_spirv::image::SampleType::FloatBounded
                    } else {
                        opgpu_gcn_spirv::image::SampleType::Raw
                    }
                );
                assert_eq!(textures[0].data.format, compact);
                assert_eq!(
                    textures[0].data.pixels.len(),
                    64 * 64 * components as usize * bits as usize / 8
                );
                comparisons += compare_pixels(&c, &textures[0].data);
                // Validate raw typed image fetch/conversion for R, RG and RGBA,
                // including signed zero and missing alpha=1.
                let mut a = abi()
                    .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
                    .with_native_images(routes);
                let module = build(&c.code, &mut a);
                assert_eq!(module.shape.lowering.native_samples, 0);
                assert_eq!(module.shape.lowering.hybrid_samples, 1);
                let (_, textures, reasons) = plan_supported(&c, false, |f, _, _, _| f == expanded);
                assert!(reasons
                    .values()
                    .all(|r| *r == NativeReason::DeviceCapability));
                assert_eq!(textures[0].data.format, expanded);
                comparisons += compare_pixels(&c, &textures[0].data);
                let (routes, textures, reasons) =
                    plan_supported(&c, true, |f, _, _, _| f == compact);
                assert!(reasons
                    .values()
                    .all(|r| *r == NativeReason::DeviceCapability));
                assert_eq!(
                    routes[&(c.sites[0], 0, 0)].1,
                    if number == 7 {
                        opgpu_gcn_spirv::image::SampleType::FloatBounded
                    } else {
                        opgpu_gcn_spirv::image::SampleType::Raw
                    }
                );
                let tiled = textures[0].data.tiled.as_ref().unwrap();
                assert!(tiled.plan.conversion.is_none());
                assert_eq!(
                    tiled.plan.output_bytes(),
                    64 * 64 * components as usize * bits as usize / 8
                );
            }
        }
    }
    eprintln!("synthetic_compact cpu_exact_pixel_comparisons={comparisons}");
}

#[test]
fn anisotropic_and_ordinary_sites_share_exact_expanded_storage() {
    let mut c = case("image_sample", 8, 0, 2, false, 0, [0.25, 0.75]);
    let mut anisotropic = c.bindings.samplers[0].words();
    anisotropic[0] |= 1 << 9 | 1 << 21; // ratio=2, threshold=0, bias=1
    anisotropic[2] = 3 << 20 | 3 << 22;
    c.bindings.samplers.push(Sampler::new(anisotropic).unwrap());
    for gpu_tiling in [false, true] {
        let (routes, textures, reasons) = plan(&c, gpu_tiling);
        assert!(reasons.is_empty());
        assert_eq!(textures.len(), 2);
        assert_eq!(
            routes[&(c.sites[0], 0, 0)].1,
            opgpu_gcn_spirv::image::SampleType::FloatBounded
        );
        assert_eq!(
            routes[&(c.sites[0], 0, 1)].1,
            opgpu_gcn_spirv::image::SampleType::NativeFloat
        );
        assert_eq!(textures[0].data.allocation, textures[1].data.allocation);
        assert_eq!(
            textures[0].data.format,
            opgpu_vulkan::texture_format(32, 4, 7).unwrap()
        );
        assert_eq!(
            textures[1].data.format,
            opgpu_vulkan::texture_format(32, 4, 7).unwrap()
        );
        let mut a = abi()
            .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
            .with_native_images(routes);
        let compiled = build(&c.code, &mut a);
        assert_eq!(compiled.shape.lowering.native_samples, 1);
        assert_eq!(compiled.shape.lowering.hybrid_samples, 1);
    }
}

#[test]
fn legacy_anisotropy_stays_native_when_only_converted_float_is_filterable() {
    let mut c = case("image_sample", 8, 0, 2, false, 0, [0.25, 0.75]);
    let mut sampler = c.bindings.samplers[0].words();
    sampler[0] |= 1 << 9 | 1 << 21;
    sampler[2] = 3 << 20 | 3 << 22;
    c.bindings.samplers[0] = Sampler::new(sampler).unwrap();
    let expanded = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
    let (routes, textures, reasons) = plan_supported(&c, false, |f, _, _, _| f == expanded);
    assert!(reasons.is_empty());
    assert_eq!(textures[0].data.format, expanded);
    assert_eq!(
        routes[&(c.sites[0], 0, 0)].1,
        opgpu_gcn_spirv::image::SampleType::NativeFloat
    );
    assert_eq!(textures[0].sampler.max_anisotropy, 2);
    let mut a = abi()
        .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
        .with_native_images(routes);
    let compiled = build(&c.code, &mut a);
    assert_eq!(compiled.shape.lowering.native_samples, 1);
    assert_eq!(compiled.shape.lowering.hybrid_samples, 0);
    assert_eq!(compiled.shape.lowering.software_samples, 0);
}

#[test]
fn native_and_hybrid_sites_use_separate_formats_for_the_same_guest_resource() {
    let mut c = sized_case(8, 0, 4, 4096, 4096);
    let mut sampler = c.bindings.samplers[0].words();
    sampler[0] = (sampler[0] & !63) | 3 | 3 << 3;
    c.bindings.samplers.push(Sampler::new(sampler).unwrap());
    let (routes, textures, reasons) = plan(&c, false);
    assert!(reasons.is_empty());
    assert_eq!(textures.len(), 2);
    assert_eq!(
        textures[0].data.format,
        opgpu_vulkan::texture_format(8, 4, 0).unwrap()
    );
    assert_eq!(
        textures[1].data.format,
        opgpu_vulkan::texture_format(8, 4, 4).unwrap()
    );
    assert_ne!(textures[0].data.allocation, textures[1].data.allocation);
    let mut a = abi()
        .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
        .with_native_images(routes);
    let compiled = build(&c.code, &mut a);
    assert_eq!(compiled.shape.lowering.native_samples, 1);
    assert_eq!(compiled.shape.lowering.hybrid_samples, 1);
    assert_eq!(compiled.shape.lowering.software_samples, 0);
    assert_eq!(
        compiled
            .shape
            .lowering
            .hybrid_reasons
            .count(NativeReason::AddressMode),
        1
    );
}

fn image_op_count(words: &[u32], op: opgpu_gcn_spirv::rspirv::spirv::Op) -> usize {
    let module = opgpu_gcn_spirv::rspirv::dr::load_words(words).unwrap();
    module
        .functions
        .iter()
        .flat_map(|f| &f.blocks)
        .flat_map(|b| &b.instructions)
        .filter(|i| i.class.opcode == op)
        .count()
}

#[test]
fn fitting_formats_keep_exact_expanded_filtering_without_compact_native_sites() {
    use opgpu_gcn_spirv::{image::SampleType, rspirv::spirv::Op};
    let mut cases = 0;
    for bits in [8, 16, 32] {
        for number in [0, 1, 4, 5, 7] {
            if (bits == 32 && matches!(number, 0 | 1)) || (bits == 8 && number == 7) {
                continue;
            }
            for channels in [1, 2, 4] {
                for linear in [false, true] {
                    if linear && !matches!(number, 0 | 1) {
                        continue;
                    }
                    let mut c = sized_case(bits, number, channels, 64, 64);
                    if !linear {
                        let mut sampler = c.bindings.samplers[0].words();
                        sampler[2] &= !(15 << 20);
                        c.bindings.samplers[0] = Sampler::new(sampler).unwrap();
                    }
                    let (compiled, _, textures) = compile_case(&c, true);
                    let (routes, _, reasons) = plan(&c, false);
                    assert!(reasons.is_empty());
                    let expected = match number {
                        4 | 5 if channels == 4 => SampleType::Raw,
                        4 | 5 => SampleType::Uint,
                        _ => SampleType::FloatBounded,
                    };
                    assert_eq!(routes[&(c.sites[0], 0, 0)].1, expected);
                    assert_eq!(
                        textures[0].data.format,
                        opgpu_vulkan::texture_format(
                            if matches!(number, 4 | 5) { bits } else { 32 },
                            4,
                            if matches!(number, 4 | 5) { 4 } else { 7 }
                        )
                        .unwrap()
                    );
                    assert!(!textures[0].sampler.linear);
                    assert_eq!(compiled.shape.lowering.compact_native_sites, 0);
                    assert_eq!(compiled.shape.lowering.native_samples, 0);
                    assert_eq!(compiled.shape.lowering.hybrid_samples, 1);
                    assert_eq!(compiled.shape.lowering.software_samples, 0);
                    assert_eq!(
                        image_op_count(&compiled.words, Op::ImageSampleExplicitLod),
                        0
                    );
                    assert!(
                        image_op_count(&compiled.words, Op::ImageFetch)
                            + image_op_count(&compiled.words, Op::ImageGather)
                            > 0
                    );
                    eprintln!("synthetic_native bits={bits} number={number} channels={channels} linear={linear} native=0 compact_native=0 hybrid=1 software=0 spirv_bytes={}", compiled.words.len()*4);
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 48);
}

#[test]
fn device_filter_rejection_uses_compact_hybrid_without_reclassifying_native() {
    use opgpu_gcn_spirv::{image::SampleType, rspirv::spirv::Op};
    let c = sized_case(8, 0, 4, 64, 64);
    let native_format = opgpu_vulkan::texture_format(8, 4, 0).unwrap();
    let raw_format = opgpu_vulkan::texture_format(8, 4, 4).unwrap();
    let (routes, textures, reasons) = plan_supported(&c, false, |format, linear, _, _| {
        format == raw_format || (format == native_format && !linear)
    });
    assert_eq!(routes[&(c.sites[0], 0, 0)].1, SampleType::Raw);
    assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::DeviceCapability);
    assert_eq!(textures[0].data.format, raw_format);
    assert!(!textures[0].sampler.linear);
    let mut a = abi()
        .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
        .with_native_images(routes)
        .with_native_reasons(reasons);
    let compiled = build(&c.code, &mut a);
    assert_eq!(compiled.shape.lowering.native_samples, 0);
    assert_eq!(compiled.shape.lowering.hybrid_samples, 1);
    assert_eq!(
        compiled
            .shape
            .lowering
            .hybrid_reasons
            .count(NativeReason::DeviceCapability),
        1
    );
    assert_eq!(
        image_op_count(&compiled.words, Op::ImageSampleExplicitLod),
        0
    );
    assert!(image_op_count(&compiled.words, Op::ImageGather) > 0);
    assert_eq!(compare_pixels(&c, &textures[0].data), 14);
}

#[test]
fn compact_gpu_transfer_retains_only_the_admitted_base_mip() {
    let c = case("image_sample_lz", 8, 0, 2, false, 2, [0.25, 0.75]);
    let (routes, textures, reasons) = plan(&c, true);
    assert_eq!(routes.len(), 1);
    assert!(reasons.is_empty());
    let tiled = textures[0].data.tiled.as_ref().unwrap();
    assert!(c.raw.len() > tiled.bytes.len());
    assert_eq!(tiled.bytes.len(), tiled.plan.tiled_bytes());
    assert_eq!(tiled.bytes.as_ref(), &c.raw[..tiled.plan.tiled_bytes()]);
}

#[test]
fn packed_fixture_exports_match_cpu_samples_in_bgra_readback_order() {
    use opgpu_gcn::interp::{self, Env, Images, MemFault, Memory, Wave};
    struct NoMemory;
    impl Memory for NoMemory {
        fn read(&mut self, _: u64, _: &mut [u8]) -> Result<(), MemFault> {
            Err(MemFault)
        }
        fn write(&mut self, _: u64, _: &[u8]) -> Result<(), MemFault> {
            Err(MemFault)
        }
    }
    struct Unit<'a>(Pixels<'a>);
    impl Images for Unit<'_> {
        fn image(&mut self, q: &ImageRequest) -> Result<[u32; 4], &'static str> {
            let expected = request(self.0.case, [0.25, 0.75]);
            assert_eq!(q.resource, expected.resource);
            assert_eq!(q.sampler, expected.sampler);
            assert_eq!(q.addr, expected.addr);
            texture::sample(&mut self.0, q)
        }
    }
    let mut cases = 0;
    for bits in [8, 16, 32] {
        for number in [0, 1, 2, 3, 6, 7] {
            if (bits == 8 && number == 7) || (bits == 32 && number != 7) {
                continue;
            }
            for channels in [1, 2, 4] {
                let mut c = sized_case(bits, number, channels, 64, 64);
                pack_result_bits(&mut c);
                let q = request(&c, [0.25, 0.75]);
                let mut unit = Unit(Pixels {
                    case: &c,
                    native: None,
                });
                let sample = texture::sample(&mut unit.0, &q).unwrap()[0];
                let mode = abi().launch.rsrc1;
                let mut wave = Wave {
                    exec: 1,
                    sgprs: 32,
                    vgprs: 32,
                    mode: u32::from(mode.float_mode)
                        | u32::from(mode.dx10_clamp) << 8
                        | u32::from(mode.ieee_mode) << 9,
                    ..Wave::default()
                };
                wave.sgpr[..8].copy_from_slice(&q.resource);
                wave.sgpr[8..12].copy_from_slice(&q.sampler.unwrap());
                let program = Program::build(&c.code, Kind::Shader).unwrap();
                let out = interp::run(
                    &mut wave,
                    &program,
                    &mut Env {
                        code_va: 0x4000,
                        subroutines: &BTreeMap::new(),
                        memory: &mut NoMemory,
                        images: Some(&mut unit),
                        max_instructions: 1000,
                        memtime: 0,
                    },
                )
                .unwrap();
                assert_eq!(out.exports.len(), 1);
                let rgba = out.exports[0].data[0]
                    .map(|v| (f32::from_bits(v) * 255.).round_ties_even() as u8);
                assert_eq!(
                    rgba,
                    sample.to_le_bytes(),
                    "packing bits={bits} number={number} channels={channels}"
                );
                let bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
                assert_eq!(bgra, packed_bgra(sample));
                if bits == 8 && number == 0 && channels == 1 {
                    assert_ne!(
                        rgba, bgra,
                        "regression must expose the original channel-order error"
                    );
                    eprintln!("synthetic_packed_fixture bits={bits} number={number} channels={channels} sample_bits={sample:08x} export_rgba={rgba:02x?} readback_bgra={bgra:02x?}");
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 36);
}

#[test]
fn readback_failure_identifies_first_pixel_and_format() {
    let c = sized_case(8, 0, 1, 64, 64);
    let expected = packed_bgra(0x3ec3c3c4);
    let mut actual = expected.repeat(64 * 64);
    assert_readback(&c, &actual, &expected, "software GPU / CPU");
    actual[(5 * 64 + 17) * 4] ^= 1;
    actual[(6 * 64 + 2) * 4] ^= 1;
    let error =
        std::panic::catch_unwind(|| assert_readback(&c, &actual, &expected, "software GPU / CPU"))
            .expect_err("one changed bit must fail the comparison");
    let message = error.downcast_ref::<String>().unwrap();
    for field in [
        "software GPU / CPU",
        "data_format=1 num_format=0 bits=8 channels=1",
        "first differing pixel x=17 y=5",
        "actual_bgra=[c2, c3, c4, 3e]",
        "expected_bgra=[c3, c3, c4, 3e]",
    ] {
        assert!(
            message.contains(field),
            "missing diagnostic {field}: {message}"
        );
    }
    // The hybrid/software path uses the same strict assertion on full images.
    let expected_image = expected.repeat(64 * 64);
    assert!(std::panic::catch_unwind(|| {
        assert_readback(&c, &actual, &expected_image, "hybrid GPU / software GPU")
    })
    .is_err());
}

#[test]
#[ignore = "requires Vulkan; authored 4096x4096 native UNORM atlas hardware/software pixel differential"]
fn large_atlas_gpu_pixels_match_software_for_cpu_and_gpu_detiling() {
    let gpu = opgpu_vulkan::Vk::new().expect("Vulkan for authored atlas differential");
    gpu.set_deferred(true);
    let mut c = sized_case(8, 0, 4, 4096, 4096);
    // Native normalized sampling follows the hardware format's precision.
    // Use a known constant colour to check every stored pixel exactly without
    // confusing FP32 arithmetic rounding with the format/storage regression.
    for pixel in c.raw.chunks_exact_mut(4) {
        pixel.copy_from_slice(&[128, 64, 32, 255]);
    }
    let software = render_pixels(&gpu, &c, false);
    let q = request(&c, [0.25, 0.75]);
    let rgba = texture::sample(
        &mut Pixels {
            case: &c,
            native: None,
        },
        &q,
    )
    .unwrap()
    .map(|v| (f32::from_bits(v).clamp(0., 1.) * 255.).round_ties_even() as u8);
    let expected = [rgba[2], rgba[1], rgba[0], rgba[3]];
    assert_readback(&c, &software, &expected, "software GPU / CPU");
    for gpu_tiling in [false, true] {
        let start = std::time::Instant::now();
        let hybrid = render_pixels_tiling(&gpu, &c, true, gpu_tiling);
        assert_readback(
            &c,
            &hybrid,
            &software,
            &format!("hybrid GPU / software GPU gpu_tiling={gpu_tiling}"),
        );
        eprintln!(
            "synthetic_atlas_gpu gpu_tiling={gpu_tiling} render_wall_us={}",
            start.elapsed().as_micros()
        );
    }
}

#[test]
#[ignore = "requires Vulkan; authored compact R/RG/RGBA integer-bit views against software pixels"]
fn compact_formats_gpu_pixels_match_software() {
    let gpu = opgpu_vulkan::Vk::new().expect("Vulkan for authored compact format differential");
    gpu.set_deferred(true);
    for bits in [8, 16, 32] {
        for number in [0, 1, 2, 3, 6, 7] {
            if (bits == 8 && number == 7) || (bits == 32 && number != 7) {
                continue;
            }
            for components in [1, 2, 4] {
                let mut c = sized_case(bits, number, components, 64, 64);
                pack_result_bits(&mut c);
                let software = render_pixels(&gpu, &c, false);
                let q = request(&c, [0.25, 0.75]);
                let expected = packed_bgra(
                    texture::sample(
                        &mut Pixels {
                            case: &c,
                            native: None,
                        },
                        &q,
                    )
                    .unwrap()[0],
                );
                assert_readback(&c, &software, &expected, "software GPU / CPU");
                for gpu_tiling in [false, true] {
                    assert_readback(
                        &c,
                        &render_pixels_supported(&gpu, &c, true, gpu_tiling, |f, _, _, _| {
                            f == opgpu_vulkan::texture_format(
                                bits,
                                components,
                                if number == 7 { 7 } else { 4 },
                            )
                            .unwrap()
                        }),
                        &software,
                        &format!("hybrid GPU / software GPU gpu_tiling={gpu_tiling}"),
                    );
                }
            }
        }
    }
}

// Only this assertion admits the supervisor's compact-native precision exception.
fn assert_compact_native_readback(c: &Case, actual: &[u8], software: &[u8]) {
    assert_eq!(actual.len(), software.len());
    assert_eq!(actual.len(), 64 * 64 * 4);
    if let Some((index, (got, want))) = actual
        .chunks_exact(4)
        .zip(software.chunks_exact(4))
        .enumerate()
        .find(|(_, (got, want))| got.iter().zip(want.iter()).any(|(a, b)| a.abs_diff(*b) > 1))
    {
        let d = c.bindings.resources[0].descriptor();
        panic!("compact-native tolerance=1 data_format={} num_format={} channels={} first differing pixel x={} y={} actual_bgra={got:?} software_bgra={want:?}", d.data_format(), d.num_format(), c.bindings.resources[0].component_layout().1, index % 64, index / 64);
    }
}

#[test]
fn compact_native_tolerance_is_explicit_and_limited_to_one_lsb() {
    let c = sized_case(8, 0, 4, 64, 64);
    let software = [128, 64, 32, 255].repeat(64 * 64);
    let mut actual = software.clone();
    actual[17 * 4] += 1;
    assert_compact_native_readback(&c, &actual, &software);
    assert!(std::panic::catch_unwind(|| assert_readback(
        &c,
        &actual,
        &software,
        "exact fitting image"
    ))
    .is_err());
    actual[17 * 4] += 1;
    let error = std::panic::catch_unwind(|| assert_compact_native_readback(&c, &actual, &software))
        .expect_err("two LSB must fail");
    let message = error.downcast_ref::<String>().unwrap();
    assert!(message.contains("tolerance=1") && message.contains("x=17 y=0"));
}

#[test]
#[ignore = "requires Vulkan; compact native over-budget UNORM filtering differs by at most 1 LSB/channel"]
fn compact_native_atlas_pixels_match_software_within_one_lsb() {
    let gpu = opgpu_vulkan::Vk::new().expect("Vulkan for compact-native precision differential");
    gpu.set_deferred(true);
    let mut c = sized_case(8, 0, 4, 4096, 4096);
    for xy in [[0.25f32, 0.75], [0.12345, 0.54321], [0.9999, 0.0001]] {
        c.code[1] = xy[0].to_bits();
        c.code[3] = xy[1].to_bits();
        let (compiled, _, _) = compile_case(&c, true);
        assert_eq!(compiled.shape.lowering.native_samples, 1);
        assert_eq!(compiled.shape.lowering.compact_native_sites, 1);
        assert_eq!(compiled.shape.lowering.hybrid_samples, 0);
        let software = render_pixels(&gpu, &c, false);
        for gpu_tiling in [false, true] {
            let native = render_pixels_tiling(&gpu, &c, true, gpu_tiling);
            assert_compact_native_readback(&c, &native, &software);
        }
    }
}

fn border_case(
    bits: u32,
    number: u32,
    channels: u32,
    linear: bool,
    border: u32,
    xy: [f32; 2],
) -> Case {
    let mut c = sized_case(bits, number, channels, 64, 64);
    c.code[1] = xy[0].to_bits();
    c.code[3] = xy[1].to_bits();
    let mut words = c.bindings.samplers[0].words();
    words[0] = (words[0] & !63) | 6 | 6 << 3;
    words[2] = (words[2] & !(15 << 20)) | u32::from(linear) << 20 | u32::from(linear) << 22;
    words[3] = border << 30;
    c.bindings.samplers[0] = Sampler::new(words).unwrap();
    c
}

#[test]
fn border_colours_override_missing_components_for_all_admitted_formats() {
    use opgpu_gcn_spirv::rspirv::spirv::Op;
    let mut comparisons = 0;
    for bits in [8, 16, 32] {
        for number in 0..=7 {
            if (bits == 8 && number == 7) || (bits == 32 && !matches!(number, 4 | 5 | 7)) {
                continue;
            }
            for channels in [1, 2, 4] {
                for linear in [false, true] {
                    if linear && matches!(number, 4 | 5) {
                        continue;
                    }
                    for border in 0..3 {
                        let c = border_case(bits, number, channels, linear, border, [-0.25, 1.125]);
                        let raw_format = opgpu_vulkan::texture_format(
                            bits,
                            channels,
                            if number == 7 { 7 } else { 4 },
                        )
                        .unwrap();
                        let (routes, textures, _) =
                            plan_supported(&c, false, |f, _, _, _| f == raw_format);
                        let mut a = abi()
                            .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
                            .with_native_images(routes);
                        let compiled = build(&c.code, &mut a);
                        assert_eq!(compiled.shape.lowering.native_samples, 0);
                        assert_eq!(compiled.shape.lowering.compact_native_sites, 0);
                        assert_eq!(compiled.shape.lowering.hybrid_samples, 1);
                        assert_eq!(
                            image_op_count(&compiled.words, Op::ImageGather),
                            0,
                            "border taps must use explicit GCN border selection"
                        );
                        assert!(image_op_count(&compiled.words, Op::ImageFetch) > 0);
                        let one = if matches!(number, 4 | 5) {
                            1
                        } else {
                            1f32.to_bits()
                        };
                        let expected = std::array::from_fn(|k| {
                            if border == 2 || (border == 1 && k == 3) {
                                one
                            } else {
                                0
                            }
                        });
                        for xy in [[-0.25, 1.125], [0., 0.], [0.5, 0.5]] {
                            let q = request(&c, xy);
                            let software = texture::sample(
                                &mut Pixels {
                                    case: &c,
                                    native: None,
                                },
                                &q,
                            )
                            .unwrap();
                            let hybrid = texture::sample(
                                &mut Pixels {
                                    case: &c,
                                    native: Some(&textures[0].data),
                                },
                                &q,
                            )
                            .unwrap();
                            assert_eq!(hybrid, software, "bits={bits} number={number} channels={channels} linear={linear} border={border} xy={xy:?}");
                            if xy == [-0.25, 1.125] {
                                assert_eq!(hybrid, expected);
                            }
                            comparisons += 1;
                        }
                    }
                }
            }
        }
    }
    eprintln!("synthetic_border cpu_exact_pixel_comparisons={comparisons}");
}

#[test]
fn compact_native_is_budget_only_and_stats_count_cached_selections() {
    for (height, compact) in [(1024, false), (1025, true)] {
        let c = sized_case(8, 0, 4, 4096, height);
        let (maps, pages) = mapped(&c);
        let program = Program::build(&c.code, Kind::Shader).unwrap();
        let images = BTreeMap::from([(c.sites[0], c.bindings.clone())]);
        let mut cache = crate::native_textures::Cache::default();
        for selections in 1..=2 {
            let (routes, textures, reasons) = cache.plan_imported_with_reasons(
                &images,
                &program,
                &maps,
                &pages,
                1,
                |_, _, _, _| true,
                None,
            );
            assert!(reasons.is_empty());
            assert_eq!(
                cache.stats.compact_native_sites,
                if compact { selections } else { 0 }
            );
            assert_eq!(cache.stats.native_sites, selections);
            assert_eq!(
                textures[0].data.format,
                opgpu_vulkan::texture_format(
                    if compact { 8 } else { 32 },
                    4,
                    if compact { 0 } else { 7 }
                )
                .unwrap()
            );
            assert_eq!(
                routes[&(c.sites[0], 0, 0)].1,
                if compact {
                    opgpu_gcn_spirv::image::SampleType::CompactNativeFloat
                } else {
                    opgpu_gcn_spirv::image::SampleType::FloatBounded
                }
            );
        }
        assert_eq!(cache.stats.generation_hits, 1);
    }
    // An over-budget R/RG image must still apply the exact border after its
    // missing-channel defaults, rather than relying on compact hardware alpha.
    for channels in [1, 2] {
        let mut c = sized_case(8, 0, channels, 4096, 1025);
        let mut words = c.bindings.samplers[0].words();
        words[0] = (words[0] & !63) | 6 | 6 << 3;
        c.bindings.samplers[0] = Sampler::new(words).unwrap();
        let (compiled, _, textures) = compile_case(&c, true);
        assert_eq!(compiled.shape.lowering.native_samples, 0);
        assert_eq!(compiled.shape.lowering.compact_native_sites, 0);
        assert_eq!(compiled.shape.lowering.hybrid_samples, 1);
        assert_eq!(
            textures[0].data.format,
            opgpu_vulkan::texture_format(8, channels, 4).unwrap()
        );
    }
}

fn anisotropic_border_atlas(channels: u32, border: u32, height: u32) -> Case {
    let mut c = sized_case(8, 0, channels, 4096, height);
    c.name = "image_sample";
    let op = opcodes::MIMG.iter().find(|(_, n)| *n == c.name).unwrap().0 as u32;
    c.code[c.sites[0]] = 0xf000_0000 | op << 18 | 15 << 8;
    c.code[1] = (-0.5f32).to_bits();
    c.code[3] = 0.5f32.to_bits();
    let mut words = c.bindings.samplers[0].words();
    words[0] = (words[0] & !63) | 6 | 6 << 3 | 1 << 9 | 1 << 21;
    words[2] = 3 << 20 | 3 << 22;
    words[3] = border << 30;
    c.bindings.samplers[0] = Sampler::new(words).unwrap();
    c
}

#[test]
fn over_budget_anisotropic_border_atlas_keeps_expanded_or_refuses() {
    use opgpu_gcn_spirv::image::{hardware_sampling_reason, SampleType};
    for channels in [1, 2] {
        for border in [0, 2] {
            let mut c = anisotropic_border_atlas(channels, border, 1025);
            let program = Program::build(&c.code, Kind::Shader).unwrap();
            let instruction = &program
                .insts
                .iter()
                .find(|(o, _)| *o == c.sites[0])
                .unwrap()
                .1;
            assert!(native_format_reason(
                instruction,
                &c.bindings.resources[0],
                Some(&c.bindings.samplers[0])
            )
            .is_ok());
            assert_eq!(
                texture::Sampler::anisotropy(c.bindings.samplers[0].words()).unwrap(),
                2
            );
            assert_eq!(
                hardware_sampling_reason(
                    instruction,
                    &c.bindings.resources[0],
                    Some(&c.bindings.samplers[0])
                ),
                Some(NativeReason::ExactFiltering)
            );

            // Every tap is outside the image, so the border is independent of
            // the anisotropic kernel. The CPU oracle supports ordinary filtering.
            let expected = [if border == 2 { 1f32.to_bits() } else { 0 }; 4];
            let mut q = request(&c, [-0.5, 0.5]);
            q.sampler.as_mut().unwrap()[0] &= !(7 << 9);
            assert_eq!(
                texture::sample(
                    &mut Pixels {
                        case: &c,
                        native: None
                    },
                    &q
                )
                .unwrap(),
                expected
            );

            for gpu_tiling in [false, true] {
                let (routes, textures, reasons) = plan(&c, gpu_tiling);
                assert!(routes.is_empty());
                assert!(textures.is_empty());
                assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::TextureBudget);
                let mut a = abi()
                    .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
                    .with_native_images(routes)
                    .with_native_reasons(reasons);
                let error = opgpu_gcn_spirv::compile(&program, &mut a).unwrap_err();
                assert_eq!(
                    error.reason(),
                    "sampler anisotropy requires a supported native route (native_texture_budget)"
                );
            }

            // At the budget boundary, the same sampler keeps expanded storage.
            c = anisotropic_border_atlas(channels, border, 1024);
            let (routes, textures, reasons) = plan(&c, true);
            assert!(reasons.is_empty());
            assert_eq!(routes[&(c.sites[0], 0, 0)].1, SampleType::NativeFloat);
            assert_eq!(
                textures[0].data.format,
                opgpu_vulkan::texture_format(32, 4, 7).unwrap()
            );
            assert_eq!(textures[0].sampler.address, [6, 6, 2]);
            assert_eq!(textures[0].sampler.border, border);
            assert_eq!(textures[0].sampler.max_anisotropy, 2);
            check_sample_bits(&mut c, expected);
            let (compiled, _, _) = compile_case_tiling(&c, true, true);
            assert_eq!(compiled.shape.lowering.native_samples, 1);
            assert_eq!(compiled.shape.lowering.compact_native_sites, 0);
        }
    }
}

#[test]
fn over_budget_non_unorm_atlas_reports_texture_budget() {
    use opgpu_gcn_spirv::image::SampleType;
    for (bits, number, channels, sample_type) in [
        (8, 1, 4, SampleType::Raw),
        (16, 7, 2, SampleType::FloatBounded),
        (16, 4, 1, SampleType::Raw),
    ] {
        let mut c = sized_case(
            bits,
            number,
            channels,
            4096,
            if number == 4 { 2049 } else { 1025 },
        );
        // Point sampling is admitted for every number format in this table.
        let mut words = c.bindings.samplers[0].words();
        words[2] = 0;
        c.bindings.samplers[0] = Sampler::new(words).unwrap();
        for gpu_tiling in [false, true] {
            let (routes, textures, reasons) = plan(&c, gpu_tiling);
            assert_eq!(routes[&(c.sites[0], 0, 0)].1, sample_type);
            assert_eq!(reasons.len(), 1);
            assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::TextureBudget);
            assert_eq!(
                textures[0].data.format,
                opgpu_vulkan::texture_format(bits, channels, if number == 7 { 7 } else { 4 })
                    .unwrap()
            );
            let mut a = abi()
                .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
                .with_native_images(routes)
                .with_native_reasons(reasons);
            let compiled = build(&c.code, &mut a);
            assert_eq!(compiled.shape.lowering.hybrid_samples, 1);
            assert_eq!(
                compiled
                    .shape
                    .lowering
                    .hybrid_reasons
                    .count(NativeReason::TextureBudget),
                1
            );
            assert_eq!(
                compiled
                    .shape
                    .lowering
                    .hybrid_reasons
                    .count(NativeReason::DeviceCapability),
                0
            );
            let record = opgpu_vulkan::PipelineCompilation {
                ordinal: 1,
                compile_us: 0,
                success: true,
                shaders: vec![opgpu_vulkan::PipelineShaderInput {
                    module_id: 1,
                    stage: 16,
                    spirv_bytes: compiled.words.len() * 4,
                    spirv_fingerprint: fingerprint(&compiled.words),
                }],
            };
            let lines = pipeline_shape_lines(
                0x1234,
                &record,
                &[StageShape {
                    stage: 16,
                    words: &compiled.words,
                    shape: compiled.shape,
                }],
            );
            assert!(lines[0].contains("hybrid_reasons={TextureBudget: 1}"));
        }
    }
}

#[test]
#[ignore = "requires Vulkan; over-budget anisotropic R/RG borders with exact all-channel comparison"]
fn over_budget_anisotropic_border_atlas_pixels_match_all_channels() {
    let gpu = opgpu_vulkan::Vk::new().expect("Vulkan for anisotropic atlas borders");
    gpu.set_deferred(true);
    for channels in [1, 2] {
        for border in [0, 2] {
            let c = anisotropic_border_atlas(channels, border, 1025);
            for gpu_tiling in [false, true] {
                let (routes, textures, reasons) = plan(&c, gpu_tiling);
                assert!(routes.is_empty());
                assert!(textures.is_empty());
                assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::TextureBudget);
            }
            // Over-budget anisotropy is refused; render the admitted boundary
            // case to check expanded border replacement in all four words.
            let mut c = anisotropic_border_atlas(channels, border, 1024);
            let expected = [if border == 2 { 1f32.to_bits() } else { 0 }; 4];
            check_sample_bits(&mut c, expected);
            let pixels = render_pixels_tiling(&gpu, &c, true, true);
            assert_readback(
                &c,
                &pixels,
                &[0; 4],
                &format!("anisotropic border={border}"),
            );
        }
    }
}

// Compare all four raw sample words before exporting the mismatch bit mask.
// This keeps integer 1 and float 1.0 distinct and cannot hide errors by UNORM
// saturation (in particular alpha=1 in place of transparent border alpha=0).
fn check_sample_bits(c: &mut Case, expected: [u32; 4]) {
    let op2 = |name| opcodes::VOP2.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
    let op1 = |name| opcodes::VOP1.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
    let mut code = Vec::new();
    for (ch, bits) in expected.into_iter().enumerate() {
        let ch = ch as u32;
        code.extend([
            op2("v_xor_b32") << 25 | (8 + ch) << 17 | (4 + ch) << 9 | 255,
            bits,
        ]);
    }
    code.push(0x7e00_0000 | 4 << 17 | op1("v_mov_b32") << 9 | 264);
    for ch in 1..4 {
        code.push(op2("v_or_b32") << 25 | 4 << 17 | (8 + ch) << 9 | 260);
    }
    c.code.splice(c.code.len() - 3..c.code.len() - 3, code);
    pack_result_bits(c);
}

#[test]
#[ignore = "requires Vulkan; exact compact-hybrid R/RG/RGBA borders, all admitted formats and standard borders"]
fn compact_hybrid_border_pixels_match_software_and_cpu() {
    let gpu = opgpu_vulkan::Vk::new().expect("Vulkan for compact hybrid borders");
    gpu.set_deferred(true);
    for bits in [8, 16, 32] {
        for number in 0..=7 {
            if (bits == 8 && number == 7) || (bits == 32 && !matches!(number, 4 | 5 | 7)) {
                continue;
            }
            for channels in [1, 2, 4] {
                for linear in [false, true] {
                    if linear && matches!(number, 4 | 5) {
                        continue;
                    }
                    for border in 0..3 {
                        let mut c =
                            border_case(bits, number, channels, linear, border, [-0.25, 1.125]);
                        let raw_format = opgpu_vulkan::texture_format(
                            bits,
                            channels,
                            if number == 7 { 7 } else { 4 },
                        )
                        .unwrap();
                        let q = request(&c, [-0.25, 1.125]);
                        let expected = texture::sample(
                            &mut Pixels {
                                case: &c,
                                native: None,
                            },
                            &q,
                        )
                        .unwrap();
                        check_sample_bits(&mut c, expected);
                        let software = render_pixels(&gpu, &c, false);
                        assert_readback(
                            &c,
                            &software,
                            &[0; 4],
                            &format!("software border={border} linear={linear}"),
                        );
                        for gpu_tiling in [false, true] {
                            let hybrid = render_pixels_supported(
                                &gpu,
                                &c,
                                true,
                                gpu_tiling,
                                |f, _, _, _| f == raw_format,
                            );
                            assert_readback(&c, &hybrid, &software, &format!("compact hybrid border={border} linear={linear} gpu_tiling={gpu_tiling}"));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn border_bit_check_fixture_detects_a_missing_alpha_override_on_cpu() {
    use opgpu_gcn::interp::{self, Env, Images, MemFault, Memory, Wave};
    struct NoMemory;
    impl Memory for NoMemory {
        fn read(&mut self, _: u64, _: &mut [u8]) -> Result<(), MemFault> {
            Err(MemFault)
        }
        fn write(&mut self, _: u64, _: &[u8]) -> Result<(), MemFault> {
            Err(MemFault)
        }
    }
    struct Unit<'a>(Pixels<'a>);
    impl Images for Unit<'_> {
        fn image(&mut self, q: &ImageRequest) -> Result<[u32; 4], &'static str> {
            texture::sample(&mut self.0, q)
        }
    }
    for wrong_alpha in [false, true] {
        let mut c = border_case(8, 0, 1, false, 0, [-0.25, 1.125]);
        check_sample_bits(
            &mut c,
            [0, 0, 0, if wrong_alpha { 1f32.to_bits() } else { 0 }],
        );
        let mode = abi().launch.rsrc1;
        let mut wave = Wave {
            exec: 1,
            sgprs: 32,
            vgprs: 32,
            mode: u32::from(mode.float_mode)
                | u32::from(mode.dx10_clamp) << 8
                | u32::from(mode.ieee_mode) << 9,
            ..Wave::default()
        };
        wave.sgpr[..8].copy_from_slice(c.bindings.resources[0].words());
        wave.sgpr[8..12].copy_from_slice(&c.bindings.samplers[0].words());
        let program = Program::build(&c.code, Kind::Shader).unwrap();
        let out = interp::run(
            &mut wave,
            &program,
            &mut Env {
                code_va: 0x4000,
                subroutines: &BTreeMap::new(),
                memory: &mut NoMemory,
                images: Some(&mut Unit(Pixels {
                    case: &c,
                    native: None,
                })),
                max_instructions: 1000,
                memtime: 0,
            },
        )
        .unwrap();
        let rgba =
            out.exports[0].data[0].map(|v| (f32::from_bits(v) * 255.).round_ties_even() as u8);
        assert_eq!(
            rgba == [0; 4],
            !wrong_alpha,
            "the strict GPU fixture must detect a one-word alpha error"
        );
        let (compiled, _, _) = compile_case(&c, true);
        assert_eq!(compiled.shape.lowering.hybrid_samples, 1);
    }
}
