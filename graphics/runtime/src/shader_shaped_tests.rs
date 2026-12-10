// SPDX-License-Identifier: BSD-2-Clause
//! Arrays, cubes, volumes and BASE_LEVEL views (S35 port batches 5a and 5b).
//! Every surface is authored here texel by texel at the AddrLib-checked tiled
//! address (`Layout::offset`); expected values follow from the authored
//! sentinels and the rules cited in gcn-spirv `image/shaped.rs`. Cube face
//! coordinates come from an independent model of V_CUBEID/SC/TC/MA (CI ISA
//! 12-127..12-130) and Mesa's `prepare_cube_coords` bias. No captured title
//! data and no unemups4 code.
use super::*;
use crate::Backing as _;
use opgpu_gcn_spirv::image::{view_shape, AdmissionError, SampleType, ViewDim};
use opgpu_surface::resolve::Refusal;
use opgpu_vulkan::{TextureShape, TextureView};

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

/// An 8_8_8_8 UNORM T# at VA 0x10000. `d` is DEPTH + 1 (cubes: cubes).
#[derive(Clone, Copy)]
struct T {
    ty: u32,
    w: u32,
    h: u32,
    d: u32,
    base: u32,
    last: u32,
    base_level: u32,
    last_level: u32,
    tile: u32,
}
const ARRAY: T = T {
    ty: 13,
    w: 16,
    h: 8,
    d: 6,
    base: 2,
    last: 4,
    base_level: 0,
    last_level: 2,
    tile: THIN_1D,
};

fn words(t: T, pitch: u32) -> [u32; 8] {
    [
        0x10000 >> 8,
        10 << 20,
        (t.w - 1) | (t.h - 1) << 14,
        4 | 5 << 3
            | 6 << 6
            | 7 << 9
            | t.base_level << 12
            | t.last_level << 16
            | t.tile << 20
            | u32::from(t.last_level > 0) << 25
            | t.ty << 28,
        (t.d - 1) | (pitch - 1) << 13,
        t.base | t.last << 13,
        0,
        0,
    ]
}

/// The T# with PITCH set to the layout pitch the resolver asks for.
fn try_tsharp(t: T) -> Result<[u32; 8], AdmissionError> {
    let mut pitch = t.w;
    loop {
        let w = words(t, pitch);
        match Resource::new(&w) {
            Ok(_) => return Ok(w),
            Err(AdmissionError::Surface(Refusal::Pitch { layout, .. })) if layout != pitch => {
                pitch = layout;
            }
            Err(e) => return Err(e),
        }
    }
}
fn tsharp(t: T) -> [u32; 8] {
    try_tsharp(t).unwrap_or_else(|e| panic!("authored T# ty={} tile={}: {e}", t.ty, t.tile))
}

/// S#: point or linear XY (and so Z), MIP_FILTER `mip`, CLAMP_X/Y and CLAMP_Z.
fn sampler(linear: bool, mip: u32, clamp: u32, clamp_z: u32) -> [u32; 4] {
    [
        clamp | clamp << 3 | clamp_z << 6,
        (15 * 256) << 12,
        if linear { 1 << 20 | 1 << 22 } else { 0 } | mip << 26,
        0,
    ]
}

/// RGBA sentinel of guest texel (level, slice, x, y).
fn texel(level: u32, slice: u32, x: u32, y: u32) -> [u8; 4] {
    [
        (slice * 20 + 10) as u8,
        (level * 60 + 5) as u8,
        (x * 8) as u8,
        (y * 8) as u8,
    ]
}

/// Guest slices of `level` that hold data (a volume's slices shrink).
fn level_slices(d: &opgpu_drawstate::descriptor::ImageRsrc, level: u32) -> u32 {
    match d.rsrc_type() {
        10 => (d.depth() >> level).max(1),
        11 => 6 * d.depth(),
        _ => d.depth(),
    }
}

fn author(r: &Resource) -> Vec<u8> {
    let d = r.descriptor();
    let mut raw = vec![0u8; (r.surface().bytes as usize).next_multiple_of(4096)];
    for l in &r.surface().levels {
        let w = (d.width() >> l.level).max(1);
        let h = if matches!(d.rsrc_type(), 8 | 12) {
            1
        } else {
            (d.height() >> l.level).max(1)
        };
        for slice in 0..level_slices(&d, l.level).min(l.slices) {
            for y in 0..h {
                for x in 0..w {
                    let at = (l.offset + l.layout.offset(x, y, slice)) as usize;
                    raw[at..at + 4].copy_from_slice(&texel(l.level, slice, x, y));
                }
            }
        }
    }
    raw
}

/// The packed bytes the view's host image must receive.
fn packed(r: &Resource) -> Vec<u8> {
    let d = r.descriptor();
    let v = view_shape(r);
    let mut out = Vec::new();
    for rel in 0..v.levels {
        let level = v.base_level + rel;
        let (first, count) = if d.rsrc_type() == 10 {
            (0, level_slices(&d, level))
        } else {
            (v.first_layer, v.layers)
        };
        for slice in first..first + count {
            for y in 0..(v.height >> rel).max(1) {
                for x in 0..(v.width >> rel).max(1) {
                    out.extend(texel(level, slice, x, y));
                }
            }
        }
    }
    out
}

