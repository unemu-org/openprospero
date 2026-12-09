// SPDX-License-Identifier: BSD-2-Clause
//! Host-decoded textures (S35 port batches 4a-4c): BC1..BC7 and 2_10_10_10.
//! Every block is authored here with an independent encoder, and expected
//! texels come from an independent decoder written from the format rules
//! (Khronos Data Format Specification, "S3TC", "RGTC" and "BPTC"; Vulkan
//! "Packed Formats"). No captured title data and no unemups4 code.
use super::*;
use opgpu_gcn_spirv::image::{AdmissionError, HostFormat, SampleType};
use crate::Backing as _;
use opgpu_surface::resolve::Refusal;

#[path = "shader_gradient_tests.rs"]
mod gradients;

#[path = "shader_aniso_chain_tests.rs"]
mod aniso_chains;

const LINEAR: u32 = 8;
const THIN_1D: u32 = 13;

/// A 2D thin non-displayable slot of Liverpool's table, found by its mode.
fn thin_2d() -> u32 {
    use opgpu_tiling::{ArrayMode, MicroTileMode, RowSize, Tables};
    let t = Tables::liverpool(RowSize::Kib2);
    (0..32u8)
        .find(|&i| {
            t.tile_mode(i).is_some_and(|m| {
                m.array_mode == ArrayMode::Tiled2dThin1 && m.micro_tile_mode == MicroTileMode::Thin
            })
        })
        .expect("Liverpool has a 2D thin slot") as u32
}

/// A 2D T# at VA 0x10000. PITCH is the layout pitch (AddrLib), found from the
/// resolver's own refusal; POW2_PAD as Mesa sets it for mipmapped surfaces.
fn tsharp(dfmt: u32, nfmt: u32, w: u32, h: u32, levels: u32, tile: u32) -> [u32; 8] {
    let edge = if matches!(dfmt, 35..=41) { 4 } else { 1 };
    let mut pitch = w;
    loop {
        let words = [
            0x10000 >> 8,
            dfmt << 20 | nfmt << 26,
            (w - 1) | (h - 1) << 14,
            4 | 5 << 3 | 6 << 6 | 7 << 9 | (levels - 1) << 16 | tile << 20
                | u32::from(levels > 1) << 25
                | 9 << 28,
            (pitch - 1) << 13,
            0,
            0,
            0,
        ];
        match Resource::new(&words) {
            Ok(_) => return words,
            Err(AdmissionError::Surface(Refusal::Pitch { layout, .. })) if layout * edge != pitch => {
                pitch = layout * edge;
            }
            Err(e) => panic!("authored T# dfmt={dfmt} tile={tile}: {e}"),
        }
    }
}

/// Anisotropic S#: ratio code `r` (2^r), both XY families anisotropic.
fn aniso(r: u32, mip: u32) -> [u32; 4] {
    [
        2 | 2 << 3 | r << 9 | (r >> 1) << 16 | r << 21,
        15 * 256 << 12,
        3 << 20 | 3 << 22 | mip << 26,
        0,
    ]
}

fn sampler(linear: bool, mip: u32, clamp: u32, border: u32) -> [u32; 4] {
    [
        clamp | clamp << 3,
        15 * 256 << 12,
        if linear { 1 << 20 | 1 << 22 } else { 0 } | mip << 26,
        border << 30,
    ]
}

/// Author the whole chain: `block(level, bx, by)` bytes at the tiled address.
fn host_case(
    name: &'static str,
    t: [u32; 8],
    s: [u32; 4],
    addr: &[u32],
    block: &dyn Fn(u32, u32, u32) -> Vec<u8>,
) -> Case {
    let r = Resource::new(&t).unwrap();
    let edge = if r.host_format().unwrap().is_block() { 4 } else { 1 };
    let d = r.descriptor();
    let mut raw = vec![0u8; r.surface().bytes as usize];
    for l in &r.surface().levels {
        let w = (d.width() >> l.level).max(1).div_ceil(edge);
        let h = (d.height() >> l.level).max(1).div_ceil(edge);
        for by in 0..h {
            for bx in 0..w {
                let b = block(l.level, bx, by);
                let at = l.offset as usize + l.layout.offset(bx, by, 0) as usize;
                raw[at..at + b.len()].copy_from_slice(&b);
            }
        }
    }
    let mut code = initial();
    for (i, &v) in addr.iter().enumerate() {
        code[i * 2..i * 2 + 2].copy_from_slice(&mov(i as u32, v));
    }
    let site = code.len();
    let op = opcodes::MIMG.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
    let mask = if name.starts_with("image_gather4") || name.contains("_c") {
        1
    } else if name == "image_get_lod" {
        3
    } else {
        15
    };
    code.extend([0xf000_0000 | op << 18 | mask << 8, 4 << 8 | 2 << 21]);
    Case {
        code: finish(code),
        sites: vec![site],
        bindings: Bindings {
            resources: vec![r],
            samplers: if name.starts_with("image_load") {
                Vec::new()
            } else {
                vec![Sampler::new(s).unwrap()]
            },
        },
        raw,
        name,
    }
}

/// The packed linear bytes the host image must receive, level after level.
fn packed(t: &[u32; 8], block: &dyn Fn(u32, u32, u32) -> Vec<u8>) -> Vec<u8> {
    let r = Resource::new(t).unwrap();
    let edge = if r.host_format().unwrap().is_block() { 4 } else { 1 };
    let d = r.descriptor();
    let mut out = Vec::new();
    for l in 0..=d.last_level() {
        for by in 0..(d.height() >> l).max(1).div_ceil(edge) {
            for bx in 0..(d.width() >> l).max(1).div_ceil(edge) {
                out.extend(block(l, bx, by));
            }
        }
    }
    out
}

// ---- Independent encoders and reference decoders -------------------------

struct Bits(u128, u32);
impl Bits {
    fn put(&mut self, v: u32, n: u32) {
        self.0 |= u128::from(v & ((1u64 << n) - 1) as u32) << self.1;
        self.1 += n;
    }
    fn bytes(self) -> Vec<u8> {
        assert_eq!(self.1, 128);
        self.0.to_le_bytes().to_vec()
    }
}

fn bc1(c0: u16, c1: u16, idx: [u8; 16]) -> Vec<u8> {
    let bits = idx
        .iter()
        .enumerate()
        .fold(0u32, |v, (i, &x)| v | u32::from(x) << (2 * i));
    [c0.to_le_bytes(), c1.to_le_bytes()]
        .concat()
        .into_iter()
        .chain(bits.to_le_bytes())
        .collect()
}
fn alpha_block(a0: u8, a1: u8, idx: [u8; 16]) -> Vec<u8> {
    let bits = idx
        .iter()
        .enumerate()
        .fold(0u64, |v, (i, &x)| v | u64::from(x) << (3 * i));
    [a0, a1].into_iter().chain(bits.to_le_bytes()[..6].iter().copied()).collect()
}
fn rgb565(c: u16) -> [f32; 3] {
    [
        f32::from(c >> 11) / 31.,
        f32::from(c >> 5 & 63) / 63.,
        f32::from(c & 31) / 31.,
    ]
}
/// S3TC colour: `punch` is BC1's three-colour mode when c0 <= c1.
fn bc1_texel(b: &[u8], i: usize, punch: bool) -> [f32; 4] {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let index = u32::from_le_bytes(b[4..8].try_into().unwrap()) >> (2 * i) & 3;
    let (p, q) = (rgb565(c0), rgb565(c1));
    let mix = |a: f32, b: f32, n: f32| [0, 1, 2].map(|k| (p[k] * a + q[k] * b) / n);
    let rgb = match (index, !punch || c0 > c1) {
        (0, _) => p,
        (1, _) => q,
        (2, true) => mix(2., 1., 3.),
        (3, true) => mix(1., 2., 3.),
        (2, false) => mix(1., 1., 2.),
        _ => return [0., 0., 0., 0.],
    };
    [rgb[0], rgb[1], rgb[2], 1.]
}
fn alpha_texel(b: &[u8], i: usize, signed: bool) -> f32 {
    let mut bits = [0u8; 8];
    bits[..6].copy_from_slice(&b[2..8]);
    let index = (u64::from_le_bytes(bits) >> (3 * i) & 7) as usize;
    let (a0, a1, scale, lo, hi) = if signed {
        let v = |x: u8| f32::from((x as i8).max(-127));
        (v(b[0]), v(b[1]), 127., -127., 127.)
    } else {
        (f32::from(b[0]), f32::from(b[1]), 255., 0., 255.)
    };
    let eight = if signed {
        (b[0] as i8) > (b[1] as i8)
    } else {
        b[0] > b[1]
    };
    let v = match index {
        0 => a0,
        1 => a1,
        k if eight => ((8 - k) as f32 * a0 + (k - 1) as f32 * a1) / 7.,
        6 => lo,
        7 => hi,
        k => ((6 - k) as f32 * a0 + (k - 1) as f32 * a1) / 5.,
    };
    v / scale
}

