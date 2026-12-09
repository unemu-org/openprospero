// SPDX-License-Identifier: BSD-2-Clause
//! Authored pixel differentials. CPU tests compare the raw tiled and native
//! converted storage backends through the independent GCN sampler oracle;
//! the optional GPU test compares the two actual translated fragment modules.
use super::*;
use crate::{Map, Mappings, PageImages, GPU_READ};
use opgpu_gcn::interp::{
    texture::{self, Texels, View},
    ImageRequest,
};
use opgpu_gcn_spirv::image::{native_format_reason, NativeReason};
use opgpu_vulkan::TextureData;

pub(super) struct Case {
    pub code: Vec<u32>,
    pub sites: Vec<usize>,
    pub bindings: Bindings,
    pub raw: Vec<u8>,
    pub name: &'static str,
}

pub(super) fn case(
    name: &'static str,
    bits: u32,
    number: u32,
    mode: u32,
    mixed: bool,
    last: u32,
    xy: [f32; 2],
) -> Case {
    let mut b = binding(last, true);
    let mut descriptor = b.resources[0].words().to_vec();
    descriptor[1] = (if bits == 8 { 10 } else { 12 }) << 20 | number << 26; // RGBA8/16
    b.resources[0] = Resource::new(&descriptor).unwrap();
    let border = 1; // opaque black exercises missing channels and border alpha
    b.samplers[0] = Sampler::new([
        mode | mode << 3 | 3 << 12,
        15 * 256 << 12,
        1 << 20 | u32::from(!mixed) << 22, // mip disabled, independent min/mag
        border << 30,
    ])
    .unwrap();
    let mut code = initial();
    let addr = if name == "image_load" || name == "image_load_mip" {
        vec![(xy[0] * 64.) as i32 as u32, (xy[1] * 64.) as i32 as u32, 0]
    } else if name.contains("_c") {
        vec![
            0.25f32.to_bits(),
            xy[0].to_bits(),
            xy[1].to_bits(),
            0.75f32.to_bits(),
        ]
    } else {
        vec![xy[0].to_bits(), xy[1].to_bits(), 0.75f32.to_bits()]
    };
    for (i, value) in addr.into_iter().enumerate() {
        code[i * 2..i * 2 + 2].copy_from_slice(&mov(i as u32, value));
    }
    let site = code.len();
    let op = opcodes::MIMG.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
    let mask = if name.contains("_c") {
        1
    } else if name == "image_get_lod" {
        3
    } else {
        15
    };
    code.extend([0xf000_0000 | op << 18 | mask << 8, 4 << 8 | 2 << 21]);
    let r = &b.resources[0];
    let mut raw = vec![0u8; r.surface().bytes as usize];
    for l in &r.surface().levels {
        for y in 0..(64u32 >> l.level).max(1) {
            for x in 0..(64u32 >> l.level).max(1) {
                for ch in 0..4usize {
                    let value = (x.wrapping_mul(131) ^ y.wrapping_mul(71) ^ ch as u32 * 911)
                        & ((1 << bits) - 1);
                    let at = l.offset as usize
                        + l.layout.offset(x, y, 0) as usize
                        + ch * bits as usize / 8;
                    raw[at..at + bits as usize / 8]
                        .copy_from_slice(&value.to_le_bytes()[..bits as usize / 8]);
                }
            }
        }
    }
    if name.starts_with("image_load") {
        b.samplers.clear();
    }
    Case {
        code: finish(code),
        sites: vec![site],
        bindings: b,
        raw,
        name,
    }
}

fn mapped(c: &Case) -> (Mappings, PageImages) {
    let mut maps = Mappings::default();
    maps.create(1).unwrap();
    maps.map(
        1,
        Map {
            va: 0x10000,
            size: c.raw.len() as u64,
            attr: GPU_READ,
            backing: 1,
            backing_offset: 0,
        },
    )
    .unwrap();
    let mut pages = PageImages::default();
    pages.insert(1, 0, c.raw.clone()).unwrap();
    (maps, pages)
}

pub(super) fn plan(
    c: &Case,
    gpu_tiling: bool,
) -> (
    crate::shader::NativeBindings,
    Vec<opgpu_vulkan::TextureBinding>,
    crate::shader::NativeReasons,
) {
    plan_supported(c, gpu_tiling, |_, _, _, _| true)
}