/// A one-site shader: `name` with DA, address registers v0.. = `addr`.
fn shaped_case(name: &'static str, t: [u32; 8], s: [u32; 4], addr: &[u32], da: bool) -> Case {
    let r = Resource::new(&t).unwrap();
    let raw = author(&r);
    let mut code = initial();
    for (i, &v) in addr.iter().enumerate() {
        code[i * 2..i * 2 + 2].copy_from_slice(&mov(i as u32, v));
    }
    let site = code.len();
    let op = opcodes::MIMG.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
    let mask = if name.contains("_c") || name.starts_with("image_gather4") {
        1
    } else if name == "image_get_lod" {
        3
    } else {
        15
    };
    code.extend([
        0xf000_0000 | op << 18 | mask << 8 | u32::from(da) << 14,
        4 << 8 | 2 << 21,
    ]);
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

fn f(v: f32) -> u32 {
    v.to_bits()
}

#[test]
fn shaped_admission_follows_the_gfx7_descriptor_and_refuses_by_name() {
    let array = Resource::new(&tsharp(ARRAY)).unwrap();
    assert!(array.shaped());
    let v = view_shape(&array);
    assert_eq!(
        (v.dim, v.layers, v.first_layer, v.levels, v.width, v.height),
        (ViewDim::D2Array, 3, 2, 3, 16, 8)
    );
    let one_d = T {
        ty: 12,
        h: 1,
        w: 32,
        ..ARRAY
    };
    let v = view_shape(&Resource::new(&tsharp(one_d)).unwrap());
    assert_eq!((v.dim, v.height, v.layers), (ViewDim::D2Array, 1, 3));
    // GFX6-8 cube DEPTH counts cubes; BASE_ARRAY/LAST_ARRAY count faces.
    let cube = T {
        ty: 11,
        w: 16,
        h: 16,
        d: 1,
        base: 0,
        last: 5,
        ..ARRAY
    };
    let v = view_shape(&Resource::new(&tsharp(cube)).unwrap());
    assert_eq!((v.dim, v.layers), (ViewDim::Cube, 6));
    let cubes = T {
        d: 2,
        last: 11,
        ..cube
    };
    let v = view_shape(&Resource::new(&tsharp(cubes)).unwrap());
    assert_eq!((v.dim, v.layers), (ViewDim::CubeArray, 12));
    let second = T {
        d: 2,
        base: 6,
        last: 11,
        ..cube
    };
    let v = view_shape(&Resource::new(&tsharp(second)).unwrap());
    assert_eq!((v.dim, v.first_layer), (ViewDim::Cube, 6));
    let volume = T {
        ty: 10,
        w: 8,
        h: 4,
        d: 16,
        base: 0,
        last: 0,
        last_level: 4,
        ..ARRAY
    };
    let v = view_shape(&Resource::new(&tsharp(volume)).unwrap());
    assert_eq!((v.dim, v.depth, v.levels), (ViewDim::D3, 16, 5));
    let based = T {
        ty: 9,
        w: 32,
        h: 32,
        d: 1,
        base: 0,
        last: 0,
        base_level: 2,
        last_level: 4,
        tile: LINEAR,
    };
    let r = Resource::new(&tsharp(based)).unwrap();
    assert!(r.shaped());
    let v = view_shape(&r);
    assert_eq!(
        (v.dim, v.width, v.levels, v.base_level),
        (ViewDim::D2, 8, 3, 2)
    );
    // Plain 1D/2D T#s at level 0 stay on their existing routes.
    let plain = T {
        ty: 9,
        d: 1,
        base: 0,
        last: 0,
        ..ARRAY
    };
    assert!(!Resource::new(&tsharp(plain)).unwrap().shaped());

    for (t, why) in [
        (
            T {
                base: 4,
                last: 2,
                ..ARRAY
            },
            "BASE_ARRAY/LAST_ARRAY outside DEPTH",
        ),
        (
            T { last: 6, ..ARRAY },
            "BASE_ARRAY/LAST_ARRAY outside DEPTH",
        ),
        (T { last: 4, ..cube }, "not whole cubes"),
        (T { h: 8, ..cube }, "not square"),
        (T { base: 1, ..volume }, "nonzero BASE_ARRAY"),
        (T { ty: 14, ..ARRAY }, "multisampled"),
        (
            T {
                last_level: 5,
                ..ARRAY
            },
            "LAST_LEVEL exceeds",
        ),
    ] {
        let e = try_tsharp(t).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains(why), "{why}: {e}");
    }
    let mut min_lod = tsharp(based);
    min_lod[1] |= 1 << 8;
    assert!(Resource::new(&min_lod)
        .unwrap_err()
        .to_string()
        .contains("MIN_LOD"));
    let r128 = &tsharp(ARRAY)[..4];
    assert!(Resource::new(r128)
        .unwrap_err()
        .to_string()
        .contains("R128"));
}

#[test]
fn shaped_keys_distinguish_views_and_keep_plain_keys() {
    let key = |t: T| Resource::new(&tsharp(t)).unwrap().structural_key();
    let plain = T {
        ty: 9,
        d: 1,
        base: 0,
        last: 0,
        ..ARRAY
    };
    let k = key(plain);
    // The plain record: no BASE_LEVEL bits, no host or cube words.
    assert_eq!(&k[..10], &[8, 9, 8, 4, 0, 2, 4, 5, 6, 7]);
    assert_ne!(
        key(T {
            base_level: 1,
            tile: LINEAR,
            ..plain
        }),
        key(T {
            tile: LINEAR,
            ..plain
        })
    );
    let cube = T {
        ty: 11,
        w: 16,
        h: 16,
        d: 2,
        base: 0,
        last: 5,
        last_level: 0,
        ..ARRAY
    };
    assert_ne!(key(cube), key(T { last: 11, ..cube }));
    assert_ne!(
        key(ARRAY),
        key(T {
            ty: 9,
            d: 1,
            base: 0,
            last: 0,
            ..ARRAY
        })
    );
}

#[test]
fn shaped_snapshots_detile_view_levels_and_slices_tiled_and_linear() {
    let cube = T {
        ty: 11,
        w: 16,
        h: 16,
        d: 1,
        base: 0,
        last: 5,
        ..ARRAY
    };
    let cases = [
        (ARRAY, TextureView::D2Array, 3, 1),
        (
            T {
                ty: 12,
                w: 32,
                h: 1,
                base: 1,
                last: 2,
                last_level: 3,
                ..ARRAY
            },
            TextureView::D2Array,
            2,
            1,
        ),
        (
            T {
                d: 4,
                base: 0,
                last: 3,
                base_level: 1,
                last_level: 3,
                ..ARRAY
            },
            TextureView::D2Array,
            4,
            1,
        ),
        (cube, TextureView::Cube, 6, 1),
        (
            T {
                w: 8,
                h: 8,
                d: 2,
                last: 11,
                last_level: 0,
                ..cube
            },
            TextureView::CubeArray,
            12,
            1,
        ),
        (
            T {
                w: 8,
                h: 8,
                d: 2,
                base: 6,
                last: 11,
                last_level: 1,
                ..cube
            },
            TextureView::Cube,
            6,
            1,
        ),
        (
            T {
                ty: 10,
                w: 8,
                h: 8,
                d: 8,
                base: 0,
                last: 0,
                last_level: 3,
                ..ARRAY
            },
            TextureView::D3,
            1,
            8,
        ),
        (
            T {
                ty: 10,
                w: 8,
                h: 4,
                d: 4,
                base: 0,
                last: 0,
                base_level: 1,
                last_level: 2,
                ..ARRAY
            },
            TextureView::D3,
            1,
            2,
        ),
        (
            T {
                ty: 9,
                w: 32,
                h: 32,
                d: 1,
                base: 0,
                last: 0,
                base_level: 2,
                last_level: 4,
                ..ARRAY
            },
            TextureView::D2,
            1,
            1,
        ),
    ];
    let mut checked = 0;
    for (t, view, layers, depth) in cases {
        for tile in [LINEAR, THIN_1D, thin_2d()] {
            let t = T { tile, ..t };
            let words = tsharp(t);
            let c = shaped_case(
                "image_sample_l",
                words,
                sampler(true, 2, 2, 2),
                &[0; 4],
                t.ty != 9,
            );
            let (routes, textures, reasons) = plan(&c, false);
            assert!(reasons.is_empty(), "ty={} tile={tile}: {reasons:?}", t.ty);
            assert_eq!(routes[&(c.sites[0], 0, 0)].1, SampleType::NativeFloat);
            let r = &c.bindings.resources[0];
            let data = &textures[0].data;
            assert_eq!(
                data.shape,
                TextureShape {
                    view,
                    layers,
                    depth
                },
                "ty={}",
                t.ty
            );
            assert_eq!(data.levels, t.last_level - t.base_level + 1);
            assert_eq!(data.width, (t.w >> t.base_level).max(1));
            assert!(data.tiled.is_none());
            assert_eq!(data.format, opgpu_vulkan::texture_format(8, 4, 0).unwrap());
            assert_eq!(&*data.pixels, &packed(r)[..], "ty={} tile={tile}", t.ty);
            assert_eq!(textures[0].sampler.max_level, data.levels - 1);
            checked += 1;
        }
    }
    // Nine views in three tilings, including unambiguous 1D BASE_LEVEL views.
    assert_eq!(checked, 27);
}