/// BC7 mode 6: one subset, RGBA 7-bit endpoints with a p-bit each, 4-bit indices.
fn bc7_mode6(e: [[u32; 4]; 2], p: [u32; 2], idx: [u8; 16]) -> Vec<u8> {
    let mut b = Bits(0, 0);
    b.put(1 << 6, 7);
    for c in 0..4 {
        b.put(e[0][c], 7);
        b.put(e[1][c], 7);
    }
    b.put(p[0], 1);
    b.put(p[1], 1);
    assert!(idx[0] < 8, "anchor index has an implicit zero MSB");
    b.put(u32::from(idx[0]), 3);
    for &x in &idx[1..] {
        b.put(u32::from(x), 4);
    }
    b.bytes()
}
const W4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];
fn bc7_mode6_texel(e: [[u32; 4]; 2], p: [u32; 2], idx: u8) -> [f32; 4] {
    let w = W4[idx as usize];
    let mut out = [0.; 4];
    for (c, v) in out.iter_mut().enumerate() {
        let a = e[0][c] << 1 | p[0];
        let b = e[1][c] << 1 | p[1];
        *v = (((64 - w) * a + w * b + 32) >> 6) as f32 / 255.;
    }
    out
}

/// BC6H mode 11 (mode bits 0b00011): one region, 10-bit untransformed endpoints.
fn bc6_mode11(e: [[u32; 3]; 2], idx: [u8; 16]) -> Vec<u8> {
    let mut b = Bits(0, 0);
    b.put(0b00011, 5);
    for c in 0..3 {
        b.put(e[0][c], 10);
    }
    for c in 0..3 {
        b.put(e[1][c], 10);
    }
    assert!(idx[0] < 8);
    b.put(u32::from(idx[0]), 3);
    for &x in &idx[1..] {
        b.put(u32::from(x), 4);
    }
    b.bytes()
}
fn half(bits: u32) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1. } else { 1. };
    let e = (bits >> 10 & 31) as i32;
    let m = (bits & 1023) as f32;
    sign * if e == 0 {
        m * 2f32.powi(-24)
    } else {
        (1. + m / 1024.) * 2f32.powi(e - 15)
    }
}
fn bc6_mode11_texel(e: [[u32; 3]; 2], idx: u8, signed: bool) -> [f32; 4] {
    let w = W4[idx as usize] as i64;
    let mut out = [0., 0., 0., 1.];
    for (c, v) in out.iter_mut().take(3).enumerate() {
        let unq = |x: u32| -> i64 {
            if signed {
                let x = ((x << 22) as i32 >> 22) as i64;
                let (s, m) = (x < 0, x.abs());
                let u = if m == 0 {
                    0
                } else if m >= (1 << 9) - 1 {
                    0x7fff
                } else {
                    ((m << 15) + 0x4000) >> 9
                };
                if s { -u } else { u }
            } else {
                let x = i64::from(x);
                if x == 0 {
                    0
                } else if x == 1023 {
                    0xffff
                } else {
                    ((x << 16) + 0x8000) >> 10
                }
            }
        };
        let mixed = ((64 - w) * unq(e[0][c]) + w * unq(e[1][c]) + 32) >> 6;
        let bits = if signed {
            if mixed < 0 {
                0x8000 | (((-mixed) * 31) >> 5) as u32
            } else {
                ((mixed * 31) >> 5) as u32
            }
        } else {
            ((mixed * 31) >> 6) as u32
        };
        *v = half(bits);
    }
    out
}

fn srgb(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

// ---- CPU: admission, planning, detiling and identity ----------------------

#[test]
fn host_formats_admit_mesa_pairs_and_refuse_the_rest_by_name() {
    for (d, n) in [(35, 0), (35, 9), (36, 9), (37, 0), (38, 1), (39, 1), (40, 0), (40, 1), (41, 9)] {
        let r = Resource::new(&tsharp(d, n, 64, 64, 1, THIN_1D)).unwrap();
        assert!(r.host_format().unwrap().is_block());
        assert_eq!(r.component_layout().0, 0, "no software component layout");
    }
    let r = Resource::new(&tsharp(9, 0, 64, 64, 1, THIN_1D)).unwrap();
    assert_eq!(r.host_format(), Some(HostFormat::Rgb10A2));
    let mut words = tsharp(35, 0, 64, 64, 1, THIN_1D);
    for n in [1, 4, 7] {
        words[1] = 35 << 20 | n << 26;
        assert_eq!(
            Resource::new(&words).unwrap_err().reason(),
            "block-compressed image NUM_FORMAT outside Mesa's BCn translation"
        );
    }
    words[1] = 9 << 20 | 1 << 26;
    assert!(Resource::new(&words).is_err());
    let words = tsharp(37, 0, 64, 64, 1, THIN_1D);
    assert_eq!(
        Resource::new(&words[..4]).unwrap_err().reason(),
        "R128 host-decoded (BCn/2_10_10_10) image"
    );
}

fn checker_bc1(level: u32, bx: u32, by: u32) -> Vec<u8> {
    // Distinct endpoints per level and block, a fixed index pattern.
    let c0 = (0xf800 | (bx * 5 + level) << 5 | (by * 3 + 1)) as u16;
    let c1 = (0x0400 | level << 11 | by << 1) as u16;
    bc1(c0, c1, [0, 1, 2, 3, 1, 0, 3, 2, 2, 3, 0, 1, 3, 2, 1, 0])
}
fn checker_bc3(level: u32, bx: u32, by: u32) -> Vec<u8> {
    let mut a = alpha_block((200 + bx) as u8, (10 + by + level) as u8, [7, 6, 5, 4, 3, 2, 1, 0, 0, 1, 2, 3, 4, 5, 6, 7]);
    a.extend(checker_bc1(level, bx, by));
    a
}

#[test]
fn host_snapshots_detile_every_level_and_tiling_into_packed_blocks() {
    for (dfmt, block) in [
        (35u32, &checker_bc1 as &dyn Fn(u32, u32, u32) -> Vec<u8>),
        (37, &checker_bc3),
    ] {
        for tile in [LINEAR, THIN_1D, thin_2d()] {
            for (w, h, levels) in [(64, 64, 4), (13, 7, 3), (256, 128, 6)] {
                let t = tsharp(dfmt, 0, w, h, levels, tile);
                let c = host_case("image_sample_l", t, sampler(true, 2, 2, 0), &[0, 0, 0], block);
                let (routes, textures, reasons) = plan(&c, false);
                assert!(reasons.is_empty(), "{reasons:?}");
                assert_eq!(routes[&(c.sites[0], 0, 0)].1, SampleType::NativeFloat);
                let data = &textures[0].data;
                assert_eq!(data.levels, levels);
                assert_eq!((data.width, data.height), (w, h));
                assert_eq!(
                    data.format,
                    opgpu_vulkan::host_texture_format(dfmt, 0).unwrap()
                );
                assert!(data.tiled.is_none(), "no GPU conversion plan for blocks");
                assert_eq!(
                    &*data.pixels,
                    &packed(&t, block)[..],
                    "dfmt={dfmt} tile={tile} {w}x{h}x{levels}"
                );
                assert_eq!(textures[0].sampler.max_level, levels - 1);
                assert!(!textures[0].sampler.mip_linear, "GCN mip weight stays in the shader");
                // gpu_tiling does not change the host route.
                let (_, gpu, _) = plan(&c, true);
                assert_eq!(gpu[0].data.pixels, data.pixels);
            }
        }
    }
}

#[test]
fn host_snapshot_identity_covers_every_level_of_the_chain() {
    let t = tsharp(35, 0, 64, 64, 4, THIN_1D);
    let c = host_case("image_sample_l", t, sampler(false, 1, 2, 0), &[0, 0, 0], &checker_bc1);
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
        let (_, textures, reasons) = cache.plan_imported_with_reasons(
            &images,
            &p,
            &maps,
            pages,
            1,
            |_, _, _, _| true,
            None,
        );
        assert!(reasons.is_empty());
        (textures[0].data.clone(), cache.stats.clone())
    };
    let (first, _) = run(&pages);
    let (again, stats) = run(&pages);
    assert_eq!(first.id, again.id, "unchanged chain keeps its version");
    assert_eq!(stats.generation_hits, 1);
    // Change one byte of the last level only: mip zero alone must not decide.
    let r = &c.bindings.resources[0];
    let last = r.surface().levels.last().unwrap();
    let at = last.offset + last.layout.offset(0, 0, 0);
    pages.write(1, at, &[c.raw[at as usize] ^ 0xff]).unwrap();
    let (changed, stats) = run(&pages);
    assert_ne!(changed.id, first.id);
    assert_eq!(changed.allocation, first.allocation);
    let tail = first.pixels.len() - opgpu_vulkan::host_level_bytes((4, 8), 64, 64, 3);
    assert_eq!(changed.pixels[tail], first.pixels[tail] ^ 0xff);
    assert_eq!(changed.pixels[..tail], first.pixels[..tail]);
    assert_eq!(stats.detiles, 2);
}

