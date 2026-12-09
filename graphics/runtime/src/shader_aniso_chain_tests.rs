// SPDX-License-Identifier: BSD-2-Clause
//! Anisotropic samples of plain (unpacked) mip chains (S35 ln25,
//! docs/research/s35-aniso-route.md). Authored texels only; no capture input.
use super::*;

/// (DATA_FORMAT, NUM_FORMAT): 8_8_8_8 UNORM and 16 FLOAT, the two plain
/// mip-chain formats in the LN ln25 descriptor inventory.
const FORMATS: [(u32, u32); 2] = [(10, 0), (2, 7)];

/// Raw component `k` of texel (x, y) of `level`: distinct per level, finite
/// normal halves for FLOAT.
fn texel_bits(bits: u32, number: u32, level: u32, x: u32, y: u32, k: u32) -> u32 {
    let n = level * 61 + x * 13 + y * 7 + k * 29;
    if number == 7 {
        0x3c00 | (n & 0x3ff)
    } else {
        n & ((1 << bits) - 1)
    }
}

/// Author every level of `t` with `texel_bits` at its tiled address.
fn plain_case(name: &'static str, t: [u32; 8], samplers: &[[u32; 4]], addr: &[u32]) -> Case {
    let r = Resource::new(&t).unwrap();
    assert!(r.host_format().is_none() && !r.shaped());
    let d = r.descriptor();
    let (bits, components) = r.component_layout();
    let width = bits as usize / 8;
    let mut raw = vec![0u8; r.surface().bytes as usize];
    for l in &r.surface().levels {
        for y in 0..(d.height() >> l.level).max(1) {
            for x in 0..(d.width() >> l.level).max(1) {
                for k in 0..components {
                    let v = texel_bits(bits, d.num_format(), l.level, x, y, k);
                    let at =
                        l.offset as usize + l.layout.offset(x, y, 0) as usize + k as usize * width;
                    raw[at..at + width].copy_from_slice(&v.to_le_bytes()[..width]);
                }
            }
        }
    }
    let mut code = initial();
    for (i, &v) in addr.iter().enumerate() {
        code[i * 2..i * 2 + 2].copy_from_slice(&mov(i as u32, v));
    }
    let site = code.len();
    let op = opcodes::MIMG.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
    code.extend([0xf000_0000 | op << 18 | 15 << 8, 4 << 8 | 2 << 21]);
    Case {
        code: finish(code),
        sites: vec![site],
        bindings: Bindings {
            resources: vec![r],
            samplers: samplers.iter().map(|&s| Sampler::new(s).unwrap()).collect(),
        },
        raw,
        name,
    }
}

/// The RGBA32F chain the host image must receive: GCN's exact conversion of
/// every texel, missing components zero and missing alpha one.
fn expanded_chain(t: &[u32; 8]) -> Vec<u8> {
    let r = Resource::new(t).unwrap();
    let d = r.descriptor();
    let (bits, components) = r.component_layout();
    let mut out = Vec::new();
    for level in 0..=d.last_level() {
        for y in 0..(d.height() >> level).max(1) {
            for x in 0..(d.width() >> level).max(1) {
                let mut texel = [0, 0, 0, 1f32.to_bits()];
                for k in 0..components {
                    let v = texel_bits(bits, d.num_format(), level, x, y, k);
                    texel[k as usize] = texture::component(v, bits, d.num_format() as u8).unwrap();
                }
                for v in texel {
                    out.extend(v.to_le_bytes());
                }
            }
        }
    }
    out
}

const AT: [u32; 2] = [0x3e99_999a, 0x3f19_999a]; // 0.3, 0.6

#[test]
fn anisotropic_chains_of_unpacked_formats_bind_every_level_exactly() {
    let rgba32f = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
    for (dfmt, nfmt) in FORMATS {
        let t = tsharp(dfmt, nfmt, 64, 64, 4, THIN_1D);
        let expected = expanded_chain(&t);
        // MIP_FILTER none reads level zero only: the unchanged single-level route.
        for (mip, levels, max_level, blend) in [(0, 1, 0, false), (1, 4, 3, false), (2, 4, 3, true)]
        {
            let c = plain_case("image_sample", t, &[aniso(2, mip)], &AT);
            let what = format!("dfmt={dfmt} nfmt={nfmt} mip={mip}");
            for gpu_tiling in [false, true] {
                let (routes, textures, reasons) = plan(&c, gpu_tiling);
                assert!(reasons.is_empty(), "{what}: {reasons:?}");
                assert_eq!(
                    routes[&(c.sites[0], 0, 0)].1,
                    SampleType::NativeFloat,
                    "{what}"
                );
                let data = &textures[0].data;
                assert_eq!((data.format, data.levels), (rgba32f, levels), "{what}");
                let s = textures[0].sampler;
                assert_eq!(
                    (
                        s.max_anisotropy,
                        s.max_level,
                        s.mip_linear,
                        s.linear,
                        s.mag_linear
                    ),
                    (4, max_level, blend, true, true),
                    "{what}"
                );
                if levels > 1 {
                    assert!(data.tiled.is_none(), "{what}: packed CPU chain");
                    assert_eq!(&*data.pixels, &expected[..], "{what}: exact chain");
                }
            }
            let (compiled, _, _) = compile_case(&c, true);
            assert_eq!(compiled.shape.lowering.native_samples, 1, "{what}");
            assert_eq!(compiled.shape.lowering.software_samples, 0, "{what}");
            assert_eq!(compiled.shape.lowering.hybrid_samples, 0, "{what}");
        }
    }
}