#[test]
fn shaped_single_mip_base_level_views_plan_and_compile_samples_and_loads() {
    for ty in [8, 9] {
        for tile in [LINEAR, thin_2d()] {
            for base_level in [1, 2, 4] {
                let t = T {
                    ty,
                    w: 32,
                    h: if ty == 8 { 1 } else { 32 },
                    d: 1,
                    base: 0,
                    last: 0,
                    base_level,
                    last_level: base_level,
                    tile,
                };
                let words = tsharp(t);
                for (name, linear) in [
                    ("image_sample", false),
                    ("image_sample_lz", false),
                    ("image_sample_l", false),
                    ("image_sample_l", true),
                    ("image_load", false),
                    ("image_load_mip", false),
                ] {
                    let c = shaped_case(name, words, sampler(linear, 2, 2, 2), &[0; 4], false);
                    let (routes, textures, reasons) = plan(&c, false);
                    assert!(
                        reasons.is_empty(),
                        "ty={ty} tile={tile} base={base_level} {name}: {reasons:?}"
                    );
                    let load = name.starts_with("image_load");
                    assert_eq!(routes.len(), 1);
                    assert_eq!(
                        routes[&(c.sites[0], 0, 0)].1,
                        if load {
                            SampleType::Raw
                        } else {
                            SampleType::NativeFloat
                        }
                    );
                    assert_eq!(textures.len(), 1);
                    let data = &textures[0].data;
                    assert_eq!(data.shape, TextureShape::PLAIN);
                    assert_eq!(data.levels, 1);
                    assert_eq!(data.width, t.w >> base_level);
                    assert_eq!(data.height, (t.h >> base_level).max(1));
                    assert_eq!(
                        data.format,
                        opgpu_vulkan::texture_format(8, 4, if load { 4 } else { 0 }).unwrap()
                    );
                    assert!(data.tiled.is_none());
                    assert_eq!(&*data.pixels, &packed(&c.bindings.resources[0])[..]);
                    assert_eq!(textures[0].sampler.max_level, 0);
                    // The same plan must survive shader compilation: shaped
                    // resources have no software fallback after a refusal.
                    let _ = compile_case(&c, true);
                }
            }
        }
    }
}

#[test]
fn shaped_snapshot_identity_follows_a_write_inside_the_view() {
    let c = shaped_case(
        "image_sample_l",
        tsharp(ARRAY),
        sampler(false, 1, 2, 2),
        &[0; 4],
        true,
    );
    let p = Program::build(&c.code, Kind::Shader).unwrap();
    let images = BTreeMap::from([(c.sites[0], c.bindings.clone())]);
    let (maps, mut pages) = super::mapped(&c);
    let mut cache = crate::native_textures::Cache::default();
    let mut run = |pages: &PageImages| {
        let (_, textures, reasons) =
            cache.plan_imported_with_reasons(&images, &p, &maps, pages, 1, |_, _, _, _| true, None);
        assert!(reasons.is_empty());
        textures[0].data.clone()
    };
    let first = run(&pages);
    assert_eq!(
        run(&pages).id,
        first.id,
        "unchanged chain keeps its version"
    );
    // Guest slice 4 (view layer 2) of level 2, texel (1, 1).
    let r = &c.bindings.resources[0];
    let l = &r.surface().levels[2];
    let at = l.offset + l.layout.offset(1, 1, 4);
    pages.write(1, at, &[0xee]).unwrap();
    let changed = run(&pages);
    assert_ne!(changed.id, first.id);
    let level2 = first.pixels.len() - 3 * 4 * 2 * 4;
    let k = level2 + (2 * 4 * 2 + 4 + 1) * 4;
    assert_eq!(changed.pixels[k], 0xee);
    assert_eq!(changed.pixels[..k], first.pixels[..k]);
}

#[test]
fn shaped_routes_refuse_unadmitted_features_and_never_fall_back_to_software() {
    let cube = tsharp(T {
        ty: 11,
        w: 16,
        h: 16,
        d: 1,
        base: 0,
        last: 5,
        last_level: 0,
        ..ARRAY
    });
    let volume = tsharp(T {
        ty: 10,
        w: 8,
        h: 8,
        d: 8,
        base: 0,
        last: 0,
        last_level: 0,
        ..ARRAY
    });
    let array = tsharp(ARRAY);
    let mut no_wrap = sampler(true, 0, 2, 2);
    no_wrap[0] |= 1 << 28;
    let mut z_point = sampler(true, 0, 2, 2);
    z_point[2] |= 1 << 24;
    let mut mixed = sampler(false, 0, 2, 2);
    mixed[2] |= 1 << 20;
    let aniso = [
        2 | 2 << 3 | 1 << 9 | 1 << 21,
        (15 * 256) << 12,
        3 << 20 | 3 << 22,
        0,
    ];
    let a = [f(1.5), f(1.5), f(1.0), 0];
    for (name, t, s, expected) in [
        (
            "image_sample_l_o",
            cube,
            sampler(true, 0, 2, 2),
            NativeReason::ShapeFeature,
        ),
        (
            "image_sample_l",
            cube,
            sampler(true, 0, 0, 2),
            NativeReason::AddressMode,
        ),
        ("image_sample_l", cube, no_wrap, NativeReason::ShapeFeature),
        (
            "image_load",
            cube,
            sampler(false, 0, 2, 2),
            NativeReason::ShapeFeature,
        ),
        (
            "image_sample_l",
            volume,
            z_point,
            NativeReason::ShapeFeature,
        ),
        ("image_sample_l", array, mixed, NativeReason::MixedMinMag),
        ("image_sample", array, aniso, NativeReason::Anisotropy),
        (
            "image_sample_c_l",
            array,
            sampler(false, 0, 2, 2),
            NativeReason::Comparison,
        ),
        (
            "image_get_lod",
            array,
            sampler(false, 0, 2, 2),
            NativeReason::Query,
        ),
    ] {
        let c = shaped_case(name, t, s, &a, true);
        let (routes, _, reasons) = plan(&c, false);
        assert!(routes.is_empty(), "{name}");
        assert_eq!(reasons[&(c.sites[0], 0, 0)], expected, "{name}");
        let p = Program::build(&c.code, Kind::Shader).unwrap();
        let mut abi = abi()
            .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
            .with_native_reasons(reasons);
        let error = opgpu_gcn_spirv::compile(&p, &mut abi)
            .unwrap_err()
            .to_string();
        assert!(error.contains("no software sampling"), "{name}: {error}");
        assert!(
            error.contains(&format!("({})", expected.label())),
            "{name}: {error}"
        );
    }
    // A cube with DA clear is admitted only where the public evidence holds
    // (gcn-spirv image/mod.rs cube_without_da, docs/research/s35-cube-no-da.md):
    // explicit-LOD/LOD-zero samples on one cube at slices 0..5.
    let cubes = tsharp(T {
        ty: 11,
        w: 16,
        h: 16,
        d: 2,
        base: 0,
        last: 11,
        last_level: 0,
        ..ARRAY
    });
    let second = tsharp(T {
        ty: 11,
        w: 16,
        h: 16,
        d: 2,
        base: 6,
        last: 11,
        last_level: 0,
        ..ARRAY
    });
    for (name, t, expected) in [
        ("image_sample_l", cubes, "view other than one cube"),
        ("image_sample_l", second, "view other than one cube"),
        ("image_load", cube, "image_load without DA"),
    ] {
        let c = shaped_case(name, t, sampler(true, 0, 2, 2), &a, false);
        let p = Program::build(&c.code, Kind::Shader).unwrap();
        let (routes, _, reasons) = plan(&c, false);
        let mut abi = abi()
            .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
            .with_native_images(routes)
            .with_native_reasons(reasons);
        let error = opgpu_gcn_spirv::compile(&p, &mut abi)
            .unwrap_err()
            .to_string();
        assert!(error.contains("without DA"), "{name}: {error}");
        assert!(error.contains(expected), "{name}: {error}");
    }
}