fn plan_supported(
    c: &Case,
    gpu_tiling: bool,
    supported: impl Fn(i32, bool, u32, u32) -> bool,
) -> (
    crate::shader::NativeBindings,
    Vec<opgpu_vulkan::TextureBinding>,
    crate::shader::NativeReasons,
) {
    let (routes, textures, reasons, _) = plan_supported_stats(c, gpu_tiling, supported);
    (routes, textures, reasons)
}

fn plan_supported_stats(
    c: &Case,
    gpu_tiling: bool,
    supported: impl Fn(i32, bool, u32, u32) -> bool,
) -> (
    crate::shader::NativeBindings,
    Vec<opgpu_vulkan::TextureBinding>,
    crate::shader::NativeReasons,
    crate::native_textures::NativeTextureStats,
) {
    let (maps, pages) = mapped(c);
    let p = Program::build(&c.code, Kind::Shader).unwrap();
    let images = BTreeMap::from([(c.sites[0], c.bindings.clone())]);
    let mut cache = crate::native_textures::Cache::default();
    cache.gpu_tiling = gpu_tiling;
    let (routes, textures, reasons) =
        cache.plan_imported_with_reasons(&images, &p, &maps, &pages, 1, supported, None);
    (routes, textures, reasons, cache.stats)
}

pub(super) fn compile_case(
    c: &Case,
    native: bool,
) -> (Compilation, GraphicsAbi, Vec<opgpu_vulkan::TextureBinding>) {
    compile_case_tiling(c, native, false)
}

pub(super) fn compile_case_tiling(
    c: &Case,
    native: bool,
    gpu_tiling: bool,
) -> (Compilation, GraphicsAbi, Vec<opgpu_vulkan::TextureBinding>) {
    compile_case_supported(c, native, gpu_tiling, |_, _, _, _| true)
}

fn compile_case_supported(
    c: &Case,
    native: bool,
    gpu_tiling: bool,
    supported: impl Fn(i32, bool, u32, u32) -> bool,
) -> (Compilation, GraphicsAbi, Vec<opgpu_vulkan::TextureBinding>) {
    let (routes, textures, reasons) = if native {
        plan_supported(c, gpu_tiling, supported)
    } else {
        (
            Default::default(),
            Vec::new(),
            BTreeMap::from([((c.sites[0], 0, 0), NativeReason::TextureMode)]),
        )
    };
    let mut a = abi()
        .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
        .with_native_images(routes)
        .with_native_reasons(reasons);
    let compiled = build(&c.code, &mut a);
    (compiled, a, textures)
}

struct Pixels<'a> {
    case: &'a Case,
    native: Option<&'a TextureData>,
}
impl Texels for Pixels<'_> {
    fn view(&mut self, _: &ImageRequest) -> Result<View, &'static str> {
        let r = &self.case.bindings.resources[0];
        let d = r.descriptor();
        Ok(View {
            size: [d.width(), d.height()],
            last: d.last_level(),
            min_lod: d.min_lod() as f32 / 256.,
            integer: matches!(d.num_format(), 4 | 5),
            swizzle: d.dst_sel(),
        })
    }
    fn texel(
        &mut self,
        _: &ImageRequest,
        level: u32,
        xy: [u32; 2],
    ) -> Result<[u32; 4], &'static str> {
        let r = &self.case.bindings.resources[0];
        let (bits, count) = r.component_layout();
        let number = r.descriptor().num_format();
        let integer = matches!(number, 4 | 5);
        let mut out = [0, 0, 0, if integer { 1 } else { 1f32.to_bits() }];
        for ch in 0..count as usize {
            let (source, at, width, converted) = if let Some(data) = self.native {
                assert_eq!(level, 0, "host view intentionally contains only mip zero");
                let compact = opgpu_vulkan::texture_format(bits, count, 4) == Some(data.format)
                    || opgpu_vulkan::texture_format(bits, count, number) == Some(data.format);
                let width = if integer || compact {
                    bits as usize / 8
                } else {
                    4
                };
                (
                    &*data.pixels,
                    ((xy[1] * data.width + xy[0]) as usize
                        * if compact { count as usize } else { 4 }
                        + ch)
                        * width,
                    width,
                    !integer && !compact,
                )
            } else {
                let l = &r.surface().levels[level as usize];
                (
                    &*self.case.raw,
                    l.offset as usize
                        + l.layout.offset(xy[0], xy[1], 0) as usize
                        + ch * bits as usize / 8,
                    bits as usize / 8,
                    false,
                )
            };
            let mut bytes = [0u8; 4];
            bytes[..width].copy_from_slice(&source[at..at + width]);
            let v = u32::from_le_bytes(bytes);
            out[ch] = if converted {
                v
            } else {
                texture::component(v, bits, number as u8)?
            };
        }
        Ok(out)
    }
}