#[test]
fn anisotropic_chains_keep_named_refusals_outside_the_profile() {
    let t = tsharp(10, 0, 64, 64, 4, THIN_1D);
    let mut low_max = aniso(2, 1);
    low_max[1] = (2 * 256) << 12; // MAX_LOD 2 below LAST_LEVEL 3
    let mut min_clamp = aniso(2, 2);
    min_clamp[1] |= 256; // MIN_LOD 1
    for (name, s, addr, expected) in [
        // Isotropic level selection stays in the shader: unchanged.
        (
            "image_sample",
            sampler(true, 2, 2, 0),
            vec![AT[0], AT[1]],
            NativeReason::Multilevel,
        ),
        (
            "image_sample_b",
            aniso(2, 1),
            vec![0, AT[0], AT[1]],
            NativeReason::Anisotropy,
        ),
        (
            "image_sample_l",
            aniso(2, 1),
            vec![AT[0], AT[1], 0],
            NativeReason::Anisotropy,
        ),
        (
            "image_sample_lz",
            aniso(2, 1),
            vec![AT[0], AT[1]],
            NativeReason::Anisotropy,
        ),
        (
            "image_sample",
            low_max,
            vec![AT[0], AT[1]],
            NativeReason::Anisotropy,
        ),
        (
            "image_sample",
            min_clamp,
            vec![AT[0], AT[1]],
            NativeReason::Anisotropy,
        ),
    ] {
        let c = plain_case(name, t, &[s], &addr);
        let (routes, textures, reasons) = plan(&c, false);
        assert!(routes.is_empty() && textures.is_empty(), "{name}");
        assert_eq!(reasons[&(c.sites[0], 0, 0)], expected, "{name}");
        if expected == NativeReason::Anisotropy {
            let p = Program::build(&c.code, Kind::Shader).unwrap();
            let mut a = abi()
                .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
                .with_native_reasons(reasons);
            let error = opgpu_gcn_spirv::compile(&p, &mut a).unwrap_err();
            assert_eq!(
                error.reason(),
                "sampler anisotropy requires a supported native route \
                 (native_anisotropy_instruction_or_lod)",
                "{name}"
            );
        }
    }
    // A float special in the last level refuses the whole chain by name.
    let t16 = tsharp(2, 7, 64, 64, 4, THIN_1D);
    let mut c = plain_case("image_sample", t16, &[aniso(2, 1)], &AT);
    let last = c.bindings.resources[0]
        .surface()
        .levels
        .last()
        .unwrap()
        .clone();
    let at = (last.offset + last.layout.offset(0, 0, 0)) as usize;
    c.raw[at..at + 2].copy_from_slice(&0x7c00u16.to_le_bytes());
    let (routes, _, reasons) = plan(&c, false);
    assert!(routes.is_empty());
    assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::FloatSpecial);
    let p = Program::build(&c.code, Kind::Shader).unwrap();
    let mut a = abi()
        .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
        .with_native_reasons(reasons);
    assert_eq!(
        opgpu_gcn_spirv::compile(&p, &mut a).unwrap_err().reason(),
        "sampler anisotropy requires a supported native route (native_float_special)"
    );
    // A device without filterable RGBA32F refuses rather than compacting.
    let c = plain_case("image_sample", t, &[aniso(2, 1)], &AT);
    let rgba32f = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
    let (routes, _, reasons) = plan_supported(&c, false, |f, _, _, _| f != rgba32f);
    assert!(routes.is_empty());
    assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::DeviceCapability);
    // An expanded chain above the native budget reports it.
    let big = tsharp(10, 0, 2048, 2048, 12, THIN_1D);
    let c = plain_case("image_sample", big, &[aniso(2, 1)], &AT);
    let (routes, _, reasons) = plan(&c, false);
    assert!(routes.is_empty());
    assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::TextureBudget);
}