#[test]
fn cube_without_da_refuses_implicit_lod_forms_by_name() {
    // Admission follows the opcode, even when the sampler/view would elide LOD
    // derivatives. Include every compare/offset/clamp/gradient/gather variant.
    for last_level in [0, 7] {
        let cube = tsharp(T {
            ty: 11,
            w: 128,
            h: 128,
            d: 1,
            base: 0,
            last: 5,
            last_level,
            ..ARRAY
        });
        for &(_, name) in opcodes::MIMG {
            if !name.starts_with("image_sample")
                && !name.starts_with("image_gather4")
                && name != "image_get_lod"
            {
                continue;
            }
            let suffix = name.strip_suffix("_o").unwrap_or(name);
            let explicit = suffix.ends_with("_l") || suffix.ends_with("_lz");
            if explicit && name.starts_with("image_gather4") {
                // Explicit gathers already have no shaped native route.
                continue;
            }
            if explicit
                && !name.contains("_c")
                && !name.ends_with("_o")
                && name.starts_with("image_sample")
            {
                // The admitted plain _l/_lz forms are compiled below.
                continue;
            }
            let c = shaped_case(
                name,
                cube,
                sampler(true, u32::from(last_level != 0) * 2, 2, 2),
                &[f(1.5), f(1.5), f(3.0), f(1.0)],
                false,
            );
            let (routes, _, reasons) = plan(&c, false);
            let p = Program::build(&c.code, Kind::Shader).unwrap();
            let mut abi = abi()
                .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
                .with_native_images(routes)
                .with_native_reasons(reasons);
            let error = opgpu_gcn_spirv::compile(&p, &mut abi)
                .unwrap_err()
                .to_string();
            assert!(error.contains(name), "{name}: {error}");
            if explicit {
                // Compare/offset variants keep the shaped route's
                // independent feature refusals; they pass the new LOD check.
                assert!(error.contains("no software sampling"), "{name}: {error}");
            } else {
                assert!(
                    error.contains("cube T# without DA: implicit LOD across faces"),
                    "{name}, last_level={last_level}: {error}"
                );
            }
        }
    }
}

#[test]
fn shaped_forms_translate_to_one_native_sample_without_software_levels() {
    let cube = tsharp(T {
        ty: 11,
        w: 16,
        h: 16,
        d: 1,
        base: 0,
        last: 5,
        last_level: 2,
        ..ARRAY
    });
    let cubes = tsharp(T {
        ty: 11,
        w: 8,
        h: 8,
        d: 2,
        base: 0,
        last: 11,
        last_level: 0,
        ..ARRAY
    });
    let volume = tsharp(T {
        ty: 10,
        w: 8,
        h: 8,
        d: 8,
        base: 0,
        last: 0,
        last_level: 3,
        ..ARRAY
    });
    let based = tsharp(T {
        ty: 9,
        w: 32,
        h: 32,
        d: 1,
        base: 0,
        last: 0,
        base_level: 1,
        last_level: 4,
        tile: LINEAR,
    });
    let array = tsharp(ARRAY);
    let lin = sampler(true, 2, 2, 2);
    for (name, t, addr, da) in [
        (
            "image_sample_l",
            array,
            vec![f(0.3), f(0.6), f(1.0), f(1.5)],
            true,
        ),
        ("image_sample_l", array, vec![f(0.3), f(0.6), f(1.5)], false),
        ("image_sample", array, vec![f(0.3), f(0.6), f(2.0)], true),
        (
            "image_sample_b",
            array,
            vec![f(0.5), f(0.3), f(0.6), f(2.0)],
            true,
        ),
        (
            "image_sample_lz_o",
            array,
            vec![0x0000_0301, f(0.3), f(0.6), f(2.0)],
            true,
        ),
        (
            "image_sample_l",
            cube,
            vec![f(1.3), f(1.6), f(3.0), f(1.0)],
            true,
        ),
        ("image_sample", cube, vec![f(1.3), f(1.6), f(3.0)], true),
        // DA clear: the same x, y, face_id (, lod) registers (cube_without_da).
        (
            "image_sample_l",
            cube,
            vec![f(1.3), f(1.6), f(3.0), f(1.0)],
            false,
        ),
        ("image_sample_lz", cube, vec![f(1.3), f(1.6), f(3.0)], false),
        (
            "image_sample_lz",
            cubes,
            vec![f(1.3), f(1.6), f(11.0)],
            true,
        ),
        (
            "image_sample_l",
            volume,
            vec![f(0.3), f(0.6), f(0.7), f(1.0)],
            false,
        ),
        ("image_sample", volume, vec![f(0.3), f(0.6), f(0.7)], true),
        ("image_sample_l", based, vec![f(0.3), f(0.6), f(0.5)], false),
        ("image_sample", based, vec![f(0.3), f(0.6)], false),
        ("image_load", array, vec![3, 2, 1], true),
        ("image_load_mip", volume, vec![3, 2, 1, 1], false),
        ("image_load_mip", based, vec![3, 2, 1], false),
    ] {
        let c = shaped_case(name, t, lin, &addr, da);
        let (compiled, a, textures) = compile_case(&c, true);
        assert_eq!(compiled.shape.lowering.native_samples, 1, "{name}");
        assert_eq!(compiled.shape.lowering.software_samples, 0, "{name}");
        assert_eq!(compiled.shape.lowering.software_levels, 0, "{name}");
        assert_eq!(compiled.shape.lowering.hybrid_samples, 0, "{name}");
        assert_eq!(textures.len(), 1, "{name}");
        let load = name.starts_with("image_load");
        use opgpu_gcn_spirv::abi::HostAbi as _;
        // Loads bind the raw unsigned view; samples the hardware-filtered one.
        assert_eq!(a.native_image_raw(c.sites[0], 0, 0), load, "{name}");
        assert_eq!(a.native_image_hardware(c.sites[0], 0, 0), !load, "{name}");
        if load {
            assert_eq!(
                textures[0].data.format,
                opgpu_vulkan::texture_format(8, 4, 4).unwrap()
            );
        }
    }
}

// ---- GPU: the translated module sampling the native view ------------------

/// Exact 32-bit result of channel `k` (DST_SEL X selects it; pack_result_bits).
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
    f32::from_bits(u32::from_le_bytes([px[2], px[1], px[0], px[3]]))
}

fn near(got: f32, expected: f32, tolerance: f32, what: &str) {
    assert!(
        (got - expected).abs() <= tolerance,
        "{what}: got {got} ({}), expected {expected} ({})",
        got * 255.,
        expected * 255.
    );
}
fn unorm(v: u32) -> f32 {
    v as f32 / 255.
}
fn gpu() -> opgpu_vulkan::Vk {
    let gpu = opgpu_vulkan::Vk::new().expect("headless Vulkan");
    gpu.set_deferred(true);
    gpu
}

/// Normalized coordinate of texel centre `x` of `size`.
fn centre(x: u32, size: u32) -> u32 {
    f((x as f32 + 0.5) / size as f32)
}