fn request(c: &Case, xy: [f32; 2]) -> ImageRequest {
    let addr = if c.name == "image_load" {
        vec![(xy[0] * 64.) as i32 as u32, (xy[1] * 64.) as i32 as u32]
    } else if c.name == "image_load_mip" {
        vec![(xy[0] * 64.) as i32 as u32, (xy[1] * 64.) as i32 as u32, 0]
    } else if matches!(c.name, "image_sample_lz" | "image_sample") {
        vec![xy[0].to_bits(), xy[1].to_bits()]
    } else if c.name.contains("_c") {
        vec![
            0.25f32.to_bits(),
            xy[0].to_bits(),
            xy[1].to_bits(),
            0.75f32.to_bits(),
        ]
    } else {
        vec![xy[0].to_bits(), xy[1].to_bits(), 0.75f32.to_bits()]
    };
    let mut quad_addr: Vec<_> = addr.iter().map(|&v| [v; 4]).collect();
    if c.name == "image_sample" {
        // A minifying footprint with mip filtering disabled: the sampler must
        // choose the min XY filter while still fetching only level zero.
        quad_addr[0] = [xy[0], xy[0] + 0.25, xy[0], xy[0] + 0.25].map(f32::to_bits);
        quad_addr[1] = [xy[1], xy[1], xy[1] + 0.25, xy[1] + 0.25].map(f32::to_bits);
    }
    ImageRequest {
        offset: 0,
        name: c.name,
        lane: 0,
        quad_addr,
        addr,
        quad_exec: 15,
        data: [0; 4],
        resource: c.bindings.resources[0].words().try_into().unwrap(),
        sampler: c.bindings.samplers.first().map(Sampler::words),
        dmask: if c.name.contains("_c") { 1 } else { 15 },
        unorm: false,
        da: false,
        glc: false,
        slc: false,
        tfe: false,
        lwe: false,
    }
}

#[test]
fn exact_native_snapshot_pixels_match_software_for_new_profiles() {
    let mut comparisons = 0;
    for bits in [8, 16] {
        for number in [0, 1, 2, 3, 6] {
            for mode in 0..8 {
                for (name, mixed, last) in [
                    ("image_sample_l", false, 0),
                    ("image_sample_l", true, 0),
                    ("image_sample_c_l", false, 0),
                    ("image_sample_lz", true, 2),
                    ("image_sample", true, 2),
                    ("image_load", false, 2),
                ] {
                    let c = case(name, bits, number, mode, mixed, last, [0.25, 0.75]);
                    let (routes, textures, reasons) = plan(&c, false);
                    assert_eq!(routes.len(), 1, "new exact profile must be selected");
                    assert!(reasons.is_empty());
                    let native = &textures[0].data;
                    for xy in [
                        [-0.25, 1.125],
                        [0., 0.],
                        [0.0078125, 0.0078125],
                        [0.25, 0.75],
                        [1., 1.],
                    ] {
                        let q = request(&c, xy);
                        let a = texture::sample(
                            &mut Pixels {
                                case: &c,
                                native: None,
                            },
                            &q,
                        )
                        .unwrap();
                        let b = texture::sample(
                            &mut Pixels {
                                case: &c,
                                native: Some(native),
                            },
                            &q,
                        )
                        .unwrap();
                        assert_eq!(a, b, "native/software pixel mismatch bits={bits} number={number} mode={mode} name={name}");
                        comparisons += 1;
                    }
                }
            }
        }
    }
    for bits in [8, 16] {
        for number in [4, 5] {
            for name in ["image_load", "image_load_mip"] {
                let c = case(name, bits, number, 2, false, 0, [0.25, 0.75]);
                let (routes, textures, reasons) = plan(&c, false);
                assert_eq!(routes.len(), 1);
                assert!(reasons.is_empty());
                for xy in [
                    [-0.25, 1.125],
                    [0., 0.],
                    [0.03125, 0.046875],
                    [0.25, 0.75],
                    [1., 1.],
                ] {
                    let q = request(&c, xy);
                    let a = texture::sample(
                        &mut Pixels {
                            case: &c,
                            native: None,
                        },
                        &q,
                    )
                    .unwrap();
                    let b = texture::sample(
                        &mut Pixels {
                            case: &c,
                            native: Some(&textures[0].data),
                        },
                        &q,
                    )
                    .unwrap();
                    assert_eq!(a, b, "integer native/software load mismatch");
                    comparisons += 1;
                }
            }
        }
    }
    eprintln!("synthetic_route cpu_exact_pixel_comparisons={comparisons}");
}