#[test]
fn host_routes_refuse_unadmitted_features_and_never_fall_back_to_software() {
    let bc1_t = tsharp(35, 0, 64, 64, 1, THIN_1D);
    let bc4_t = tsharp(38, 0, 64, 64, 1, THIN_1D);
    for (name, t, s, expected) in [
        ("image_load", bc1_t, sampler(false, 0, 2, 0), NativeReason::Load),
        ("image_sample_c_l", bc1_t, sampler(false, 0, 2, 0), NativeReason::Comparison),
        ("image_sample_l", bc1_t, sampler(false, 0, 3, 0), NativeReason::AddressMode),
        ("image_sample_l", bc4_t, sampler(false, 0, 6, 1), NativeReason::HostFormatFeature),
    ] {
        let addr = [0.5f32.to_bits(), 0.5f32.to_bits(), 0, 0];
        let c = host_case(name, t, s, &addr, &checker_bc1);
        let (routes, _, reasons) = plan(&c, false);
        assert!(routes.is_empty(), "{name}");
        assert_eq!(reasons[&(c.sites[0], 0, 0)], expected, "{name}");
        let p = Program::build(&c.code, Kind::Shader).unwrap();
        let mut a = abi()
            .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
            .with_native_reasons(reasons);
        let error = opgpu_gcn_spirv::compile(&p, &mut a).unwrap_err().to_string();
        assert!(error.contains("no software decode"), "{name}: {error}");
    }
    let mut mixed = sampler(false, 0, 2, 0);
    mixed[2] |= 1 << 20;
    let c = host_case("image_sample_l", bc1_t, mixed, &[0, 0, 0], &checker_bc1);
    assert_eq!(plan(&c, false).2[&(c.sites[0], 0, 0)], NativeReason::MixedMinMag);
    // A host without BCn (no textureCompressionBC) refuses by name.
    let c = host_case("image_sample_l", bc1_t, sampler(true, 0, 2, 0), &[0, 0, 0], &checker_bc1);
    let bc1_format = opgpu_vulkan::host_texture_format(35, 0).unwrap();
    let (routes, _, reasons) = plan_supported(&c, false, |f, _, _, _| f != bc1_format);
    assert!(routes.is_empty());
    assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::HostFormat);
    // With a route, translation samples natively and emits no software taps.
    let (compiled, _, textures) = compile_case(&c, true);
    assert_eq!(compiled.shape.lowering.native_samples, 1);
    assert_eq!(compiled.shape.lowering.software_samples, 0);
    assert_eq!(compiled.shape.lowering.hybrid_samples, 0);
    assert_eq!(textures.len(), 1);
}

#[test]
fn host_anisotropic_routes_state_the_level_range_in_the_vulkan_sampler() {
    let t = tsharp(35, 0, 64, 64, 4, THIN_1D);
    let at = [0.3f32.to_bits(), 0.6f32.to_bits()];
    for (mip, max_level, blend) in [(0, 0, false), (1, 3, false), (2, 3, true)] {
        let c = host_case("image_sample", t, aniso(2, mip), &at, &checker_bc1);
        let (compiled, _, textures) = compile_case(&c, true);
        assert_eq!(compiled.shape.lowering.native_samples, 1);
        let s = textures[0].sampler;
        assert_eq!((s.max_anisotropy, s.max_level, s.mip_linear), (4, max_level, blend));
    }
    // Bias, explicit LOD or a lower LOD clamp leave the aniso quality profile.
    let mut clamp_min = aniso(2, 2);
    clamp_min[1] |= 256;
    for (name, s) in [("image_sample_b", aniso(2, 2)), ("image_sample_l", aniso(2, 2)), ("image_sample", clamp_min)] {
        let c = host_case(name, t, s, &[0, at[0], at[1]], &checker_bc1);
        let (_, _, reasons) = plan(&c, false);
        assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::Anisotropy, "{name}");
    }
}

#[test]
fn host_mip_and_lod_forms_translate_without_software_levels() {
    let t = tsharp(37, 9, 64, 64, 4, THIN_1D);
    for (name, s, addr) in [
        ("image_sample_l", sampler(true, 2, 2, 0), vec![0.3f32.to_bits(), 0.6f32.to_bits(), 1.5f32.to_bits()]),
        ("image_sample_l", sampler(false, 1, 0, 0), vec![0.3f32.to_bits(), 0.6f32.to_bits(), 1.5f32.to_bits()]),
        ("image_sample_lz", sampler(true, 2, 1, 0), vec![0.3f32.to_bits(), 0.6f32.to_bits()]),
        ("image_sample", sampler(true, 2, 2, 0), vec![0.3f32.to_bits(), 0.6f32.to_bits()]),
        ("image_sample_b", sampler(true, 1, 6, 2), vec![0.5f32.to_bits(), 0.3f32.to_bits(), 0.6f32.to_bits()]),
        ("image_sample_o", sampler(true, 2, 2, 0), vec![0x0000_0301, 0.3f32.to_bits(), 0.6f32.to_bits()]),
    ] {
        let c = host_case(name, t, s, &addr, &checker_bc3);
        let (compiled, _, textures) = compile_case(&c, true);
        assert_eq!(compiled.shape.lowering.native_samples, 1, "{name}");
        assert_eq!(compiled.shape.lowering.software_levels, 0, "{name}");
        assert_eq!(compiled.shape.lowering.software_taps, 0, "{name}");
        assert_eq!(textures[0].data.levels, 4);
    }
}