#[test]
#[ignore = "requires headless Vulkan; authored array sentinels only"]
fn shaped_gpu_array_slices_range_views_and_levels() {
    let gpu = gpu();
    for tile in [LINEAR, THIN_1D, thin_2d()] {
        let t = T { tile, ..ARRAY };
        let words = tsharp(t);
        // View-relative slice: truncated, clamped to BASE..=LAST (guest 2..=4).
        for (slice, guest) in [(-1.0f32, 2), (0.9, 2), (1.7, 3), (2.0, 4), (5.0, 4)] {
            for level in [0u32, 2] {
                let (w, h) = ((t.w >> level).max(1), (t.h >> level).max(1));
                let (x, y) = (w - 1, h / 2);
                let addr = [centre(x, w), centre(y, h), f(slice), f(level as f32)];
                let c = shaped_case(
                    "image_sample_l",
                    words,
                    sampler(false, 1, 2, 2),
                    &addr,
                    true,
                );
                let what = format!("tile={tile} slice={slice} level={level}");
                let e = texel(level, guest, x, y);
                near(channel(&gpu, &c, 0), unorm(e[0].into()), 1e-6, &what);
                near(channel(&gpu, &c, 1), unorm(e[1].into()), 1e-6, &what);
                near(channel(&gpu, &c, 2), unorm(e[2].into()), 1e-6, &what);
            }
        }
        // DA = 0: no index register, the hardware reads view layer zero.
        let c = shaped_case(
            "image_sample_l",
            words,
            sampler(false, 1, 2, 2),
            &[centre(1, 16), centre(1, 8), f(1.0)],
            false,
        );
        near(
            channel(&gpu, &c, 0),
            unorm(texel(0, 2, 1, 1)[0].into()),
            1e-6,
            "DA=0",
        );
        near(
            channel(&gpu, &c, 1),
            unorm(texel(1, 2, 0, 0)[1].into()),
            1e-6,
            "DA=0 level",
        );
    }
    // 1D array: x and slice only.
    let t = T {
        ty: 12,
        w: 32,
        h: 1,
        base: 1,
        last: 2,
        ..ARRAY
    };
    let c = shaped_case(
        "image_sample_l",
        tsharp(t),
        sampler(false, 1, 2, 2),
        &[centre(5, 32), f(1.2), f(0.0)],
        true,
    );
    near(
        channel(&gpu, &c, 0),
        unorm(texel(0, 2, 5, 0)[0].into()),
        1e-6,
        "1D array slice",
    );
    near(
        channel(&gpu, &c, 2),
        unorm(texel(0, 2, 5, 0)[2].into()),
        1e-6,
        "1D array x",
    );
}

/// V_CUBEID/SC/TC/MA (CI ISA 12-127..12-130) and Mesa prepare_cube_coords:
/// (x, y, face) for a direction, with x, y in [1, 2].
fn cube_coords(v: [f32; 3]) -> (f32, f32, u32) {
    let [x, y, z] = v;
    let (ax, ay, az) = (x.abs(), y.abs(), z.abs());
    let (sc, tc, ma, id) = if az >= ax && az >= ay {
        (
            if z < 0. { -x } else { x },
            -y,
            2. * z,
            if z < 0. { 5 } else { 4 },
        )
    } else if ay >= ax {
        (
            x,
            if y < 0. { -z } else { z },
            2. * y,
            if y < 0. { 3 } else { 2 },
        )
    } else {
        (
            if x < 0. { z } else { -z },
            -y,
            2. * x,
            if x < 0. { 1 } else { 0 },
        )
    };
    (sc / ma.abs() + 1.5, tc / ma.abs() + 1.5, id)
}

#[test]
#[ignore = "requires headless Vulkan; authored cube faces only"]
fn shaped_gpu_cube_face_selection_orientation_and_seams() {
    let gpu = gpu();
    for tile in [LINEAR, thin_2d()] {
        let t = T {
            ty: 11,
            w: 16,
            h: 16,
            d: 2,
            base: 0,
            last: 11,
            last_level: 0,
            tile,
            ..ARRAY
        };
        let cubes = tsharp(t);
        let one = tsharp(T { last: 5, ..t });
        for (words, layer, da) in [
            (one, 0u32, true),
            (cubes, 0, true),
            (cubes, 1, true),
            // DA clear on one cube: face_id from the third register as with DA
            // (cube_without_da; radeonsi GFX6-8 sampled cubes this way).
            (one, 0, false),
        ] {
            for dir in [
                [1., 0.2, -0.3],
                [-1., -0.4, 0.1],
                [0.3, 1., 0.45],
                [-0.2, -1., 0.6],
                [0.7, -0.1, 1.],
                [0.05, 0.3, -1.],
            ] {
                let (x, y, face) = cube_coords(dir);
                let face_id = (layer * 8 + face) as f32;
                let addr = [f(x), f(y), f(face_id), f(0.0)];
                let c = shaped_case("image_sample_l", words, sampler(false, 1, 2, 2), &addr, da);
                let what = format!("tile={tile} layer={layer} da={da} dir={dir:?}");
                let (u, v) = ((x - 1.) * 16., (y - 1.) * 16.);
                let e = texel(0, layer * 6 + face, u as u32, v as u32);
                near(channel(&gpu, &c, 0), unorm(e[0].into()), 1e-6, &what);
                near(
                    channel(&gpu, &c, 2),
                    unorm(e[2].into()),
                    1e-6,
                    &(what.clone() + " u"),
                );
                near(
                    channel(&gpu, &c, 3),
                    unorm(e[3].into()),
                    1e-6,
                    &(what + " v"),
                );
            }
        }
        // Seam: +X at u = 0 meets +Z (Vulkan cube filtering is seamless, as
        // DISABLE_CUBE_WRAP = 0). The bilinear footprint splits half and half.
        let addr = [f(1.0), f(1.0 + 7.5 / 16.), f(0.0), f(0.0)];
        let c = shaped_case("image_sample_l", one, sampler(true, 1, 2, 2), &addr, true);
        let expected =
            (unorm(texel(0, 0, 0, 0)[0].into()) + unorm(texel(0, 4, 0, 0)[0].into())) / 2.;
        near(channel(&gpu, &c, 0), expected, 1.5 / 255., "seam +X/+Z");
        // DA clear: a face_id outside [0, 6) is not covered by the evidence and
        // faults instead of choosing between a clamp and a dropped slice part.
        for face_id in [-1.0f32, 6.0, 8.0] {
            let addr = [f(1.5), f(1.5), f(face_id), f(0.0)];
            let c = shaped_case("image_sample_l", one, sampler(false, 1, 2, 2), &addr, false);
            let (_, flags) = render_flags_supported(&gpu, &c, true, false, |f, l, w, h| {
                gpu.supports_texture(f, l, w, h)
            });
            assert_ne!(
                flags & opgpu_gcn_spirv::abi::Fault::ImageCoordinate.bit(),
                0,
                "face_id {face_id}: flags {flags:#x}"
            );
        }
    }
}

#[test]
#[ignore = "requires headless Vulkan; authored volume ramp only"]
fn shaped_gpu_volume_z_ramp_linear_filtering_clamp_and_mips() {
    let gpu = gpu();
    for tile in [LINEAR, THIN_1D, thin_2d()] {
        let t = T {
            ty: 10,
            w: 4,
            h: 4,
            d: 8,
            base: 0,
            last: 0,
            last_level: 1,
            tile,
            ..ARRAY
        };
        let words = tsharp(t);
        let lin = sampler(true, 1, 2, 2);
        let r = |z: u32| unorm(texel(0, z, 0, 0)[0].into());
        for (z, expected) in [
            ((2.5 + 0.0) / 8., r(2)),
            ((2.5 + 0.25) / 8., r(2) * 0.75 + r(3) * 0.25),
            ((5.5 + 0.5) / 8., (r(5) + r(6)) / 2.),
            (1.2, r(7)),
            (-0.3, r(0)),
        ] {
            let addr = [centre(1, 4), centre(2, 4), f(z), f(0.0)];
            let c = shaped_case("image_sample_l", words, lin, &addr, false);
            near(
                channel(&gpu, &c, 0),
                expected,
                1.5 / 255.,
                &format!("tile={tile} z={z}"),
            );
        }
        // Level 1 holds four slices.
        let addr = [centre(1, 2), centre(0, 2), centre(1, 4), f(1.0)];
        let c = shaped_case(
            "image_sample_l",
            words,
            sampler(false, 1, 2, 2),
            &addr,
            false,
        );
        let e = texel(1, 1, 1, 0);
        near(
            channel(&gpu, &c, 0),
            unorm(e[0].into()),
            1e-6,
            "level 1 slice",
        );
        near(channel(&gpu, &c, 1), unorm(e[1].into()), 1e-6, "level 1");
        // CLAMP_Z = MIRROR (1): z = 1.25 mirrors to 0.75 (slice 6).
        let addr = [centre(1, 4), centre(1, 4), f(1.0 + 1.5 / 8.), f(0.0)];
        let c = shaped_case(
            "image_sample_l",
            words,
            sampler(false, 1, 2, 1),
            &addr,
            false,
        );
        near(channel(&gpu, &c, 0), r(6), 1e-6, "CLAMP_Z mirror");
    }
}