#[test]
fn new_routes_emit_images_and_typed_reason_histograms() {
    for (name, mode, mixed, number, last, expected) in [
        ("image_sample_l", 3, false, 0, 0, NativeReason::AddressMode),
        ("image_sample_l", 4, false, 0, 0, NativeReason::AddressMode),
        ("image_sample_l", 5, false, 0, 0, NativeReason::AddressMode),
        ("image_sample_l", 7, false, 0, 0, NativeReason::AddressMode),
        ("image_sample_l", 2, true, 0, 0, NativeReason::MixedMinMag),
        ("image_sample", 2, true, 0, 2, NativeReason::MixedMinMag),
        ("image_sample_l", 2, false, 2, 0, NativeReason::NumberFormat),
        ("image_sample_l", 2, false, 3, 0, NativeReason::NumberFormat),
        ("image_sample_l", 2, false, 6, 0, NativeReason::NumberFormat),
        ("image_sample_c_l", 2, false, 0, 0, NativeReason::Comparison),
        ("image_load", 2, false, 0, 2, NativeReason::Load),
        ("image_load_mip", 2, false, 0, 0, NativeReason::Load),
    ] {
        let c = case(name, 8, number, mode, mixed, last, [-0.25, 1.125]);
        let (hybrid, _, _) = compile_case(&c, true);
        let (software, _, _) = compile_case(&c, false);
        assert_eq!(hybrid.shape.lowering.hybrid_samples, 1);
        assert_eq!(hybrid.shape.lowering.hybrid_reasons.count(expected), 1);
        assert_eq!(
            software
                .shape
                .lowering
                .software_reasons
                .count(NativeReason::TextureMode),
            1
        );
        assert!(hybrid.shape.spirv.image > 0);
        assert_eq!(software.shape.spirv.image, 0);
        let record = opgpu_vulkan::PipelineCompilation {
            ordinal: 1,
            compile_us: 0,
            success: true,
            shaders: vec![opgpu_vulkan::PipelineShaderInput {
                module_id: 1,
                stage: 16,
                spirv_bytes: hybrid.words.len() * 4,
                spirv_fingerprint: fingerprint(&hybrid.words),
            }],
        };
        let lines = pipeline_shape_lines(
            0x1234,
            &record,
            &[StageShape {
                stage: 16,
                words: &hybrid.words,
                shape: hybrid.shape,
            }],
        );
        assert!(lines[0].contains(&format!("hybrid_reasons={{{expected:?}: 1}}")));
        eprintln!(
            "synthetic_route reason={expected:?} hybrid_bytes={} software_bytes={}",
            hybrid.words.len() * 4,
            software.words.len() * 4
        );
    }
}