// ---- GPU: the translated module sampling the host image -------------------

/// Exact 32-bit result of channel `k` of the T#: DST_SEL X selects it and the
/// shader exports its bits through an RGBA8 target (pack_result_bits).
fn channel(gpu: &opgpu_vulkan::Vk, c: &Case, k: u32) -> f32 {
    let mut words = c.bindings.resources[0].words().to_vec();
    words[3] = (words[3] & !7) | (4 + k);
    let mut c = Case {
        code: c.code.clone(),
        sites: c.sites.clone(),
        bindings: Bindings {
            resources: vec![Resource::new(&words).unwrap()],
            samplers: c.bindings.samplers.clone(),
        },
        raw: c.raw.clone(),
        name: c.name,
    };
    pack_result_bits(&mut c);
    let px = render_pixels_supported(gpu, &c, true, false, |f, l, w, h| {
        gpu.supports_texture(f, l, w, h)
    });
    // pack_result_bits exports little-endian bytes as RGBA; the B8G8R8A8
    // target is read back without a swizzle.
    f32::from_bits(u32::from_le_bytes([px[2], px[1], px[0], px[3]]))
}

fn texel_coords(w: u32, h: u32, level: u32, x: u32, y: u32) -> [u32; 2] {
    let (w, h) = ((w >> level).max(1) as f32, (h >> level).max(1) as f32);
    [((x as f32 + 0.5) / w).to_bits(), ((y as f32 + 0.5) / h).to_bits()]
}

fn sample_l(
    t: [u32; 8],
    level: u32,
    x: u32,
    y: u32,
    s: [u32; 4],
    block: &dyn Fn(u32, u32, u32) -> Vec<u8>,
) -> Case {
    let d = Resource::new(&t).unwrap().descriptor();
    let [u, v] = texel_coords(d.width(), d.height(), level, x, y);
    host_case("image_sample_l", t, s, &[u, v, (level as f32).to_bits()], block)
}

fn check(gpu: &opgpu_vulkan::Vk, c: &Case, expected: [f32; 4], tolerance: f32, what: &str) {
    for k in 0..4 {
        let got = channel(gpu, c, k);
        assert!(
            (got - expected[k as usize]).abs() <= tolerance,
            "{what}: channel {k} got {got} expected {}",
            expected[k as usize]
        );
    }
}

#[test]
#[ignore = "requires headless Vulkan with textureCompressionBC; authored blocks only"]
fn host_format_gpu_samples_match_independent_decoders() {
    let gpu = opgpu_vulkan::Vk::new().expect("headless Vulkan");
    gpu.set_deferred(true);
    let bc = opgpu_vulkan::host_texture_format(35, 0).unwrap();
    assert!(
        gpu.supports_texture(bc, true, 64, 64),
        "device {} lacks BCn sampling (textureCompressionBC)",
        gpu.name
    );
    let point = sampler(false, 1, 2, 0);
    let one = 1. / 255.;
    // BC1: four-colour, punch-through three-colour mode with transparent black.
    let idx = [0, 1, 2, 3, 3, 2, 1, 0, 0, 0, 3, 3, 1, 1, 2, 2];
    let four = bc1(0xf81f, 0x07e0, idx);
    let three = bc1(0x07e0, 0xf81f, idx);
    for (name, block, punch) in [("bc1_four", &four, true), ("bc1_three", &three, true)] {
        let t = tsharp(35, 0, 16, 16, 1, THIN_1D);
        for i in [0usize, 2, 3, 6] {
            let (x, y) = ((i % 4) as u32, (i / 4) as u32);
            let c = sample_l(t, 0, x, y, point, &|_, _, _| block.clone());
            check(&gpu, &c, bc1_texel(block, i, punch), 2. * one, &format!("{name} texel {i}"));
        }
    }
    // BC2 colour never uses the punch-through mode; explicit 4-bit alpha.
    let alpha: u64 = (0..16).fold(0, |v, i| v | (i as u64 ^ 5) << (4 * i));
    let bc2: Vec<u8> = alpha.to_le_bytes().iter().copied().chain(three.clone()).collect();
    // BC3 alpha: eight-value and six-value modes.
    let bc3_8: Vec<u8> = alpha_block(240, 16, [0, 1, 2, 3, 4, 5, 6, 7, 7, 6, 5, 4, 3, 2, 1, 0])
        .into_iter()
        .chain(four.clone())
        .collect();
    let bc3_6: Vec<u8> = alpha_block(16, 240, [0, 1, 2, 3, 4, 5, 6, 7, 7, 6, 5, 4, 3, 2, 1, 0])
        .into_iter()
        .chain(four.clone())
        .collect();
    for (name, dfmt, block) in [("bc2", 36, &bc2), ("bc3_eight", 37, &bc3_8), ("bc3_six", 37, &bc3_6)] {
        let t = tsharp(dfmt, 0, 16, 16, 1, THIN_1D);
        for i in [1usize, 3, 6, 7, 9, 14] {
            let (x, y) = ((i % 4) as u32, (i / 4) as u32);
            let c = sample_l(t, 0, x, y, point, &|_, _, _| block.clone());
            let mut want = bc1_texel(&block[8..], i, false);
            want[3] = if dfmt == 36 {
                (alpha >> (4 * i) & 15) as f32 / 15.
            } else {
                alpha_texel(&block[..8], i, false)
            };
            check(&gpu, &c, want, 2. * one, &format!("{name} texel {i}"));
        }
    }
    // BC4/BC5: unsigned and signed endpoints; -128 reads as -1.
    for signed in [false, true] {
        let a = alpha_block(0x80, 0x7f, [0, 1, 2, 3, 4, 5, 6, 7, 0, 1, 2, 3, 4, 5, 6, 7]);
        let b = alpha_block(0x7f, 0x81, [7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0]);
        let scale = if signed { 2. / 127. } else { 2. / 255. };
        for i in [0usize, 1, 2, 6, 7] {
            let (x, y) = ((i % 4) as u32, (i / 4) as u32);
            let t4 = tsharp(38, u32::from(signed), 16, 16, 1, THIN_1D);
            let c = sample_l(t4, 0, x, y, point, &|_, _, _| a.clone());
            check(&gpu, &c, [alpha_texel(&a, i, signed), 0., 0., 1.], scale, &format!("bc4 signed={signed} texel {i}"));
            let t5 = tsharp(39, u32::from(signed), 16, 16, 1, THIN_1D);
            let ab: Vec<u8> = a.iter().chain(&b).copied().collect();
            let c = sample_l(t5, 0, x, y, point, &|_, _, _| ab.clone());
            let want = [alpha_texel(&a, i, signed), alpha_texel(&b, i, signed), 0., 1.];
            check(&gpu, &c, want, scale, &format!("bc5 signed={signed} texel {i}"));
        }
        if signed {
            let t4 = tsharp(38, 1, 16, 16, 1, THIN_1D);
            let c = sample_l(t4, 0, 0, 0, point, &|_, _, _| a.clone());
            assert_eq!(channel(&gpu, &c, 0), -1., "BC4 SNORM -128 is -1");
        }
    }
    // BC6H: the same bits decode differently as UF16 and SF16 (no normalisation).
    let e = [[200, 495, 776], [600, 248, 0]];
    let bc6 = bc6_mode11(e, [0, 15, 7, 3, 9, 12, 1, 2, 4, 5, 6, 8, 10, 11, 13, 14]);
    for signed in [false, true] {
        let t = tsharp(40, u32::from(signed), 16, 16, 1, THIN_1D);
        for (i, index) in [(0usize, 0u8), (1, 15), (2, 7), (4, 9)] {
            let (x, y) = ((i % 4) as u32, (i / 4) as u32);
            let c = sample_l(t, 0, x, y, point, &|_, _, _| bc6.clone());
            let want = bc6_mode11_texel(e, index, signed);
            for k in 0..4 {
                let got = channel(&gpu, &c, k);
                assert!(
                    (got - want[k as usize]).abs() <= want[k as usize].abs() * 2e-3,
                    "bc6 signed={signed} texel {i} channel {k}: got {got} expected {}",
                    want[k as usize]
                );
            }
        }
    }
    // BC7 mode 6 with alpha, UNORM and sRGB.
    let e7 = [[100, 20, 64, 127], [3, 90, 127, 10]];
    let p7 = [1, 0];
    let idx7 = [0, 15, 7, 3, 9, 12, 1, 2, 4, 5, 6, 8, 10, 11, 13, 14];
    let bc7 = bc7_mode6(e7, p7, idx7);
    for nfmt in [0, 9] {
        let t = tsharp(41, nfmt, 16, 16, 1, THIN_1D);
        for i in [0usize, 1, 2, 5] {
            let (x, y) = ((i % 4) as u32, (i / 4) as u32);
            let c = sample_l(t, 0, x, y, point, &|_, _, _| bc7.clone());
            let mut want = bc7_mode6_texel(e7, p7, idx7[i]);
            if nfmt == 9 {
                for v in &mut want[..3] {
                    *v = srgb(*v);
                }
            }
            check(&gpu, &c, want, 2. * one, &format!("bc7 nfmt={nfmt} texel {i}"));
        }
    }
    // Negative controls: the same bytes under a neighbouring format differ.
    let t2 = tsharp(36, 0, 16, 16, 1, THIN_1D);
    let t3 = tsharp(37, 0, 16, 16, 1, THIN_1D);
    // Texel 2: explicit 7/15 versus the six-value interpolation 89.4/255.
    let as_bc2 = channel(&gpu, &sample_l(t2, 0, 2, 0, point, &|_, _, _| bc2.clone()), 3);
    let as_bc3 = channel(&gpu, &sample_l(t3, 0, 2, 0, point, &|_, _, _| bc2.clone()), 3);
    assert!(
        (as_bc2 - 7. / 15.).abs() < 2. / 255. && (as_bc3 - 89.4 / 255.).abs() < 2. / 255.,
        "BC2 explicit alpha is not BC3 interpolated alpha: {as_bc2} {as_bc3}"
    );
    let uf = channel(&gpu, &sample_l(tsharp(40, 0, 16, 16, 1, THIN_1D), 0, 0, 0, point, &|_, _, _| bc6.clone()), 2);
    let sf = channel(&gpu, &sample_l(tsharp(40, 1, 16, 16, 1, THIN_1D), 0, 0, 0, point, &|_, _, _| bc6.clone()), 2);
    assert!(uf > 100. && sf < 0., "BC6H UF16 {uf} versus SF16 {sf} of the same bits");
    eprintln!("synthetic_host_contrast bc2_alpha={as_bc2} bc3_alpha={as_bc3} bc6_uf16={uf} bc6_sf16={sf}");
    // sRGB versus UNORM on the same BC1 block.
    let t = tsharp(35, 9, 16, 16, 1, THIN_1D);
    let c = sample_l(t, 0, 0, 0, point, &|_, _, _| four.clone());
    let u = bc1_texel(&four, 0, true);
    check(&gpu, &c, [srgb(u[0]), srgb(u[1]), srgb(u[2]), 1.], 2. * one, "bc1 srgb");
    // 2_10_10_10 UNORM: distinct sentinels, X in bits 9:0.
    let packed: u32 = 1023 | 512 << 10 | 1 << 20 | 2 << 30;
    let t = tsharp(9, 0, 16, 16, 1, THIN_1D);
    let c = sample_l(t, 0, 5, 3, point, &|_, _, _| packed.to_le_bytes().to_vec());
    check(&gpu, &c, [1., 512. / 1023., 1. / 1023., 2. / 3.], 1e-5, "2_10_10_10");
    eprintln!("synthetic_host_formats device={} ok", gpu.name);
}