#[test]
#[ignore = "requires headless Vulkan; authored mip sentinels only"]
fn shaped_gpu_single_mip_base_level_views_sample_and_load() {
    let gpu = gpu();
    for ty in [8, 9] {
        for tile in [LINEAR, thin_2d()] {
            let words = tsharp(T {
                ty,
                w: 32,
                h: if ty == 8 { 1 } else { 32 },
                d: 1,
                base: 0,
                last: 0,
                base_level: 1,
                last_level: 1,
                tile,
            });
            let coords = if ty == 8 {
                vec![f(0.25)]
            } else {
                vec![f(0.25), f(0.75)]
            };
            let expected = unorm(texel(1, 0, 0, 0)[1].into());
            for (name, lod, linear) in [
                ("image_sample", None, false),
                ("image_sample_lz", None, false),
                ("image_sample_l", Some(0.0), false),
                ("image_sample_l", Some(7.0), true),
            ] {
                let mut addr = coords.clone();
                addr.extend(lod.map(f));
                let c = shaped_case(name, words, sampler(linear, 2, 2, 2), &addr, false);
                near(
                    channel(&gpu, &c, 1),
                    expected,
                    1.0 / 255.,
                    &format!("ty={ty} tile={tile} {name}"),
                );
            }
            for (name, mip, expected) in [
                ("image_load", None, expected),
                ("image_load_mip", Some(0), expected),
                ("image_load_mip", Some(1), 0.0),
            ] {
                let mut addr = if ty == 8 { vec![1] } else { vec![1, 1] };
                addr.extend(mip);
                let c = shaped_case(name, words, [0; 4], &addr, false);
                near(
                    channel(&gpu, &c, 1),
                    expected,
                    1e-6,
                    &format!("ty={ty} tile={tile} {name} {mip:?}"),
                );
            }
        }
    }
}

#[test]
#[ignore = "requires headless Vulkan; authored mip sentinels only"]
fn shaped_gpu_base_level_lod_is_relative_and_clamped() {
    let gpu = gpu();
    for tile in [LINEAR, thin_2d()] {
        let t = T {
            ty: 9,
            w: 32,
            h: 32,
            d: 1,
            base: 0,
            last: 0,
            base_level: 1,
            last_level: 3,
            tile,
        };
        let words = tsharp(t);
        let g = |level: u32| unorm(texel(level, 0, 0, 0)[1].into());
        let at = [f(0.25), f(0.75)];
        for (name, extra, s, expected) in [
            ("image_sample_l", Some(0.0), sampler(false, 1, 2, 2), g(1)),
            ("image_sample_l", Some(1.0), sampler(false, 1, 2, 2), g(2)),
            ("image_sample_l", Some(7.0), sampler(false, 1, 2, 2), g(3)),
            ("image_sample_l", Some(-2.0), sampler(false, 1, 2, 2), g(1)),
            (
                "image_sample_l",
                Some(0.5),
                sampler(false, 2, 2, 2),
                (g(1) + g(2)) / 2.,
            ),
            ("image_sample_lz", None, sampler(false, 1, 2, 2), g(1)),
            ("image_sample", None, sampler(false, 1, 2, 2), g(1)),
        ] {
            let mut addr = at.to_vec();
            addr.extend(extra.map(f));
            let c = shaped_case(name, words, s, &addr, false);
            near(
                channel(&gpu, &c, 1),
                expected,
                1.0 / 255.,
                &format!("tile={tile} {name} {extra:?}"),
            );
        }
        // image_load_mip: mip is relative to BASE_LEVEL; past LAST_LEVEL reads zero.
        for (mip, expected) in [(0u32, g(1)), (2, g(3)), (3, 0.0)] {
            let c = shaped_case("image_load_mip", words, [0; 4], &[1, 1, mip], false);
            near(
                channel(&gpu, &c, 1),
                expected,
                1e-6,
                &format!("tile={tile} load mip {mip}"),
            );
        }
    }
}

#[test]
#[ignore = "requires headless Vulkan; authored array and volume texels only"]
fn shaped_gpu_loads_are_exact_and_zero_outside_the_view() {
    let gpu = gpu();
    let array = tsharp(T {
        tile: thin_2d(),
        ..ARRAY
    });
    for (addr, expected) in [
        ([3u32, 2, 1], texel(0, 3, 3, 2)),
        ([15, 7, 2], texel(0, 4, 15, 7)),
        ([3, 2, 3], [0; 4]),
        ([16, 2, 0], [0; 4]),
        ([3, 8, 0], [0; 4]),
    ] {
        let c = shaped_case("image_load", array, [0; 4], &addr, true);
        for k in 0..4 {
            near(
                channel(&gpu, &c, k),
                unorm(expected[k as usize].into()),
                0.,
                &format!("{addr:?} {k}"),
            );
        }
    }
    let c = shaped_case("image_load_mip", array, [0; 4], &[1, 1, 0, 1], true);
    near(
        channel(&gpu, &c, 1),
        unorm(texel(1, 2, 1, 1)[1].into()),
        0.,
        "array load_mip",
    );
    let volume = tsharp(T {
        ty: 10,
        w: 8,
        h: 8,
        d: 8,
        base: 0,
        last: 0,
        last_level: 1,
        tile: THIN_1D,
        ..ARRAY
    });
    for (addr, expected) in [
        ([3u32, 2, 5, 0], texel(0, 5, 3, 2)),
        ([1, 2, 3, 1], texel(1, 3, 1, 2)),
        ([1, 2, 4, 1], [0; 4]),
        ([1, 2, 0, 2], [0; 4]),
    ] {
        let c = shaped_case("image_load_mip", volume, [0; 4], &addr, false);
        near(
            channel(&gpu, &c, 0),
            unorm(expected[0].into()),
            0.,
            &format!("volume {addr:?}"),
        );
    }
}

// ---- ADR-019 amendments 2026-12-10: explicit-level anisotropy, D16 cube compares ----

/// S#: anisotropic linear XY (8x ratio, PERF_MIP 0), MIP_FILTER `mip`, CLAMP_LAST_TEXEL.
fn aniso_sampler(mip: u32) -> [u32; 4] {
    let mut s = sampler(true, mip, 2, 2);
    s[0] |= 3 << 9;
    s[2] |= 2 << 20 | 2 << 22;
    s
}