#[test]
fn unsafe_mips_device_and_mapping_decisions_remain_software() {
    let mut c = case("image_sample_l", 8, 0, 2, false, 2, [0.25, 0.75]);
    let mut words = c.bindings.samplers[0].words();
    words[2] |= 2 << 26; // trilinear can access mips absent from the host view
    c.bindings.samplers[0] = Sampler::new(words).unwrap();
    let (routes, _, reasons) = plan(&c, false);
    assert!(routes.is_empty());
    assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::Multilevel);
    let load = case("image_load_mip", 8, 0, 2, false, 2, [0.25, 0.75]);
    let (routes, _, reasons) = plan(&load, false);
    assert!(routes.is_empty());
    assert_eq!(reasons[&(load.sites[0], 0, 0)], NativeReason::Multilevel);
    let query = case("image_get_lod", 8, 0, 2, false, 0, [0.25, 0.75]);
    let (routes, _, reasons) = plan(&query, false);
    assert!(routes.is_empty());
    assert_eq!(reasons[&(query.sites[0], 0, 0)], NativeReason::Query);
    let mut special = case("image_sample_l", 16, 7, 2, false, 0, [0.25, 0.75]);
    let at = special.bindings.resources[0].surface().levels[0]
        .layout
        .offset(0, 0, 0) as usize;
    special.raw[at..at + 2].copy_from_slice(&0x7e00u16.to_le_bytes());
    let (routes, _, reasons) = plan(&special, false);
    assert!(routes.is_empty());
    assert_eq!(
        reasons[&(special.sites[0], 0, 0)],
        NativeReason::FloatSpecial
    );
    let c = case("image_sample_l", 8, 0, 2, false, 0, [0.25, 0.75]);
    let p = Program::build(&c.code, Kind::Shader).unwrap();
    let images = BTreeMap::from([(c.sites[0], c.bindings.clone())]);
    let (maps, pages) = mapped(&c);
    let mut cache = crate::native_textures::Cache::default();
    let (_, _, reasons) =
        cache.plan_imported_with_reasons(&images, &p, &maps, &pages, 1, |_, _, _, _| false, None);
    assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::DeviceCapability);
    let (_, _, reasons) = cache.plan_imported_with_reasons(
        &images,
        &p,
        &Mappings::default(),
        &pages,
        1,
        |_, _, _, _| true,
        None,
    );
    assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::PartialMapping);
    let p = Program::build(&c.code, Kind::Shader).unwrap();
    native_format_reason(
        &p.insts.iter().find(|(o, _)| *o == c.sites[0]).unwrap().1,
        &c.bindings.resources[0],
        c.bindings.samplers.first(),
    )
    .unwrap();
}

#[test]
fn gpu_conversion_tables_cover_scaled_and_snorm_ogl_exactly() {
    for bits in [8, 16] {
        for number in [2, 3, 6] {
            let c = case("image_sample_l", bits, number, 2, false, 0, [0.25, 0.75]);
            // Devices missing the compact UINT view retain exact expansion.
            let expanded = opgpu_vulkan::texture_format(32, 4, 7).unwrap();
            let (_, textures, _) = plan_supported(&c, true, |f, _, _, _| f == expanded);
            let tiled = textures[0].data.tiled.as_ref().unwrap();
            assert_eq!(tiled.lookup.len(), 1 << bits);
            for raw in 0..1 << bits {
                assert_eq!(
                    tiled.lookup[raw as usize],
                    texture::component(raw, bits, number as u8).unwrap()
                );
            }
        }
    }
}

fn pack_result_bits(c: &mut Case) {
    // Preserve all 32 bits of the synthetic sample's R result in RGBA8. A
    // normal colour export could hide scaled-format errors by saturation.
    let op2 = |name| opcodes::VOP2.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
    let op1 = |name| opcodes::VOP1.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
    let mut code = Vec::new();
    for ch in 0..4u32 {
        let d = 8 + ch;
        code.push(op2("v_lshrrev_b32") << 25 | d << 17 | 4 << 9 | (128 + ch * 8));
        code.extend([op2("v_and_b32") << 25 | d << 17 | d << 9 | 255, 255]);
        code.push(0x7e00_0000 | d << 17 | op1("v_cvt_f32_u32") << 9 | (256 + d));
        code.extend([
            op2("v_mul_f32") << 25 | d << 17 | d << 9 | 255,
            (1f32 / 255.).to_bits(),
        ]);
    }
    for ch in 0..4u32 {
        code.push(0x7e00_0000 | (4 + ch) << 17 | op1("v_mov_b32") << 9 | (264 + ch));
    }
    c.code.splice(c.code.len() - 3..c.code.len() - 3, code);
}