#[test]
fn chain_and_level_zero_snapshots_of_one_tsharp_stay_distinct_and_fresh() {
    // One site, one T#, two samplers: the anisotropic chain and a point
    // sampler with MIP_FILTER none (the single-level expanded route). Both
    // bind RGBA32F; their cache entries must not alias.
    let t = tsharp(10, 0, 64, 64, 4, THIN_1D);
    let c = plain_case(
        "image_sample",
        t,
        &[aniso(2, 1), sampler(false, 0, 2, 0)],
        &AT,
    );
    let p = Program::build(&c.code, Kind::Shader).unwrap();
    let images = BTreeMap::from([(c.sites[0], c.bindings.clone())]);
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    let size = c.raw.len().next_multiple_of(4096);
    maps.map(
        1,
        Map {
            va: 0x10000,
            size: size as u64,
            attr: GPU_READ,
            backing: 1,
            backing_offset: 0,
        },
    )
    .unwrap();
    let mut pages = PageImages::default();
    let mut bytes = c.raw.clone();
    bytes.resize(size, 0);
    pages.insert(1, 0, bytes).unwrap();
    let mut cache = crate::native_textures::Cache::default();
    let mut run = |pages: &PageImages| {
        let (routes, textures, reasons) =
            cache.plan_imported_with_reasons(&images, &p, &maps, pages, 1, |_, _, _, _| true, None);
        assert!(reasons.is_empty(), "{reasons:?}");
        let chain = textures[routes[&(c.sites[0], 0, 0)].0 as usize]
            .data
            .clone();
        let zero = textures[routes[&(c.sites[0], 0, 1)].0 as usize]
            .data
            .clone();
        (chain, zero, cache.stats.clone())
    };
    let expected = expanded_chain(&t);
    let (chain, zero, _) = run(&pages);
    assert_eq!((chain.levels, zero.levels), (4, 1));
    assert_ne!(chain.id, zero.id);
    assert_eq!(&*chain.pixels, &expected[..]);
    assert_eq!(&*zero.pixels, &expected[..64 * 64 * 16]);
    let (chain_again, zero_again, stats) = run(&pages);
    assert_eq!((chain_again.id, zero_again.id), (chain.id, zero.id));
    assert_eq!(stats.generation_hits, 2);
    // A change in the last level alone refreshes the chain, not level zero.
    let r = &c.bindings.resources[0];
    let last = r.surface().levels.last().unwrap();
    let at = last.offset + last.layout.offset(0, 0, 0);
    pages.write(1, at, &[c.raw[at as usize] ^ 0xff]).unwrap();
    let (changed, zero_after, _) = run(&pages);
    assert_ne!(changed.id, chain.id);
    assert_eq!(changed.allocation, chain.allocation);
    // Texel (0, 0) of the 8x8 last level, component X: the first texel of the
    // chain's last 8 * 8 RGBA32F texels.
    let last_level = expected.len() - 8 * 8 * 16;
    assert_ne!(
        changed.pixels[last_level..last_level + 4],
        chain.pixels[last_level..last_level + 4]
    );
    assert_eq!(changed.pixels[..last_level], chain.pixels[..last_level]);
    assert_eq!(
        changed.pixels[last_level + 4..],
        chain.pixels[last_level + 4..]
    );
    assert_eq!(&*zero_after.pixels, &*zero.pixels);
}

// ---- GPU: the translated module sampling the RGBA32F chain ------------------

#[test]
#[ignore = "requires headless Vulkan with filterable RGBA32F; authored texels only"]
fn anisotropic_chain_gpu_samples_level_zero_exactly() {
    let gpu = opgpu_vulkan::Vk::new().expect("headless Vulkan");
    gpu.set_deferred(true);
    for (dfmt, nfmt) in FORMATS {
        let t = tsharp(dfmt, nfmt, 64, 64, 4, THIN_1D);
        let r = Resource::new(&t).unwrap();
        let d = r.descriptor();
        let (bits, components) = r.component_layout();
        // Constant coordinates give zero derivatives, so the anisotropic
        // footprint selects level zero; a texel centre makes the bilinear
        // weights exact. The chain's other levels must not leak in.
        let (x, y) = (19, 42);
        let at = texel_coords(64, 64, 0, x, y);
        for mip in [1, 2] {
            let c = plain_case("image_sample", t, &[aniso(3, mip)], &at);
            let (_, _, textures) = compile_case(&c, true);
            assert_eq!(textures[0].data.levels, 4);
            let mut expected = [0., 0., 0., 1.];
            for k in 0..components {
                let v = texel_bits(bits, d.num_format(), 0, x, y, k);
                expected[k as usize] =
                    f32::from_bits(texture::component(v, bits, d.num_format() as u8).unwrap());
            }
            check(&gpu, &c, expected, 0.0, &format!("dfmt={dfmt} mip={mip}"));
        }
    }
}