#[test]
#[ignore = "requires headless Vulkan with textureCompressionBC; authored blocks only"]
fn host_format_gpu_tiling_mips_and_odd_extents() {
    let gpu = opgpu_vulkan::Vk::new().expect("headless Vulkan");
    gpu.set_deferred(true);
    let one = 1. / 255.;
    // Every block of every level distinct; tiled versus linear layouts.
    for tile in [LINEAR, THIN_1D, thin_2d()] {
        for (w, h, levels) in [(64, 64, 4), (13, 7, 3), (256, 64, 3)] {
            let t = tsharp(37, 0, w, h, levels, tile);
            for (level, x, y) in [(0, 0, 0), (0, w - 1, h - 1), (0, w / 2 + 1, h / 3), (1, 1, 2), (levels - 1, 0, 0)] {
                let (lw, lh) = ((w >> level).max(1), (h >> level).max(1));
                let (x, y) = (x.min(lw - 1), y.min(lh - 1));
                let [u, v] = texel_coords(w, h, level, x, y);
                let c = host_case(
                    "image_sample_l",
                    t,
                    sampler(false, 1, 2, 0),
                    &[u, v, (level as f32).to_bits()],
                    &checker_bc3,
                );
                let b = checker_bc3(level, x / 4, y / 4);
                let i = (y % 4 * 4 + x % 4) as usize;
                let mut want = bc1_texel(&b[8..], i, false);
                want[3] = alpha_texel(&b[..8], i, false);
                check(&gpu, &c, want, 2. * one, &format!("tile={tile} {w}x{h} level={level} ({x},{y})"));
            }
        }
    }
    // Mip selection: each level one solid colour (index 0 everywhere).
    let colours = [0xf800u16, 0x07e0, 0x001f, 0xffff];
    let solid = |level: u32, _: u32, _: u32| bc1(colours[level as usize], 0, [0; 16]);
    let t = tsharp(35, 0, 64, 64, 4, THIN_1D);
    let level = |l: usize| bc1_texel(&bc1(colours[l], 0, [0; 16]), 0, true);
    let at = [0.3f32.to_bits(), 0.6f32.to_bits()];
    for (name, s, lod, want) in [
        ("image_sample_l", sampler(true, 1, 2, 0), 1.0f32, level(1)),
        ("image_sample_l", sampler(true, 1, 2, 0), 1.4, level(1)),
        ("image_sample_l", sampler(true, 1, 2, 0), 1.6, level(2)),
        ("image_sample_l", sampler(true, 0, 2, 0), 2.0, level(0)),
        ("image_sample_l", sampler(true, 1, 2, 0), 7.0, level(3)),
    ] {
        let c = host_case(name, t, s, &[at[0], at[1], lod.to_bits()], &solid);
        check(&gpu, &c, want, 2. * one, &format!("{name} mip={} lod={lod}", s[2] >> 26 & 3));
    }
    // GCN linear mip weight at LOD 1.5 is exactly one half.
    let c = host_case("image_sample_l", t, sampler(true, 2, 2, 0), &[at[0], at[1], 1.5f32.to_bits()], &solid);
    let (a, b) = (level(1), level(2));
    check(&gpu, &c, [0, 1, 2, 3].map(|k| (a[k] + b[k]) / 2.), 2. * one, "trilinear lod 1.5");
    // LZ and an implicit LOD with a constant (zero-derivative) quad: level 0,
    // also through the anisotropic route (sampler-side LOD range and blend).
    for (name, s) in [
        ("image_sample_lz", sampler(true, 2, 2, 0)),
        ("image_sample", sampler(true, 2, 2, 0)),
        ("image_sample", aniso(2, 2)),
    ] {
        let c = host_case(name, t, s, &at, &solid);
        check(&gpu, &c, level(0), 2. * one, name);
    }
    // Texel offsets apply on the selected level's grid (here level 1).
    let t = tsharp(37, 0, 64, 64, 4, THIN_1D);
    for (dx, dy) in [(1i32, 0i32), (0, 3), (-1, 2)] {
        let (x, y) = (5u32, 6u32);
        let [u, v] = texel_coords(64, 64, 1, x, y);
        let offset = (dx as u32 & 63) | (dy as u32 & 63) << 8;
        let c = host_case(
            "image_sample_l_o",
            t,
            sampler(false, 1, 2, 0),
            &[offset, u, v, 1f32.to_bits()],
            &checker_bc3,
        );
        let (x, y) = ((x as i32 + dx) as u32, (y as i32 + dy) as u32);
        let b = checker_bc3(1, x / 4, y / 4);
        let i = (y % 4 * 4 + x % 4) as usize;
        let mut want = bc1_texel(&b[8..], i, false);
        want[3] = alpha_texel(&b[..8], i, false);
        check(&gpu, &c, want, 2. * one, &format!("offset ({dx},{dy}) at level 1"));
    }
    eprintln!("synthetic_host_tiling device={} ok", gpu.name);
}