#[test]
fn packed_gpu_differential_modules_validate_without_a_gpu() {
    let mut c = case("image_sample_l", 16, 3, 7, true, 0, [-0.25, 1.125]);
    pack_result_bits(&mut c);
    let (hybrid, _, _) = compile_case(&c, true);
    let (software, _, _) = compile_case(&c, false);
    assert_eq!(hybrid.shape.lowering.hybrid_samples, 1);
    assert_eq!(software.shape.lowering.software_samples, 1);
}

fn render_pixels(gpu: &opgpu_vulkan::Vk, c: &Case, native: bool) -> Vec<u8> {
    render_pixels_tiling(gpu, c, native, false)
}

fn render_pixels_tiling(
    gpu: &opgpu_vulkan::Vk,
    c: &Case,
    native: bool,
    gpu_tiling: bool,
) -> Vec<u8> {
    render_pixels_supported(gpu, c, native, gpu_tiling, |_, _, _, _| true)
}

fn render_pixels_supported(
    gpu: &opgpu_vulkan::Vk,
    c: &Case,
    native: bool,
    gpu_tiling: bool,
    supported: impl Fn(i32, bool, u32, u32) -> bool,
) -> Vec<u8> {
    let (pixels, flags) = render_flags_supported(gpu, c, native, gpu_tiling, supported);
    assert_eq!(flags, 0, "authored draw fault");
    pixels
}

/// The rendered pixels and the draw's fault mask.
fn render_flags_supported(
    gpu: &opgpu_vulkan::Vk,
    c: &Case,
    native: bool,
    gpu_tiling: bool,
    supported: impl Fn(i32, bool, u32, u32) -> bool,
) -> (Vec<u8>, u32) {
    let (compiled, a, textures) = compile_case_supported(c, native, gpu_tiling, supported);
    let vs = super::gpu_cost::fullscreen_vertex();
    const L2: usize = 262144;
    let page_count = c.raw.len().div_ceil(4096);
    let tables = (16 + page_count).div_ceil(16384);
    let data_offset = L2 * (1 + tables);
    let control = (data_offset + c.raw.len()).next_multiple_of(4096);
    let heap_bytes = control + 16384;
    let mut heap = gpu.heap(heap_bytes).unwrap();
    let aligned = heap.aligned_offset();
    let base = heap.address() + aligned as u64;
    let mut memory = vec![0u8; heap_bytes];
    for table in 0..tables {
        memory[table * 8..table * 8 + 8]
            .copy_from_slice(&(base + (L2 * (table + 1)) as u64).to_le_bytes());
    }
    for page in 0..page_count {
        let guest_page = 16 + page;
        let at = L2 * (1 + guest_page / 16384) + (guest_page % 16384) * 8;
        memory[at..at + 8]
            .copy_from_slice(&((base + (data_offset + page * 4096) as u64) | 1).to_le_bytes());
    }
    memory[data_offset..data_offset + c.raw.len()].copy_from_slice(&c.raw);
    let mut user = [0u32; 13];
    user[..8].copy_from_slice(c.bindings.resources[0].words());
    if let Some(s) = c.bindings.samplers.first() {
        user[8..12].copy_from_slice(&s.words());
    }
    for (i, word) in user.iter().enumerate() {
        memory[control + 64 + i * 4..control + 68 + i * 4].copy_from_slice(&word.to_le_bytes());
    }
    let parameters: Vec<_> = a
        .runtime_words()
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    memory[control + 128..control + 128 + parameters.len()].copy_from_slice(&parameters);
    heap.write(aligned, &memory).unwrap();
    let mut push = [0u8; 96];
    for (at, address) in [
        (0, base),
        (8, base + control as u64),
        (24, base + control as u64 + 64),
        (72, 0x4000),
        (88, base + control as u64 + 128),
    ] {
        push[at..at + 8].copy_from_slice(&address.to_le_bytes());
    }
    let info = opgpu_vulkan::Draw {
        profile_key: 0,
        guest_key: 0,
        raster_discard: false,
        pipeline_fallback: Some(crate::spill::register_array),
        vs: &vs,
        ps: &compiled.words,
        push: &push,
        width: 64,
        height: 64,
        viewport: [0., 0., 64., 64.],
        depth: [0., 1.],
        scissor: [0, 0, 64, 64],
        cull: 0,
        clockwise: false,
        write_mask: 15,
        count: 6,
        instances: 1,
        blend: Default::default(),
        blend_constants: [0.; 4],
        depth_buffer: None,
        textures: [&[], &textures],
    };
    // finish_batch reads the target back only from a sealed deferred interval.
    // An immediate draw renders into scratch and finish_batch then returns an
    // empty result, leaving `pixels` as loaded: every caller would compare
    // zeros. Deferred mode is the precondition of this readback sequence.
    gpu.set_deferred(true);
    gpu.begin_submit();
    let mut pixels = vec![0; 64 * 64 * 4];
    gpu.load_target(64, 64, &pixels).unwrap();
    gpu.draw_resident(&info).unwrap();
    let result = gpu.finish_batch(&mut pixels).unwrap();
    (pixels, result.flags.iter().fold(0, |a, &f| a | f))
}