/// A 16-bit UNORM single-cube T# (IMG_DATA_FORMAT_16) with `t`'s shape.
fn d16_cube(t: T) -> [u32; 8] {
    let mut pitch = t.w;
    loop {
        let mut w = words(t, pitch);
        w[1] = 2 << 20;
        match Resource::new(&w) {
            Ok(_) => return w,
            Err(AdmissionError::Surface(Refusal::Pitch { layout, .. })) if layout != pitch => {
                pitch = layout;
            }
            Err(e) => panic!("authored D16 cube: {e}"),
        }
    }
}

/// Depth texel of face `slice`: +X 0, -X 0xffff, +Y 0x8000, the rest 0x4000.
fn depth16(slice: u32) -> u16 {
    match slice {
        0 => 0,
        1 => 0xffff,
        2 => 0x8000,
        _ => 0x4000,
    }
}

fn author16(r: &Resource) -> Vec<u8> {
    let d = r.descriptor();
    let mut raw = vec![0u8; (r.surface().bytes as usize).next_multiple_of(4096)];
    for l in &r.surface().levels {
        let (w, h) = (
            (d.width() >> l.level).max(1),
            (d.height() >> l.level).max(1),
        );
        for slice in 0..level_slices(&d, l.level).min(l.slices) {
            for y in 0..h {
                for x in 0..w {
                    let at = (l.offset + l.layout.offset(x, y, slice)) as usize;
                    raw[at..at + 2].copy_from_slice(&depth16(slice).to_le_bytes());
                }
            }
        }
    }
    raw
}

/// A one-site `image_sample_c_lz` of a D16 cube with compare `func` (S# DEPTH_COMPARE).
fn d16_case(tile: u32, func: u32, dref: f32, dir: [f32; 3], da: bool) -> Case {
    let t = T {
        ty: 11,
        w: 16,
        h: 16,
        d: 1,
        base: 0,
        last: 5,
        last_level: 0,
        tile,
        ..ARRAY
    };
    let mut s = sampler(false, 0, 2, 2);
    s[0] |= func << 12;
    let (x, y, face) = cube_coords(dir);
    let mut c = shaped_case(
        "image_sample_c_lz",
        d16_cube(t),
        s,
        &[f(dref), f(x), f(y), f(face as f32)],
        da,
    );
    c.raw = author16(&c.bindings.resources[0]);
    c
}

/// Explicit-level anisotropic samples of shaped views and 16-bit depth cube compares
/// plan a host binding with the guest's ratio cap or a D16 comparison view and
/// translate; the implicit-level anisotropic form and compares outside the D16 cube
/// profile keep their named refusals (ADR-019 amendments 2026-12-10).
#[test]
fn explicit_level_anisotropy_and_d16_cube_compares_plan_and_refuse_by_name() {
    let cube = tsharp(T {
        ty: 11,
        w: 16,
        h: 16,
        d: 1,
        base: 0,
        last: 5,
        last_level: 2,
        tile: LINEAR,
        ..ARRAY
    });
    let compile_ok = |c: &Case, routes, reasons| {
        let p = Program::build(&c.code, Kind::Shader).unwrap();
        let mut abi = abi()
            .with_images(BTreeMap::from([(c.sites[0], c.bindings.clone())]))
            .with_native_images(routes)
            .with_native_reasons(reasons);
        opgpu_gcn_spirv::compile(&p, &mut abi).unwrap_or_else(|e| panic!("{}: {e}", c.name))
    };
    for (name, addr) in [
        ("image_sample_l", vec![f(1.5), f(1.5), f(0.0), f(1.0)]),
        ("image_sample_lz", vec![f(1.5), f(1.5), f(0.0)]),
    ] {
        let c = shaped_case(name, cube, aniso_sampler(1), &addr, true);
        let (routes, textures, reasons) = plan(&c, false);
        assert_eq!(routes.len(), 1, "{name}: {reasons:?}");
        assert_eq!(textures[0].sampler.max_anisotropy, 8, "{name}");
        assert_eq!(textures[0].sampler.compare, None, "{name}");
        let _ = compile_ok(&c, routes, reasons);
    }
    let c = shaped_case(
        "image_sample",
        cube,
        aniso_sampler(1),
        &[f(1.5), f(1.5), f(0.0)],
        true,
    );
    let (routes, _, reasons) = plan(&c, false);
    assert!(routes.is_empty());
    assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::Anisotropy);

    // Tile index 0 is the depth micro order the title's shadow cubes use.
    for tile in [LINEAR, thin_2d(), 0] {
        let c = d16_case(tile, 1, 0.25, [0.3, 1., 0.45], false);
        let (routes, textures, reasons) = plan(&c, false);
        assert_eq!(routes.len(), 1, "tile {tile}: {reasons:?}");
        assert_eq!(routes.values().next().unwrap().1, SampleType::NativeDepth);
        assert_eq!(textures[0].sampler.compare, Some(1));
        assert_eq!(textures[0].data.format, 124);
        // The host view holds the guest's 16-bit texels unchanged, face by face.
        let expected: Vec<u8> = (0..6u32)
            .flat_map(|s| (0..256).flat_map(move |_| depth16(s).to_le_bytes()))
            .collect();
        assert_eq!(&textures[0].data.pixels[..], &expected[..], "tile {tile}");
        // The module clamps the reference itself (FClamp to the constants 0 and 1):
        // a host that does not clamp for UNORM depth still gets GCN's result. MoltenVK
        // clamps as well, so the GPU test cannot tell the two apart.
        let words = compile_ok(&c, routes, reasons);
        let m = opgpu_gcn_spirv::rspirv::dr::load_words(&words).unwrap();
        let constant = |id: u32| {
            m.types_global_values.iter().find_map(|i| {
                (i.result_id == Some(id)
                    && i.class.opcode == opgpu_gcn_spirv::rspirv::spirv::Op::Constant)
                    .then(|| i.operands[0].unwrap_literal_bit32())
            })
        };
        let clamps = m
            .functions
            .iter()
            .flat_map(|f| f.blocks.iter())
            .flat_map(|b| b.instructions.iter())
            .filter(|i| {
                i.class.opcode == opgpu_gcn_spirv::rspirv::spirv::Op::ExtInst
                    && i.operands[1].unwrap_literal_ext_inst_integer() == 43
                    && constant(i.operands[3].unwrap_id_ref()) == Some(0)
                    && constant(i.operands[4].unwrap_id_ref()) == Some(1f32.to_bits())
            })
            .count();
        assert_eq!(clamps, 1, "tile {tile}");
    }
    // Outside the profile: an RGBA8 cube, a linear mip blend of two levels, an array.
    let mut s = sampler(false, 2, 2, 2);
    s[0] |= 1 << 12;
    let refused = [
        shaped_case(
            "image_sample_c_l",
            cube,
            s,
            &[f(0.5), f(1.5), f(1.5), f(0.0), f(0.5)],
            true,
        ),
        {
            let mut c = d16_case(LINEAR, 1, 0.5, [1., 0., 0.], true);
            let w = d16_cube(T {
                ty: 11,
                w: 16,
                h: 16,
                d: 1,
                base: 0,
                last: 5,
                last_level: 2,
                tile: LINEAR,
                ..ARRAY
            });
            c.bindings.resources[0] = Resource::new(&w).unwrap();
            c.bindings.samplers[0] = Sampler::new(s).unwrap();
            c.code[c.sites[0]] = (c.code[c.sites[0]] & !(0x7f << 18))
                | (opcodes::MIMG
                    .iter()
                    .find(|(_, n)| *n == "image_sample_c")
                    .unwrap()
                    .0 as u32)
                    << 18;
            c
        },
    ];
    for c in &refused {
        let (routes, _, reasons) = plan(c, false);
        assert!(routes.is_empty(), "{}", c.name);
        assert_eq!(
            reasons[&(c.sites[0], 0, 0)],
            NativeReason::Comparison,
            "{}",
            c.name
        );
    }
    // The D16 cube profile's other limits (shaped.rs depth16_cube_compare), each
    // refused by name: DMASK other than 1, DST_SEL X not reading the depth, a cube
    // array, an offset and a bias.
    let d16 = |name: &'static str, words: [u32; 8], addr: &[u32], da: bool| {
        let mut s = sampler(false, 0, 2, 2);
        s[0] |= 1 << 12;
        let mut c = shaped_case(name, words, s, addr, da);
        c.raw = author16(&c.bindings.resources[0]);
        c
    };
    let one = d16_cube(T {
        ty: 11,
        w: 16,
        h: 16,
        d: 1,
        base: 0,
        last: 5,
        last_level: 0,
        tile: LINEAR,
        ..ARRAY
    });
    let at = [f(0.5), f(1.5), f(1.5), f(2.0)];
    let mut dmask = d16("image_sample_c_lz", one, &at, true);
    dmask.code[dmask.sites[0]] = (dmask.code[dmask.sites[0]] & !(0xf << 8)) | 2 << 8;
    let mut sel_y = one;
    sel_y[3] = (sel_y[3] & !7) | 5;
    let cubes = d16_cube(T {
        ty: 11,
        w: 16,
        h: 16,
        d: 2,
        base: 0,
        last: 11,
        last_level: 0,
        tile: LINEAR,
        ..ARRAY
    });
    let cases = [
        ("dmask 2", dmask),
        ("dst_sel Y", d16("image_sample_c_lz", sel_y, &at, true)),
        ("cube array", d16("image_sample_c_lz", cubes, &at, true)),
        (
            "offset",
            d16("image_sample_c_lz_o", one, &[0, f(0.5), f(1.5), f(1.5), f(2.0)], true),
        ),
        (
            "bias",
            d16("image_sample_c_b", one, &[f(0.0), f(0.5), f(1.5), f(1.5), f(2.0)], true),
        ),
    ];
    for (what, c) in &cases {
        let (routes, _, reasons) = plan(c, false);
        assert!(routes.is_empty(), "{what}");
        assert_eq!(reasons[&(c.sites[0], 0, 0)], NativeReason::Comparison, "{what}");
    }
}