#[test]
fn host_lod_queries_need_no_texels_or_device_format_support() {
    for (df, nf) in [
        (35, 0),
        (35, 9),
        (36, 0),
        (37, 0),
        (38, 0),
        (39, 1),
        (40, 0),
        (41, 0),
        (9, 0),
    ] {
        let t = tsharp(df, nf, 64, 64, 4, THIN_1D);
        let c = host_case(
            "image_get_lod",
            t,
            sampler(true, 2, 2, 0),
            &[0, 0],
            &|_, _, _| {
                vec![
                    0;
                    if df == 9 {
                        4
                    } else if matches!(df, 35 | 38) {
                        8
                    } else {
                        16
                    }
                ]
            },
        );
        // The native capability callback rejects every format. Query arithmetic
        // must still compile, with neither snapshots nor software texel taps.
        let (compiled, _, textures) = compile_case_supported(&c, true, false, |_, _, _, _| false);
        assert!(textures.is_empty());
        assert_eq!(compiled.shape.lowering.software_taps, 0);
        assert_eq!(compiled.shape.lowering.software_levels, 0);
        assert_eq!(compiled.shape.spirv.image, 0);
        let (maps, pages) = (Mappings::default(), PageImages::default());
        let p = Program::build(&c.code, Kind::Shader).unwrap();
        let images = BTreeMap::from([(c.sites[0], c.bindings.clone())]);
        let mut cache = crate::native_textures::Cache::default();
        let (routes, textures, _) = cache.plan_imported_with_reasons(
            &images,
            &p,
            &maps,
            &pages,
            1,
            |_, _, _, _| true,
            None,
        );
        assert!(routes.is_empty() && textures.is_empty());
        assert_eq!(cache.stats.checked_bytes, 0);
    }
}

#[test]
fn packed_float_and_srgb_views_preserve_guest_bytes_and_require_host_formats() {
    for (dfmt, nfmt, expected) in [
        (6, 7, HostFormat::Rgb11Float),
        (10, 9, HostFormat::Rgba8Srgb),
    ] {
        for tile in [LINEAR, THIN_1D, thin_2d()] {
            // Every component and level has distinct bits. No CPU gamma or
            // float conversion may run before the native texture unit.
            let texel = |l: u32, x: u32, y: u32| {
                (0xa5c3_007fu32 ^ (l << 16) ^ (x << 8) ^ y)
                    .to_le_bytes()
                    .to_vec()
            };
            let t = tsharp(dfmt, nfmt, 32, 16, 3, tile);
            let c = host_case(
                "image_sample_l",
                t,
                sampler(true, 2, 2, 0),
                &[0, 0, 0],
                &texel,
            );
            assert_eq!(c.bindings.resources[0].host_format(), Some(expected));
            assert!(!expected.is_block());
            let (compiled, _, textures) = compile_case(&c, true);
            assert_eq!(compiled.shape.lowering.native_samples, 1);
            assert_eq!(compiled.shape.lowering.software_samples, 0);
            assert_eq!(
                textures[0].data.format,
                opgpu_vulkan::host_texture_format(dfmt, nfmt).unwrap()
            );
            assert_eq!(&*textures[0].data.pixels, &packed(&t, &texel));
            let (routes, _, reasons) = plan_supported(&c, false, |_, _, _, _| false);
            assert!(routes.is_empty());
            assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::HostFormat);
            let p = Program::build(&c.code, Kind::Shader).unwrap();
            let mut a = abi()
                .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
                .with_native_reasons(reasons);
            assert!(opgpu_gcn_spirv::compile(&p, &mut a)
                .unwrap_err()
                .to_string()
                .contains("no software decode"));
        }
    }
}

#[test]
#[ignore = "requires headless Vulkan; authored texels only"]
fn packed_float_and_srgb_gpu_samples_decode_channels_and_alpha() {
    let gpu = opgpu_vulkan::Vk::new().expect("headless Vulkan");
    // Distinct exact positive values: R=1, G=2, B=0.5. GCN's reversed
    // packed name must not swap R and B in Vulkan.
    let bits = 15u32 << 6 | (16 << 6) << 11 | (14 << 5) << 22;
    for tile in [LINEAR, THIN_1D, thin_2d()] {
        let t = tsharp(6, 7, 16, 16, 1, tile);
        let c = sample_l(t, 0, 5, 3, sampler(false, 0, 2, 0), &|_, _, _| {
            bits.to_le_bytes().to_vec()
        });
        check(&gpu, &c, [1., 2., 0.5, 1.], 1e-5, "10_11_11 FLOAT");
        let t = tsharp(10, 9, 16, 16, 1, tile);
        let c = sample_l(t, 0, 5, 3, sampler(false, 0, 2, 0), &|_, _, _| {
            vec![128, 64, 32, 192]
        });
        check(
            &gpu,
            &c,
            [
                srgb(128. / 255.),
                srgb(64. / 255.),
                srgb(32. / 255.),
                192. / 255.,
            ],
            1. / 255.,
            "RGBA8 sRGB with linear alpha",
        );
    }
}

fn advanced_compile(c: &Case, min_lod: bool) -> (Compilation, Vec<opgpu_vulkan::TextureBinding>) {
    let (routes, textures, reasons) = plan(c, false);
    let mut a = abi()
        .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
        .with_native_images(routes)
        .with_native_reasons(reasons)
        .with_shader_resource_min_lod(min_lod);
    (build(&c.code, &mut a), textures)
}

fn image_ops(words: &[u32], op: opgpu_gcn_spirv::rspirv::spirv::Op) -> usize {
    let m = opgpu_gcn_spirv::rspirv::dr::load_words(words).unwrap();
    m.all_inst_iter().filter(|i| i.class.opcode == op).count()
}