#[test]
#[ignore = "requires headless Vulkan; authored native/software pixel differential only"]
fn exact_hybrid_gpu_pixels_match_software() {
    let gpu = opgpu_vulkan::Vk::new().expect("headless Vulkan for authored pixel differential");
    gpu.set_deferred(true);
    for (name, number, mode, mixed, last) in [
        ("image_sample_l", 0, 3, false, 0),
        ("image_sample_l", 0, 4, false, 0),
        ("image_sample_l", 0, 5, false, 0),
        ("image_sample_l", 0, 7, false, 0),
        ("image_sample_l", 0, 2, true, 0),
        ("image_sample_l", 2, 2, false, 0),
        ("image_sample_l", 3, 2, false, 0),
        ("image_sample_l", 6, 2, false, 0),
        ("image_sample_c_l", 0, 2, false, 0),
        ("image_load", 0, 2, false, 2),
        ("image_load_mip", 0, 2, false, 0),
        ("image_load", 4, 2, false, 0),
        ("image_load", 5, 2, false, 0),
        ("image_sample_lz", 0, 2, false, 2),
    ] {
        for xy in [[-0.25, 1.125], [0.0078125, 0.0078125], [0.25, 0.75]] {
            let mut c = case(name, 8, number, mode, mixed, last, xy);
            pack_result_bits(&mut c);
            let hybrid = render_pixels(&gpu, &c, true);
            let software = render_pixels(&gpu, &c, false);
            assert_eq!(
                hybrid, software,
                "actual translated hybrid/software pixels differ"
            );
        }
    }
}

#[path = "shader_atlas_tests.rs"]
mod atlas;

#[path = "shader_host_format_tests.rs"]
mod host_format;

#[path = "shader_shaped_tests.rs"]
mod shaped;

/// The same authored atlas used by route and GPU timing regressions.
pub(super) fn atlas_case() -> Case {
    atlas::sized_case(8, 0, 4, 4096, 4096)
}

#[test]
#[ignore = "requires Vulkan; translated native/exact gather and explicit-gradient pixels"]
fn gather_and_gradient_native_pixels_match_exact_sampling() {
    let gpu = opgpu_vulkan::Vk::new().expect("Vulkan driver required");
    for name in [
        "image_gather4_lz",
        "image_gather4_c_lz",
        "image_gather4_c_lz_o",
        "image_sample_d",
        "image_sample_c_d_o",
    ] {
        for mode in [0, 1, 2, 6] {
            for k in 0..if name.starts_with("image_gather4") {
                4
            } else {
                1
            } {
                let mut c = case(name, 8, 0, mode, false, 0, [-0.0078125, 0.5078125]);
                // No filtering: Grad coordinates exercise addressing independently
                // of host interpolation precision.
                let mut s = c.bindings.samplers[0].words();
                s[2] &= !((3 << 20) | (3 << 22));
                c.bindings.samplers[0] = Sampler::new(s).unwrap();
                if k != 0 {
                    let at = c.sites[0] + 2;
                    c.code.splice(at..at, [0x7e08_0304 + k]); // v_mov_b32 v4, v[4+k]
                }
                // Gather DMASK selects a channel, it is not an output mask.
                c.code[c.sites[0]] = (c.code[c.sites[0]] & !(15 << 8)) | 1 << 8;
                pack_result_bits(&mut c);
                assert_eq!(
                    render_pixels(&gpu, &c, true),
                    render_pixels(&gpu, &c, false),
                    "{name} address mode={mode} gathered texel={k}"
                );
            }
        }
    }
}