/// Review 2 P2 of port/s35-views-undef: an integer (UINT, SINT) shaped view with an
/// anisotropic point sampler and an explicit level keeps the anisotropy refusal, as on
/// the plain route; a Vulkan integer view has no anisotropic sampler, so admitting it
/// would fail the draw at binding validation instead of by name.
#[test]
fn integer_shaped_views_with_an_anisotropic_sampler_refuse_by_name() {
    let mut point = sampler(false, 1, 2, 2);
    point[0] |= 3 << 9;
    point[2] |= 2 << 20 | 2 << 22;
    for number in [4u32, 5] {
        let mut cube = tsharp(T {
            ty: 11,
            w: 16,
            h: 16,
            d: 1,
            base: 0,
            last: 5,
            last_level: 0,
            tile: LINEAR,
            ..ARRAY
        });
        cube[1] = 10 << 20 | number << 26;
        for (name, addr) in [
            ("image_sample_l", vec![f(1.5), f(1.5), f(0.0), f(0.0)]),
            ("image_sample_lz", vec![f(1.5), f(1.5), f(0.0)]),
        ] {
            let c = shaped_case(name, cube, point, &addr, true);
            let (routes, _, reasons) = plan(&c, false);
            assert!(routes.is_empty(), "{name} number {number}");
            assert_eq!(
                reasons[&(c.sites[0], 0, 0)],
                NativeReason::Anisotropy,
                "{name} number {number}"
            );
            // Control: the same sampler without the ratio cap plans.
            let mut iso = point;
            iso[0] &= !(7 << 9);
            let c = shaped_case(name, cube, iso, &addr, true);
            let (routes, textures, reasons) = plan(&c, false);
            assert_eq!(routes.len(), 1, "{name} number {number}: {reasons:?}");
            assert_eq!(textures[0].sampler.max_anisotropy, 0);
        }
    }
}

/// D16 cube compares on the host GPU: the reference is clamped to [0, 1] before the
/// comparison. A reference below 0 against a 0 texel fails LESS (an unclamped -0.5
/// would pass), a reference above 1 against a 0xffff texel passes LEQUAL (an
/// unclamped 1.5 would fail); interior references compare exactly.
#[test]
#[ignore = "requires headless Vulkan; authored D16 cube texels only"]
fn shaped_gpu_d16_cube_compare_clamps_the_reference() {
    let gpu = gpu();
    for tile in [LINEAR, thin_2d(), 0] {
        for (func, dref, dir, expected) in [
            (1, -0.5f32, [1., 0.2, -0.3], 0.0f32),
            (1, 0.0, [1., 0.2, -0.3], 0.0),
            (3, 1.5, [-1., -0.4, 0.1], 1.0),
            (3, 1.0, [-1., -0.4, 0.1], 1.0),
            (1, 0.25, [0.3, 1., 0.45], 1.0),
            (1, 0.75, [0.3, 1., 0.45], 0.0),
            (4, 0.75, [0.3, 1., 0.45], 1.0),
            (1, 0.2, [0.7, -0.1, 1.], 1.0),
            (1, 0.3, [0.7, -0.1, 1.], 0.0),
        ] {
            for da in [true, false] {
                let c = d16_case(tile, func, dref, dir, da);
                let what = format!("tile={tile} func={func} dref={dref} dir={dir:?} da={da}");
                near(channel(&gpu, &c, 0), expected, 0.0, &what);
            }
        }
    }
}

/// An explicit-level sample of a mip-mapped cube with an 8x anisotropic sampler matches
/// the isotropic sampler at that level on interior texels, within the accepted gap
/// (ADR-019 amendment 2026-12-10: the level and the texels are exact; the host's
/// filtering of that level is the gap).
#[test]
#[ignore = "requires headless Vulkan; authored cube texels only"]
fn shaped_gpu_explicit_level_anisotropy_matches_isotropic_at_the_level() {
    let gpu = gpu();
    let cube = tsharp(T {
        ty: 11,
        w: 16,
        h: 16,
        d: 1,
        base: 0,
        last: 5,
        last_level: 2,
        tile: LINEAR,
        ..ARRAY
    });
    for (dir, lod) in [
        ([1., 0.2, -0.3], 1.0f32),
        ([0.3, 1., 0.45], 0.0),
        ([0.7, -0.1, 1.], 2.0),
    ] {
        let (x, y, face) = cube_coords(dir);
        let addr = [f(x), f(y), f(face as f32), f(lod)];
        let iso = shaped_case("image_sample_l", cube, sampler(true, 1, 2, 2), &addr, true);
        let aniso = shaped_case("image_sample_l", cube, aniso_sampler(1), &addr, true);
        for k in [0, 1, 2, 3] {
            let what = format!("dir={dir:?} lod={lod} channel {k}");
            let reference = channel(&gpu, &iso, k);
            near(channel(&gpu, &aniso, k), reference, 2. / 255., &what);
        }
        // The level is exact: the level sentinel (channel 1) is the level's.
        let level = texel(lod as u32, face, 0, 0)[1];
        near(
            channel(&gpu, &aniso, 1),
            unorm(level.into()),
            1e-6,
            "level sentinel",
        );
    }
}