#[test]
fn native_gather_gradients_use_real_image_instructions_and_named_bc_refusals() {
    use opgpu_gcn_spirv::rspirv::{
        dr::Operand,
        spirv::{ImageOperands, Op},
    };
    for (dfmt, nfmt, block) in [
        (35, 0, checker_bc1 as fn(u32, u32, u32) -> Vec<u8>),
        (37, 9, checker_bc3 as fn(u32, u32, u32) -> Vec<u8>),
    ] {
        let t = tsharp(dfmt, nfmt, 64, 64, 1, THIN_1D);
        for name in [
            "image_gather4",
            "image_gather4_l",
            "image_gather4_b",
            "image_gather4_c_o",
            "image_gather4_lz_o",
        ] {
            let mut addr = Vec::new();
            if name.ends_with("_o") {
                addr.push(0x003f);
            }
            if name.split('_').any(|p| p == "b") {
                addr.push(0);
            }
            if name.split('_').any(|p| p == "c") {
                addr.push(0.5f32.to_bits());
            }
            addr.extend([0.3f32, 0.6].map(f32::to_bits));
            if name.split('_').any(|p| p == "l") {
                addr.push(0);
            }
            let c = host_case(name, t, sampler(false, 0, 6, 1), &addr, &block);
            let (compiled, textures) = advanced_compile(&c, false);
            assert_eq!(image_ops(&compiled.words, Op::ImageGather), 1, "{name}");
            assert_eq!(textures[0].sampler.compare, None);
            assert_eq!(compiled.shape.lowering.software_taps, 0);
        }
        let multi = tsharp(dfmt, nfmt, 64, 64, 4, THIN_1D);
        let addr = [1. / 64., 0., 0., 1. / 64., 0.3, 0.6, 1.].map(f32::to_bits);
        for name in [
            "image_sample_d",
            "image_sample_cd",
            "image_sample_d_cl",
            "image_sample_cd_cl",
            "image_sample_cl",
        ] {
            let c = host_case(name, multi, sampler(true, 2, 2, 0), &addr, &block);
            let (compiled, textures) = advanced_compile(&c, true);
            let m = opgpu_gcn_spirv::rspirv::dr::load_words(&compiled.words).unwrap();
            let inst = m
                .all_inst_iter()
                .find(|i| i.class.opcode == Op::ImageSampleExplicitLod)
                .unwrap();
            let expected = ImageOperands::GRAD
                | if name.ends_with("_cl") {
                    ImageOperands::MIN_LOD
                } else {
                    ImageOperands::NONE
                };
            assert!(
                inst.operands.contains(&Operand::ImageOperands(expected)),
                "{name}: {inst:?}"
            );
            assert_eq!(textures[0].sampler.max_level, 3);
            assert!(textures[0].sampler.mip_linear);
        }
        for name in ["image_gather4_l", "image_sample_d_o", "image_sample_c_d"] {
            let c = host_case(name, multi, sampler(true, 2, 2, 0), &addr, &block);
            let (routes, _, reasons) = plan(&c, false);
            assert!(routes.is_empty());
            assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::GradientFeature);
        }
    }
}

fn depth_sampling_case(name: &'static str) -> Case {
    // Exact 32-bit scalar FLOAT, a real D32 image (colour formats use shader comparison).
    let raw = tsharp(4, 7, 64, 64, 1, THIN_1D);
    let r = Resource::new(&raw).unwrap();
    let mut c = case(name, 8, 0, 6, false, 0, [0.25, 0.5]);
    c.bindings.resources[0] = r;
    c.raw = vec![0; c.bindings.resources[0].surface().bytes as usize];
    for y in 0..64 {
        for x in 0..64 {
            let at = c.bindings.resources[0].surface().levels[0]
                .layout
                .offset(x, y, 0) as usize;
            c.raw[at..at + 4].copy_from_slice(&((x + y) as f32 / 128.).to_bits().to_le_bytes());
        }
    }
    c
}

#[test]
fn comparison_gather_uses_dref_only_with_a_depth_view_and_comparison_sampler() {
    use opgpu_gcn_spirv::rspirv::spirv::Op;
    let c = depth_sampling_case("image_gather4_c_lz");
    let (compiled, textures) = advanced_compile(&c, false);
    assert_eq!(image_ops(&compiled.words, Op::ImageDrefGather), 1);
    assert_eq!(image_ops(&compiled.words, Op::ImageGather), 0);
    assert_eq!(textures[0].data.format, 126); // D32_SFLOAT
    assert_eq!(textures[0].sampler.compare, Some(3));
    assert!(textures[0].data.tiled.is_none());
    assert_eq!(textures[0].data.pixels.len(), 64 * 64 * 4);
    for name in [
        "image_sample_c_d",
        "image_sample_c_cd",
        "image_sample_c_d_cl",
        "image_sample_c_cd_cl",
        "image_sample_c_cl",
    ] {
        let mut sample = case(name, 8, 0, 6, false, 0, [0.25, 0.5]);
        sample.bindings = c.bindings.clone();
        let mut s = sample.bindings.samplers[0].words();
        s[2] &= !((3 << 20) | (3 << 22)); // Native Dref Grad requires point XY.
        sample.bindings.samplers[0] = Sampler::new(s).unwrap();
        sample.raw = c.raw.clone();
        let (compiled, textures) = advanced_compile(&sample, true);
        assert_eq!(
            image_ops(&compiled.words, Op::ImageSampleDrefExplicitLod),
            1,
            "{name}"
        );
        assert_eq!(textures[0].sampler.compare, Some(3));
    }
    // Device format rejection must not substitute a colour comparison view.
    let (routes, _, reasons) = super::plan_supported(&c, false, |f, _, _, _| f != 126);
    assert!(routes.is_empty());
    assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::DeviceCapability);
}

#[test]
#[ignore = "requires Vulkan; real D32 comparison gather/Grad against exact shader comparison"]
fn native_dref_gather_and_gradients_match_exact_pixels() {
    let gpu = opgpu_vulkan::Vk::new().expect("Vulkan driver required");
    for name in ["image_gather4_c_lz", "image_sample_c_d", "image_sample_c_cd"] {
        let mut c = depth_sampling_case(name);
        let mut s = c.bindings.samplers[0].words();
        s[2] &= !((3 << 20) | (3 << 22));
        c.bindings.samplers[0] = Sampler::new(s).unwrap();
        pack_result_bits(&mut c);
        assert_eq!(super::render_pixels(&gpu, &c, true), super::render_pixels(&gpu, &c, false), "{name}");
    }
}

// ---- S35 ln21: border taps of formats with fewer than four components ------

/// The same T# with DST_SEL `sel` (word 3 bits 11:0; 0/1 constant, 4.. X..W).
fn with_sel(mut t: [u32; 8], sel: [u32; 4]) -> [u32; 8] {
    t[3] = t[3] & !0xfff | sel[0] | sel[1] << 3 | sel[2] << 6 | sel[3] << 9;
    t
}

/// BC5: R block decodes 200/255 and G block 60/255 at every texel.
fn bc5_solid(_: u32, _: u32, _: u32) -> Vec<u8> {
    [alpha_block(200, 0, [0; 16]), alpha_block(60, 0, [0; 16])].concat()
}
/// BC4: 200/255 at every texel.
fn bc4_solid(_: u32, _: u32, _: u32) -> Vec<u8> {
    alpha_block(200, 0, [0; 16])
}
/// 10_11_11 FLOAT: R=1, G=2, B=0.5 at every texel (exact in all three fields).
fn rgb11_solid(_: u32, _: u32, _: u32) -> Vec<u8> {
    (15u32 << 6 | (16 << 6) << 11 | (14 << 5) << 22).to_le_bytes().to_vec()
}

/// LN21's host profiles with a CLAMP_BORDER sampler (S# [182, ..]): BC5
/// DST_SEL [X,Y,0,1], 10_11_11 [X,Y,Z,1]; plus BC4 [X,X,X,1] and BC6H.
#[allow(clippy::type_complexity)]
fn border_formats() -> [(&'static str, u32, u32, [u32; 4], fn(u32, u32, u32) -> Vec<u8>); 4] {
    [
        ("bc5", 39, 0, [4, 5, 0, 1], bc5_solid),
        ("bc4", 38, 0, [4, 4, 4, 1], bc4_solid),
        ("10_11_11", 6, 7, [4, 5, 6, 1], rgb11_solid),
        ("bc6h", 40, 0, [4, 5, 6, 1], bc5_solid_bc6),
    ]
}
/// A BC6H mode-11 block (any valid bits; only routing is checked off-GPU).
fn bc5_solid_bc6(_: u32, _: u32, _: u32) -> Vec<u8> {
    bc6_mode11([[200, 495, 776], [600, 248, 0]], [0; 16])
}

#[test]
fn host_border_taps_admit_fewer_components_when_dst_sel_reads_only_stored_ones() {
    let at = [0.3f32.to_bits(), 0.6f32.to_bits()];
    for (what, dfmt, nfmt, sel, block) in border_formats() {
        for border in 0..3 {
            for (name, linear, addr) in [
                ("image_sample", true, vec![at[0], at[1]]),
                ("image_sample_lz", true, vec![at[0], at[1]]),
                ("image_sample_l", false, vec![at[0], at[1], 0]),
                ("image_sample_b", true, vec![0, at[0], at[1]]),
            ] {
                let t = with_sel(tsharp(dfmt, nfmt, 64, 64, 3, THIN_1D), sel);
                let s = sampler(linear, 1, 6, border);
                let c = host_case(name, t, s, &addr, &block);
                let (routes, _, reasons) = plan(&c, false);
                assert!(reasons.is_empty(), "{what} {name} border={border}: {reasons:?}");
                assert_eq!(routes.len(), 1, "{what} {name}");
                let (compiled, _, textures) = compile_case(&c, true);
                assert_eq!(compiled.shape.lowering.native_samples, 1, "{what} {name}");
                assert_eq!(compiled.shape.lowering.software_samples, 0, "{what} {name}");
                assert_eq!(textures[0].sampler.border, border, "{what} {name}");
                assert_eq!(textures[0].sampler.address[..2], [6, 6], "{what} {name}");
            }
        }
        // A DST_SEL that reads a component the format lacks keeps the refusal
        // (GCN: border colour; Vulkan: the format default), named in the error.
        let lacking = with_sel(tsharp(dfmt, nfmt, 64, 64, 1, THIN_1D), [4, 5, 6, 7]);
        let c = host_case("image_sample_l", lacking, sampler(true, 0, 6, 0), &[at[0], at[1], 0], &block);
        let (routes, _, reasons) = plan(&c, false);
        assert!(routes.is_empty(), "{what}");
        assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::HostFormatFeature, "{what}");
        let p = Program::build(&c.code, Kind::Shader).unwrap();
        let mut a = abi()
            .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
            .with_native_reasons(reasons);
        let error = opgpu_gcn_spirv::compile(&p, &mut a).unwrap_err().to_string();
        assert!(error.contains("(native_host_format_feature)"), "{what}: {error}");
        assert!(error.contains("no software decode"), "{what}: {error}");
        // Without a border the same DST_SEL is admitted (missing components
        // read the format defaults on both sides).
        let c = host_case("image_sample_l", lacking, sampler(true, 0, 2, 0), &[at[0], at[1], 0], &block);
        assert!(plan(&c, false).2.is_empty(), "{what}");
    }
    // Gathers keep the border refusal for formats with fewer components.
    let t = with_sel(tsharp(39, 0, 64, 64, 1, THIN_1D), [4, 5, 0, 1]);
    let c = host_case("image_gather4", t, sampler(true, 0, 6, 0), &at, &bc5_solid);
    assert_eq!(plan(&c, false).2[&(c.sites[0], 0, 0)], NativeReason::HostFormatFeature);
    // An anisotropic sampler with an explicit/zero LOD keeps its named refusal.
    let t = tsharp(37, 0, 64, 64, 3, THIN_1D);
    let c = host_case("image_sample_lz", t, aniso(2, 1), &at, &checker_bc3);
    let (_, _, reasons) = plan(&c, false);
    assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::Anisotropy);
    let p = Program::build(&c.code, Kind::Shader).unwrap();
    let mut a = abi()
        .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
        .with_native_reasons(reasons);
    let error = opgpu_gcn_spirv::compile(&p, &mut a).unwrap_err().to_string();
    assert!(error.contains("(native_anisotropy_instruction_or_lod)"), "{error}");
}

#[test]
#[ignore = "requires headless Vulkan with textureCompressionBC; authored blocks only"]
fn host_border_taps_of_fewer_component_formats_match_the_gcn_border_model() {
    let gpu = opgpu_vulkan::Vk::new().expect("headless Vulkan");
    gpu.set_deferred(true);
    let bc = opgpu_vulkan::host_texture_format(39, 0).unwrap();
    assert!(gpu.supports_texture(bc, true, 16, 16), "device {} lacks BCn", gpu.name);
    // GCN model (sampling.rs `texel`): the border replaces all four
    // components, then DST_SEL. DST_SEL here reads stored components only.
    let colour = |b: u32| match b {
        0 => [0f32; 4],
        1 => [0., 0., 0., 1.],
        _ => [1.; 4],
    };
    let cases: [(&str, u32, u32, [u32; 4], fn(u32, u32, u32) -> Vec<u8>, [f32; 3], f32); 3] = [
        ("bc5", 39, 0, [4, 5, 0, 1], bc5_solid, [200. / 255., 60. / 255., 0.], 2. / 255.),
        ("bc4", 38, 0, [4, 4, 4, 1], bc4_solid, [200. / 255., 0., 0.], 2. / 255.),
        ("10_11_11", 6, 7, [4, 5, 6, 1], rgb11_solid, [1., 2., 0.5], 1e-3),
    ];
    for (what, dfmt, nfmt, sel, block, texel, tol) in cases {
        let components = HostFormat::classify(dfmt, nfmt).unwrap().unwrap().components();
        for tile in [LINEAR, THIN_1D] {
            let t = with_sel(tsharp(dfmt, nfmt, 16, 16, 1, tile), sel);
            for border in 0..3 {
                let b = colour(border);
                // Point tap one texel left of the image: border only.
                // Bilinear at u = 0 on a row centre: GCN weight 1/2 between
                // the border column and column 0; no vertical blend.
                let v = (0.5f32 / 16.).to_bits();
                for (linear, u, mix) in [(false, (-0.5f32 / 16.).to_bits(), 0f32), (true, 0, 0.5)] {
                    let c = host_case(
                        "image_sample_l",
                        t,
                        sampler(linear, 0, 6, border),
                        &[u, v, 0],
                        &block,
                    );
                    for k in 0..components {
                        let want = mix * texel[k as usize] + (1. - mix) * b[k as usize];
                        let got = channel(&gpu, &c, k);
                        assert!(
                            (got - want).abs() <= tol,
                            "{what} tile={tile} border={border} linear={linear} channel {k}: got {got} expected {want}"
                        );
                    }
                }
            }
        }
    }
    eprintln!("synthetic_host_border device={} ok", gpu.name);
}
