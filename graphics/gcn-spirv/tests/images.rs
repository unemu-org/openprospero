// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! CPU admission/ISA/SPIR-V tests run without Metal. GPU differentials are ignored
//! explicitly; run `cargo test --test images -- --ignored --nocapture` on MoltenVK.
mod support;

use opgpu_gcn::{
    cfg::{Kind, Program},
    interp::{self, Env, ImageRequest, Images, Memory, Wave, LANES},
    opcodes,
};
use opgpu_gcn_spirv::{
    abi::Fault,
    compile,
    image::{Bindings, Resource, Sampler},
};
use support::{
    state_abi::{StateAbi, FAULTS, OUT_REC},
    Regions,
};

const BASE: u64 = 0x10_0000;
const END: u32 = 0xbf81_0000;
const OPS: &[&str] = &[
    "image_load",
    "image_load_mip",
    "image_get_lod",
    "image_sample",
    "image_sample_l",
    "image_sample_b",
    "image_sample_lz",
    "image_sample_c",
    "image_sample_c_l",
    "image_sample_c_b",
    "image_sample_c_lz",
    "image_sample_o",
    "image_sample_l_o",
    "image_sample_b_o",
    "image_sample_lz_o",
    "image_sample_c_o",
    "image_sample_c_l_o",
    "image_sample_c_b_o",
    "image_sample_c_lz_o",
];

// Independent construction from Mesa sid.h S_008F14_DATA_FORMAT / NUM_FORMAT,
// S_008F18_WIDTH/HEIGHT, S_008F1C_{DST_SEL,TYPE,TILING_INDEX}, S_008F20_PITCH.
fn descriptor(tile: u32, dfmt: u32, nf: u32, last: u32) -> [u32; 8] {
    [
        (BASE >> 8) as u32,
        dfmt << 20 | nf << 26,
        127 | 63 << 14,
        4 | 5 << 3
            | 6 << 6
            | 7 << 9
            | last << 16
            | tile << 20
            | u32::from(last != 0) << 25
            | 9 << 28,
        127 << 13,
        0,
        0,
        0,
    ]
}
fn sampler(clamp: u32, border: u32, mip: bool) -> Sampler {
    Sampler::new([
        clamp | clamp << 3 | 1 << 12,
        (15 * 256) << 12,
        u32::from(mip) << 26,
        border << 30,
    ])
    .unwrap()
}
fn bindings(tile: u32, r128: bool, levels: bool, clamp: u32, border: u32) -> Bindings {
    let raw = descriptor(tile, 4, 7, if levels { 2 } else { 0 });
    Bindings {
        resources: vec![Resource::new(&raw[..if r128 { 4 } else { 8 }]).unwrap()],
        samplers: vec![sampler(clamp, border, levels)],
    }
}
fn mimg(name: &str, mask: u32, r128: bool, alias: bool) -> [u32; 2] {
    let opcode = opcodes::MIMG.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
    [
        0xf000_0000 | opcode << 18 | mask << 8 | u32::from(r128) << 15,
        1 << 16 | 3 << 21 | (if alias { 0 } else { 32 }) << 8,
    ]
}
fn program(name: &str, r128: bool, alias: bool) -> Program {
    let mask = if name.contains("_c") {
        1
    } else if name == "image_get_lod" {
        3
    } else {
        9
    };
    let mut code = mimg(name, mask, r128, alias).to_vec();
    code.push(END);
    let p = Program::build(&code, Kind::Shader).unwrap();
    assert_eq!(p.insts[0].1.name(), name);
    p
}
fn wave(name: &str, b: &Bindings) -> Wave {
    let mut w = Wave {
        exec: u64::MAX,
        ..Wave::default()
    };
    let r = &b.resources[0];
    w.sgpr[4..4 + r.words().len()].copy_from_slice(r.words());
    w.sgpr[12..16].copy_from_slice(&b.samplers[0].words());
    let load = name.starts_with("image_load");
    for lane in 0..LANES {
        let mut a = Vec::new();
        if name.ends_with("_o") {
            a.push(0x003f);
        } // x = -1, y = 0
        if name.contains("_b") {
            a.push(0.25f32.to_bits());
        }
        if name.contains("_c") {
            a.push(10f32.to_bits());
        }
        if load {
            a.extend([lane as u32 % 4, lane as u32 / 4]);
        } else {
            a.extend([
                ((lane % 2) as f32 / 128.0).to_bits(),
                ((lane / 2 % 2) as f32 / 64.0).to_bits(),
            ]);
        }
        if r.descriptor().rsrc_type() == 8 {
            a.pop();
        }
        if name == "image_load_mip" {
            a.push(1);
        }
        if name.split('_').any(|x| x == "l") {
            a.push(1f32.to_bits());
        }
        for (k, value) in a.into_iter().enumerate() {
            w.vgpr[k][lane] = value;
        }
    }
    w
}
fn abi(w: &Wave, b: &Bindings) -> StateAbi {
    let mut a = StateAbi::for_wave(w);
    a.images = Some(b.clone());
    a.image_quads = true;
    a
}
fn memory(b: &Bindings) -> Regions {
    let mut m = Regions::default();
    for r in &b.resources {
        m.map(r.surface().base, r.surface().bytes);
        for lev in &r.surface().levels {
            let w = (r.descriptor().width() >> lev.level).max(1);
            let h = (r.descriptor().height() >> lev.level).max(1);
            for y in 0..h {
                for x in 0..w {
                    let value = (1 + x + 128 * y + 10000 * lev.level) as f32;
                    m.write(
                        r.surface().base + lev.offset + lev.layout.offset(x, y, 0),
                        &value.to_bits().to_le_bytes(),
                    )
                    .unwrap();
                }
            }
        }
    }
    m
}

fn filtered_sampler(xy: [u32; 2], mip: u32, clamp: [u32; 2], border: u32, flags: u32) -> Sampler {
    Sampler::new([
        clamp[0] | clamp[1] << 3 | 1 << 12,
        (15 * 256) << 12,
        xy[0] << 20 | xy[1] << 22 | mip << 26 | flags,
        border << 30,
    ])
    .unwrap()
}

struct FilterCase {
    name: String,
    p: Program,
    w: Wave,
    b: Bindings,
    mem: Regions,
}

fn filtered_cases() -> Vec<FilterCase> {
    let mut cases = Vec::new();
    // All eight GFX7 wrap/clamp enums, fixed borders and both weight roundings.
    for clamp in 0..8 {
        for border in 0..3 {
            for disable in [false, true] {
                let mut b = bindings(14, false, false, 0, 0);
                b.samplers = vec![filtered_sampler(
                    [1, 1],
                    0,
                    [clamp, (clamp + 3) % 8],
                    border,
                    u32::from(disable) << 29 | u32::from(clamp % 2 == 0) << 30,
                )];
                let mut w = wave("image_sample_lz", &b);
                for l in 0..LANES {
                    w.vgpr[0][l] =
                        ([-0.75f32, 0.0, 0.5, 1.125, 127.75, 128.5, 129.25, -1.125][l % 8] / 128.0)
                            .to_bits();
                    w.vgpr[1][l] =
                        ([-0.25f32, 0.0, 0.5, 63.875, 64.25, 65.5][l % 6] / 64.0).to_bits();
                }
                if clamp % 2 == 0 {
                    w.exec = 0x1111_1111_1111_1111;
                }
                let mem = memory(&b);
                cases.push(FilterCase {
                    name: format!("bilinear_{clamp}_{border}_{disable}"),
                    p: program("image_sample_lz", false, true),
                    w,
                    b,
                    mem,
                });
            }
        }
    }
    for rgba in [false, true] {
        for name in [
            "image_sample_l",
            "image_sample_c_l_o",
            "image_sample",
            "image_sample_b",
            "image_get_lod",
        ] {
            for gradient in 0..3 {
                let mut b = bindings(14, false, true, 0, 0);
                if rgba {
                    b.resources = vec![Resource::new(&descriptor(14, 10, 0, 2)).unwrap()];
                }
                b.samplers = vec![filtered_sampler(
                    if gradient == 1 { [0, 1] } else { [1, 1] },
                    2,
                    [1, 6],
                    2,
                    1 << 29 | 1 << 30,
                )];
                let mut w = wave(name, &b);
                let body = usize::from(name.ends_with("_o"))
                    + usize::from(name.contains("_c"))
                    + usize::from(name.contains("_b"));
                for l in 0..LANES {
                    let (x, y) = ((l & 1) as f32, ((l >> 1) & 1) as f32);
                    let uv = match gradient {
                        0 => [1.0 + x * 1.3 + y * 0.7, 1.0 + x * 0.35 + y * 2.75],
                        1 => [
                            1.0 + x * 0.2 - y * 0.15 + x * y * 0.1,
                            1.0 + x * 0.1 + y * 0.25 + x * y * 0.3,
                        ],
                        _ => [0.5, 0.5],
                    };
                    w.vgpr[body][l] = (uv[0] / 128.0).to_bits();
                    w.vgpr[body + 1][l] = (uv[1] / 64.0).to_bits();
                    if name.split('_').any(|p| p == "l") {
                        w.vgpr[body + 2][l] =
                            [0.0f32, 0.5, 0.999, 1.0, 1.5, 2.0, 3.0, -1.0][l % 8].to_bits();
                    }
                    if name.contains("_c") {
                        w.vgpr[usize::from(name.ends_with("_o"))][l] = 0.4f32.to_bits();
                    }
                }
                let mut mem = memory(&b);
                if rgba {
                    let r = &b.resources[0];
                    for lev in &r.surface().levels {
                        for y in 0..(64 >> lev.level).max(1) {
                            for x in 0..(128 >> lev.level).max(1) {
                                let v = [
                                    ((x * 31 + y * 7 + lev.level * 41) & 255) as u8,
                                    ((x * 9 + y * 33) & 255) as u8,
                                    (lev.level * 80) as u8,
                                    255,
                                ];
                                mem.write(BASE + lev.offset + lev.layout.offset(x, y, 0), &v)
                                    .unwrap();
                            }
                        }
                    }
                }
                cases.push(FilterCase {
                    name: format!("general_{name}_{rgba}_{gradient}"),
                    p: program(name, false, true),
                    w,
                    b,
                    mem,
                });
            }
        }
    }
    for preclamp in [false, true] {
        let mut b = bindings(13, false, true, 0, 0);
        let mut words = filtered_sampler(
            [0, 1],
            1,
            [2, 2],
            0,
            1 << 29 | 1 << 30 | u32::from(preclamp) << 28,
        )
        .words();
        words[1] = 192 | 448 << 12; // LOD [0.75,1.75]: tests ordering of half addition/clamp.
        b.samplers = vec![Sampler::new(words).unwrap()];
        let mut w = wave("image_sample_l", &b);
        for l in 0..LANES {
            w.vgpr[2][l] = 0.4f32.to_bits();
        }
        let mem = memory(&b);
        cases.push(FilterCase {
            name: format!("preclamp_{preclamp}"),
            p: program("image_sample_l", false, true),
            w,
            b,
            mem,
        });
    }
    // Actual MIMG-time coordinates, not a guessed snapshot from launch registers.
    let mut b = bindings(14, false, true, 0, 0);
    b.samplers = vec![filtered_sampler([1, 1], 2, [2, 2], 0, 1 << 29 | 1 << 30)];
    let w = wave("image_get_lod", &b);
    let mut code = vec![0x7e00_0280, 0x7e02_0280]; // v_mov_b32 v0/v1,0
    code.extend(mimg("image_get_lod", 3, false, true));
    code.push(END);
    let p = Program::build(&code, Kind::Shader).unwrap();
    let mem = memory(&b);
    cases.push(FilterCase {
        name: "coordinates_written_before_query".into(),
        p,
        w,
        b,
        mem,
    });
    for mode in [4, 5] {
        let mut b = bindings(14, false, false, 0, 0);
        b.samplers = vec![filtered_sampler([0, 0], 0, [mode, 2], 0, 1 << 29 | 1 << 30)];
        let mut w = wave("image_sample_lz", &b);
        for l in 0..LANES {
            w.vgpr[0][l] = ([128.0f32, 129.0, -128.0, -129.0][l % 4] / 128.0).to_bits();
        }
        let mem = memory(&b);
        cases.push(FilterCase {
            name: format!("point_half_border_{mode}"),
            p: program("image_sample_lz", false, true),
            w,
            b,
            mem,
        });
    }
    let mut b = bindings(14, false, true, 0, 0);
    b.samplers = vec![filtered_sampler([1, 1], 2, [2, 2], 0, 1 << 29 | 1 << 30)];
    let mut w = wave("image_sample_l", &b);
    for l in 0..LANES {
        w.vgpr[0][l] = (0.5f32 / 128.0).to_bits();
        w.vgpr[1][l] = (0.5f32 / 64.0).to_bits();
        w.vgpr[2][l] = 0;
    }
    let mut mem = memory(&b);
    let first_next = b.resources[0].surface().levels[1].offset;
    mem.0.retain(|va, _| *va < BASE + first_next);
    // Only the first tap has weight; NaNs in adjacent texels must not bleed in.
    let l = &b.resources[0].surface().levels[0];
    for xy in [[1, 0], [0, 1], [1, 1]] {
        mem.write(
            BASE + l.layout.offset(xy[0], xy[1], 0),
            &f32::NAN.to_bits().to_le_bytes(),
        )
        .unwrap();
    }
    cases.push(FilterCase {
        name: "zero_weight_taps_and_unmapped_mips".into(),
        p: program("image_sample_l", false, true),
        w,
        b,
        mem,
    });
    cases
}

#[test]
fn filtered_modes_and_general_lod_validate_and_run_in_the_interpreter() {
    let cases = filtered_cases();
    assert_eq!(cases.len(), 84);
    for c in cases {
        let words =
            compile(&c.p, &mut abi(&c.w, &c.b)).unwrap_or_else(|e| panic!("{}: {e}", c.name));
        support::spirv_val(&c.name, &words).unwrap();
        let (w, _, calls) = interpret(&c.p, &c.w, &c.b, &c.mem);
        assert_eq!(calls, c.w.exec.count_ones() as usize);
        if c.name == "coordinates_written_before_query" {
            assert_eq!(w.vgpr[0][0], 0);
            assert_eq!(w.vgpr[1][0], f32::NEG_INFINITY.to_bits());
        }
        if c.name == "zero_weight_taps_and_unmapped_mips" {
            assert_eq!(w.vgpr[0][0], 1f32.to_bits());
        }
        if c.name.starts_with("point_half_border") {
            assert_eq!(w.vgpr[0][0], 128f32.to_bits());
        }
    }
}

#[test]
fn linear_and_mip_filtering_have_hand_computed_answers() {
    for mip in [0, 2] {
        let mut b = bindings(14, false, true, 0, 0);
        b.samplers = vec![filtered_sampler([1, 1], mip, [2, 2], 0, 1 << 29 | 1 << 30)];
        let mut w = wave("image_sample_l", &b);
        for l in 0..LANES {
            w.vgpr[0][l] = (1.0f32 / 128.0).to_bits();
            w.vgpr[1][l] = (1.0f32 / 64.0).to_bits();
            w.vgpr[2][l] = 0.5f32.to_bits();
        }
        let (got, _, _) = interpret(
            &program("image_sample_l", false, false),
            &w,
            &b,
            &memory(&b),
        );
        assert_eq!(
            got.vgpr[32][0],
            if mip == 0 { 65.5f32 } else { 5033.25f32 }.to_bits()
        );
        assert_eq!(got.vgpr[33][0], 1f32.to_bits());
    }
    let mut b = bindings(14, false, false, 0, 0);
    b.samplers = vec![filtered_sampler([1, 1], 0, [2, 2], 0, 1 << 29 | 1 << 30)];
    let mut mem = memory(&b);
    let layout = b.resources[0].surface().levels[0].layout;
    for y in 0..2 {
        for x in 0..2 {
            mem.write(
                BASE + layout.offset(x, y, 0),
                &(x as f32).to_bits().to_le_bytes(),
            )
            .unwrap();
        }
    }
    let mut w = wave("image_sample_c_lz", &b);
    for l in 0..LANES {
        w.vgpr[0][l] = 0.5f32.to_bits();
        w.vgpr[1][l] = (1.0f32 / 128.0).to_bits();
        w.vgpr[2][l] = (1.0f32 / 64.0).to_bits();
    }
    let (got, _, _) = interpret(&program("image_sample_c_lz", false, false), &w, &b, &mem);
    assert_eq!(
        got.vgpr[32][0],
        0.5f32.to_bits(),
        "PCF compares before interpolating"
    );
}

#[test]
#[ignore = "requires Vulkan/Metal; exact software filter/LOD differential"]
fn filtered_modes_and_general_lod_match_gcn_interp_on_gpu() {
    let vk = support::gpu();
    for c in filtered_cases() {
        let (expected, out, _) = interpret(&c.p, &c.w, &c.b, &c.mem);
        let mut a = abi(&c.w, &c.b);
        let words = compile(&c.p, &mut a).unwrap();
        support::spirv_val(&c.name, &words).unwrap();
        let run = support::run_mem(&vk, &words, &c.w, &c.mem).unwrap();
        assert!(!run.boundary);
        support::compare(
            &run.out,
            &a.spread,
            &expected,
            &out,
            opgpu_gcn_spirv::NanMode::Gcn,
        )
        .unwrap_or_else(|e| panic!("{}: {e}", c.name));
    }
}

fn mixed_catalogue_cases() -> Vec<FilterCase> {
    let point = Sampler::new([0, 0x00ff_f000, 0, 0]).unwrap();
    let min_linear = Sampler::new([0, 0x00ff_f000, 0x0040_0000, 0]).unwrap();
    let mut code = mimg("image_sample", 1, false, false).to_vec();
    code.push(END);
    let mut cases = Vec::new();
    for resource_mix in [false, true] {
        let mut b = bindings(14, false, false, 0, 0);
        b.samplers = vec![if resource_mix {
            // Mip filtering alone needs no gradients on the selected single level.
            Sampler::new([0, 0x00ff_f000, 1 << 26, 0]).unwrap()
        } else {
            point.clone()
        }];
        let mut w = wave("image_sample", &b);
        w.exec = 1;
        // Inactive helpers must not be evaluated by an unused derivative candidate.
        for k in 0..2 {
            w.vgpr[k].fill(f32::NAN.to_bits());
            w.vgpr[k][0] = 0;
        }
        let mem = memory(&b);
        for catalogue in ["selected_only", "selected_first", "selected_last"] {
            let mut b = b.clone();
            if catalogue != "selected_only" {
                if resource_mix {
                    b.resources
                        .push(Resource::new(&descriptor(14, 4, 7, 2)).unwrap());
                    if catalogue == "selected_last" {
                        b.resources.reverse();
                    }
                } else {
                    b.samplers.push(min_linear.clone());
                    if catalogue == "selected_last" {
                        b.samplers.reverse();
                    }
                }
            }
            cases.push(FilterCase {
                name: format!("mixed_catalogue_resource_{resource_mix}_{catalogue}"),
                p: Program::build(&code, Kind::Shader).unwrap(),
                w: w.clone(),
                b,
                mem: mem.clone(),
            });
        }
    }
    cases
}

#[test]
fn mixed_catalogue_preserves_sparse_point_samples_in_the_interpreter() {
    for c in mixed_catalogue_cases() {
        let words = compile(&c.p, &mut abi(&c.w, &c.b)).unwrap();
        support::spirv_val(&c.name, &words).unwrap();
        let (got, _, calls) = interpret(&c.p, &c.w, &c.b, &c.mem);
        assert_eq!(calls, 1, "{}", c.name);
        assert_eq!(got.vgpr[32][0], 1f32.to_bits(), "{}", c.name);
        assert_eq!(got.exec, 1);
        assert_eq!(got.vgpr[33], c.w.vgpr[33], "DMASK only writes X");
        assert_eq!(&got.vgpr[32][1..], &c.w.vgpr[32][1..]);
    }
}

#[test]
#[ignore = "requires Vulkan/Metal; mixed descriptor catalogue and quad fault differential"]
fn mixed_catalogue_derivatives_match_gcn_interp_on_gpu() {
    let vk = support::gpu();
    for c in mixed_catalogue_cases() {
        let (expected, out, _) = interpret(&c.p, &c.w, &c.b, &c.mem);
        let mut a = abi(&c.w, &c.b);
        let words = compile(&c.p, &mut a).unwrap();
        support::spirv_val(&c.name, &words).unwrap();
        let run = support::run_mem(&vk, &words, &c.w, &c.mem).unwrap();
        assert!(!run.boundary);
        support::compare(
            &run.out,
            &a.spread,
            &expected,
            &out,
            opgpu_gcn_spirv::NanMode::Gcn,
        )
        .unwrap_or_else(|e| panic!("{}: {e}", c.name));
    }
    // Selecting the derivative candidate still requires a complete quad. Check
    // both catalogue orders, and its successful full-quad path against the oracle.
    for reverse in [false, true] {
        let mut b = bindings(14, false, false, 0, 0);
        b.samplers = vec![
            Sampler::new([0, 0x00ff_f000, 0, 0]).unwrap(),
            Sampler::new([0, 0x00ff_f000, 0x0040_0000, 0]).unwrap(),
        ];
        let mut w = wave("image_sample", &b);
        w.sgpr[12..16].copy_from_slice(&b.samplers[1].words());
        if reverse {
            b.samplers.reverse();
        }
        let p = program("image_sample", false, false);
        let mem = memory(&b);
        for exec in [1, u64::MAX] {
            w.exec = exec;
            let mut a = abi(&w, &b);
            let words = compile(&p, &mut a).unwrap();
            support::spirv_val("selected_derivative_candidate", &words).unwrap();
            let run = support::run_mem(&vk, &words, &w, &mem).unwrap();
            assert!(!run.boundary);
            if exec == 1 {
                let mut texture = Texture {
                    b: b.clone(),
                    mem: mem.clone(),
                    requests: 0,
                };
                let mut memory = mem.clone();
                let subs = Default::default();
                let err = interp::run(
                    &mut w.clone(),
                    &p,
                    &mut Env {
                        code_va: support::state_abi::CODE_VA,
                        subroutines: &subs,
                        memory: &mut memory,
                        images: Some(&mut texture),
                        max_instructions: 10000,
                        memtime: 0,
                    },
                )
                .unwrap_err();
                assert!(format!("{err:?}").contains("complete quad"));
                for l in 0..LANES {
                    assert_eq!(
                        run.out[l * OUT_REC as usize + FAULTS as usize],
                        if l == 0 { Fault::ImageQuad.bit() } else { 0 }
                    );
                }
            } else {
                let (expected, out, _) = interpret(&p, &w, &b, &mem);
                support::compare(
                    &run.out,
                    &a.spread,
                    &expected,
                    &out,
                    opgpu_gcn_spirv::NanMode::Gcn,
                )
                .unwrap();
            }
        }
    }
}

/// Separate scalar texture oracle. gcn::interp owns instruction dispatch, descriptor
/// reads, DMASK packing, EXEC/WQM and source/destination aliasing. This oracle owns
/// addressing and nearest sampling; it calls Layout, not the SPIR-V address plan.
struct Texture {
    b: Bindings,
    mem: Regions,
    requests: usize,
}
impl Texture {
    fn resource(&self, q: &ImageRequest) -> Result<&Resource, &'static str> {
        self.b
            .resources
            .iter()
            .find(|r| {
                q.resource[..r.words().len()] == *r.words()
                    && (r.words().len() == 8 || q.resource[4..] == [0; 4])
            })
            .ok_or("unadmitted T#")
    }
}
impl interp::texture::Texels for Texture {
    fn view(&mut self, q: &ImageRequest) -> Result<interp::texture::View, &'static str> {
        let t = self.resource(q)?.descriptor();
        Ok(interp::texture::View {
            size: [t.width(), t.height()],
            last: t.last_level(),
            min_lod: t.min_lod() as f32 / 256.0,
            integer: matches!(t.num_format(), 4 | 5),
            swizzle: t.dst_sel(),
        })
    }
    fn texel(
        &mut self,
        q: &ImageRequest,
        level: u32,
        xy: [u32; 2],
    ) -> Result<[u32; 4], &'static str> {
        let r = self.resource(q)?;
        let t = r.descriptor();
        let (bits, n) = match t.data_format() {
            1 => (8, 1),
            2 => (16, 1),
            3 => (8, 2),
            4 => (32, 1),
            5 => (16, 2),
            10 => (8, 4),
            11 => (32, 2),
            12 => (16, 4),
            14 => (32, 4),
            _ => return Err("oracle format"),
        };
        let l = &r.surface().levels[level as usize];
        let va = r.surface().base + l.offset + l.layout.offset(xy[0], xy[1], 0);
        let mut out = [
            0,
            0,
            0,
            if matches!(t.num_format(), 4 | 5) {
                1
            } else {
                1f32.to_bits()
            },
        ];
        for (k, output) in out.iter_mut().enumerate().take(n) {
            let mut bytes = [0; 4];
            self.mem
                .read(va + (k * bits / 8) as u64, &mut bytes[..bits / 8])
                .map_err(|_| "oracle memory")?;
            *output = interp::texture::component(
                u32::from_le_bytes(bytes),
                bits as u32,
                t.num_format() as u8,
            )?;
        }
        Ok(out)
    }
}
impl Images for Texture {
    fn image(&mut self, q: &ImageRequest) -> Result<[u32; 4], &'static str> {
        self.requests += 1;
        if q.sampler.is_some() && !self.b.samplers.iter().any(|s| Some(s.words()) == q.sampler) {
            return Err("unadmitted S#");
        }
        interp::texture::sample(self, q)
    }
}
fn interpret(p: &Program, w: &Wave, b: &Bindings, mem: &Regions) -> (Wave, interp::Outcome, usize) {
    let mut unit = Texture {
        b: b.clone(),
        mem: mem.clone(),
        requests: 0,
    };
    let mut m = mem.clone();
    let subs = Default::default();
    let mut env = Env {
        code_va: support::state_abi::CODE_VA,
        subroutines: &subs,
        memory: &mut m,
        images: Some(&mut unit),
        max_instructions: 10000,
        memtime: 0,
    };
    let mut got = w.clone();
    let out = interp::run(&mut got, p, &mut env).unwrap();
    (got, out, unit.requests)
}

#[test]
fn every_implemented_instruction_validates_and_the_interpreter_reads_raw_descriptors() {
    let mut count = 0;
    for name in OPS {
        for r128 in [false, true] {
            let b = bindings(8, r128, true, 0, 0);
            let w = wave(name, &b);
            let p = program(name, r128, true);
            let words = compile(&p, &mut abi(&w, &b)).unwrap();
            support::spirv_val(name, &words).unwrap();
            let (_, _, calls) = interpret(&p, &w, &b, &memory(&b));
            assert_eq!(calls, 64, "{name}");
            count += 1;
        }
    }
    assert_eq!(count, 38);
}

#[test]
fn l2_memory_type_bits_are_not_address_bits() {
    // T# word1[7:6] is the L2 memory type (Little Nightmares sets 0x40 with
    // MTYPE[1:0] = 3); word1[5:0] are address bits 45:40, outside the 40-bit VA
    // (docs/research/s35-tsharp-address.md).
    let raw = descriptor(14, 4, 7, 0);
    let plain = Resource::new(&raw).unwrap();
    for hi in [0x40, 0x80, 0xc0] {
        let mut words = raw;
        words[1] |= hi | 3 << 30;
        let r = Resource::new(&words).unwrap();
        assert_eq!(r.descriptor().base(), BASE, "word1[7:0]={hi:#x}");
        assert_eq!(r.surface(), plain.surface(), "word1[7:0]={hi:#x}");
        assert_eq!(r.words(), &words[..], "raw words are kept for the key");
    }
    for hi in [0x01, 0x20, 0x41, 0xff] {
        let mut words = raw;
        words[1] |= hi;
        assert!(
            Resource::new(&words)
                .unwrap_err()
                .reason()
                .contains("exceeds the 40-bit guest VA space"),
            "word1[7:0]={hi:#x}"
        );
    }
}

#[test]
fn sid_h_descriptor_fields_and_named_admission_errors() {
    let raw = descriptor(14, 4, 7, 0);
    let r = Resource::new(&raw).unwrap();
    let t = r.descriptor();
    assert_eq!(
        (t.base(), t.width(), t.height(), t.pitch(), t.depth()),
        (BASE, 128, 64, 128, 1)
    );
    assert_eq!(
        (
            t.data_format(),
            t.num_format(),
            t.tiling_index(),
            t.rsrc_type()
        ),
        (4, 7, 14, 9)
    );
    assert_eq!(t.dst_sel(), [4, 5, 6, 7]);
    let r128 = Resource::new(&raw[..4]).unwrap();
    assert_eq!(r.surface(), r128.surface());
    assert_eq!(r128.words().len(), 4);
    // Signed 6.8 bias, clamp and fixed border fields independently decoded.
    let s = Sampler::new([
        6 | 2 << 3 | 6 << 12 | 1 << 15,
        128 | 512 << 12,
        ((-384i32) as u32 & 0x3fff) | 1 << 26,
        2 << 30,
    ])
    .unwrap()
    .descriptor();
    assert_eq!(s.clamp(), [6, 2, 0]);
    assert_eq!(s.depth_compare(), 6);
    assert!(s.unnormalized());
    assert_eq!(s.lod_range(), (128, 512));
    assert_eq!((s.lod_bias() << 18) as i32 >> 18, -384);
    assert_eq!(s.filters(), [0, 0, 0, 1]);
    assert_eq!(s.border(), (2, 0));
    for (word, bit, why) in [
        (0, 5 << 9, "MAX_ANISO_RATIO"),
        (0, 1 << 19, "truncation"),
        (0, 1 << 20, "degamma"),
        (0, 1 << 29, "FILTER_MODE"),
        (2, 3 << 26, "MIP_FILTER"),
        (2, 3 << 24, "Z_FILTER"),
        (1, 1 << 24, "PERF_MIP"),
        (2, 1 << 14, "secondary bias"),
        (3, 3 << 30, "custom border"),
    ] {
        let mut words = sampler(0, 0, false).words();
        words[word] |= bit;
        assert!(Sampler::new(words).unwrap_err().to_string().contains(why));
    }
    for (word, mask, value, why) in [
        (1, 63 << 20, 7 << 20, "DATA_FORMAT"),
        (1, 15 << 26, 8 << 26, "NUM_FORMAT"),
        (3, 15 << 28, 14 << 28, "TYPE"),
        (3, 31 << 20, 16 << 20, "tiling"),
        (3, 7, 2, "DST_SEL"),
        (3, 1 << 27, 1 << 27, "ATC"),
    ] {
        let mut words = raw;
        words[word] = words[word] & !mask | value;
        assert!(
            Resource::new(&words).unwrap_err().to_string().contains(why),
            "{why}"
        );
    }
    // A view based past level 0 is admitted (shaped.rs route) unless the T#
    // MIN_LOD would need a rule the relative LOD model does not have.
    let mut nonzero_base = descriptor(14, 4, 7, 2);
    nonzero_base[3] |= 1 << 12;
    assert!(Resource::new(&nonzero_base).unwrap().shaped());
    nonzero_base[1] |= 1 << 8;
    assert!(Resource::new(&nonzero_base)
        .unwrap_err()
        .reason()
        .contains("nonzero BASE_LEVEL with nonzero MIN_LOD"));
    let mut swizzled = raw;
    swizzled[0] |= 1;
    assert!(Resource::new(&swizzled)
        .unwrap_err()
        .reason()
        .contains("swizzle"));
    // Z32 on the 64-byte depth slot splits each micro tile into four planes;
    // 128-bit elements there into sixteen. Both are admitted (depth_textures.rs).
    for dfmt in [4, 14] {
        let mut split = descriptor(0, dfmt, 7, 0);
        split[4] = 255 << 13;
        Resource::new(&split).unwrap();
    }
    let mut short = raw;
    short[2] = (short[2] & !0x3fff) | 100;
    assert!(Resource::new(&short[..4])
        .unwrap_err()
        .reason()
        .contains("implicit pitch"));
}

#[test]
fn descriptors_match_the_mesa_generated_field_oracle() {
    use opgpu_drawstate::descriptor::{ImageRsrc, Sampler as SSharp};
    let mut count = 0;
    for line in include_str!("data/image_fields.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
    {
        let (raw, expected) = line.split_once(':').unwrap();
        let mut raw = raw.split_whitespace();
        let kind = raw.next().unwrap();
        let words: Vec<u32> = raw.map(|s| u32::from_str_radix(s, 16).unwrap()).collect();
        let expected: Vec<u64> = expected
            .split_whitespace()
            .map(|s| u64::from_str_radix(s, 16).unwrap())
            .collect();
        let got = if kind == "RSRC" {
            let t = ImageRsrc(words.try_into().unwrap());
            let mut v = vec![
                t.base(),
                t.min_lod().into(),
                t.data_format().into(),
                t.num_format().into(),
                t.width().into(),
                t.height().into(),
            ];
            v.extend(t.dst_sel().map(u64::from));
            v.extend(
                [
                    t.base_level(),
                    t.last_level(),
                    t.tiling_index(),
                    u32::from(t.pow2_pad()),
                    t.rsrc_type(),
                    t.depth(),
                    t.pitch(),
                    t.base_array(),
                    t.last_array(),
                ]
                .map(u64::from),
            );
            v
        } else {
            let s = SSharp(words.try_into().unwrap());
            let mut v: Vec<u64> = s.clamp().map(u64::from).into();
            v.extend(
                [
                    s.max_aniso_ratio(),
                    s.depth_compare(),
                    u32::from(s.unnormalized()),
                    u32::from(s.disable_cube_wrap()),
                    s.lod_range().0,
                    s.lod_range().1,
                    s.lod_bias(),
                ]
                .map(u64::from),
            );
            v.extend(s.filters().map(u64::from));
            v.extend([s.border().0, s.border().1].map(u64::from));
            v
        };
        assert_eq!(got, expected, "oracle row {count} ({kind})");
        count += 1;
    }
    assert_eq!(count, 68);
}

#[test]
fn every_admitted_component_format_validates() {
    let p = program("image_sample_lz", false, false);
    let mut count = 0;
    for df in [1, 2, 3, 4, 5, 10, 11, 12, 14] {
        for nf in 0..8 {
            let raw = descriptor(13, df, nf, 0);
            let Ok(resource) = Resource::new(&raw) else {
                continue;
            };
            let b = Bindings {
                resources: vec![resource],
                samplers: vec![sampler(0, 0, false)],
            };
            let w = wave("image_sample_lz", &b);
            let words = compile(&p, &mut abi(&w, &b)).unwrap();
            support::spirv_val(&format!("image_df{df}_nf{nf}"), &words).unwrap();
            count += 1;
        }
    }
    assert_eq!(count, 54);
}

#[test]
fn point_sampling_emits_only_the_admitted_conversion_and_no_lerp() {
    use rspirv::dr::Operand;
    let b = Bindings {
        resources: vec![Resource::new(&descriptor(13, 10, 0, 2)).unwrap()],
        samplers: vec![sampler(0, 0, false)],
    };
    let words = compile(
        &program("image_sample_lz", false, false),
        &mut abi(&wave("image_sample_lz", &b), &b),
    )
    .unwrap();
    support::spirv_val("point_structural_pruning", &words).unwrap();
    let module = rspirv::dr::load_words(&words).unwrap();
    let names: Vec<_> = module
        .debug_names
        .iter()
        .filter_map(|i| match i.operands.last() {
            Some(Operand::LiteralString(name)) => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        names.iter().filter(|&&n| n == "image_to_reg_8_0").count(),
        1
    );
    assert_eq!(names.iter().filter(|&&n| n == "exact_quotient").count(), 1);
    assert!(!names
        .iter()
        .any(|n| n.contains("lerp") || n.contains("buffer_to_reg")));
}

fn component_format_cases() -> Vec<FilterCase> {
    let mut cases = Vec::new();
    for df in [1, 2, 3, 4, 5, 10, 11, 12, 14] {
        let (bits, components): (u32, u32) = match df {
            1 => (8, 1),
            2 => (16, 1),
            3 => (8, 2),
            4 => (32, 1),
            5 => (16, 2),
            10 => (8, 4),
            11 => (32, 2),
            12 => (16, 4),
            14 => (32, 4),
            _ => unreachable!(),
        };
        for nf in 0..8 {
            let Ok(resource) = Resource::new(&descriptor(13, df, nf, 0)) else {
                continue;
            };
            let b = Bindings {
                resources: vec![resource],
                samplers: vec![sampler(0, 0, false)],
            };
            let mut w = wave("image_load", &b);
            let mut mem = Regions::default();
            let r = &b.resources[0];
            mem.map(r.surface().base, r.surface().bytes);
            let layout = r.surface().levels[0].layout;
            let max = if bits == 32 {
                u32::MAX
            } else {
                (1 << bits) - 1
            };
            let sign = 1u32 << (bits - 1);
            let values = [
                0,
                1,
                max,
                sign,
                sign - 1,
                sign + 1,
                0x3c00,
                0x7c00,
                0x80000001,
                0x7f800000,
                0x7fc00001,
                0x3f800000,
            ];
            for lane in 0..LANES {
                let (x, y) = (lane as u32 % 16, lane as u32 / 16);
                w.vgpr[0][lane] = x;
                w.vgpr[1][lane] = y;
                for k in 0..components {
                    let raw = values[(lane + k as usize) % values.len()] & max;
                    let va = r.surface().base + layout.offset(x, y, 0) + u64::from(k * bits / 8);
                    mem.write(va, &raw.to_le_bytes()[..bits as usize / 8])
                        .unwrap();
                }
            }
            let mut code = mimg("image_load", 15, false, false).to_vec();
            code.push(END);
            cases.push(FilterCase {
                name: format!("component_df{df}_nf{nf}"),
                p: Program::build(&code, Kind::Shader).unwrap(),
                w,
                b,
                mem,
            });
        }
    }
    cases
}

#[test]
fn component_format_boundary_cases_validate_and_run_in_the_interpreter() {
    let cases = component_format_cases();
    assert_eq!(cases.len(), 54);
    for c in cases {
        let words = compile(&c.p, &mut abi(&c.w, &c.b)).unwrap();
        support::spirv_val(&c.name, &words).unwrap();
        let (_, out, calls) = interpret(&c.p, &c.w, &c.b, &c.mem);
        assert_eq!(out.instructions, 2);
        assert_eq!(calls, LANES);
    }
}

#[test]
#[ignore = "requires Vulkan/Metal; all 54 admitted image formats at signed, normalized, half/float, zero and NaN boundaries"]
fn component_format_boundary_cases_match_cpu_on_gpu() {
    let vk = support::gpu();
    for c in component_format_cases() {
        let (expected, out, _) = interpret(&c.p, &c.w, &c.b, &c.mem);
        let mut a = abi(&c.w, &c.b);
        let words = compile(&c.p, &mut a).unwrap();
        let run = support::run_mem(&vk, &words, &c.w, &c.mem).unwrap();
        assert!(!run.boundary);
        support::compare(
            &run.out,
            &a.spread,
            &expected,
            &out,
            opgpu_gcn_spirv::NanMode::Gcn,
        )
        .unwrap_or_else(|e| panic!("{}: {e}", c.name));
    }
}

#[test]
fn missing_abi_modes_and_register_spans_are_named() {
    let b = bindings(8, false, false, 0, 0);
    let w = wave("image_sample", &b);
    let p = program("image_sample", false, false);
    assert_eq!(
        compile(&p, &mut StateAbi::for_wave(&w))
            .unwrap_err()
            .reason(),
        "image descriptor catalogue (port 8e)"
    );
    let mut a = abi(&w, &b);
    a.sgprs = 11;
    assert!(compile(&p, &mut a).unwrap_err().reason().contains("SGPR"));
    let mut a = abi(&w, &b);
    a.vgprs = 33;
    assert!(compile(&p, &mut a).unwrap_err().reason().contains("VGPR"));
    // DA on a non-indexed T# sends an index the hardware ignores (ISA 8.2.5).
    let mut code = mimg("image_sample", 1, false, false).to_vec();
    code[0] |= 1 << 14;
    code.push(END);
    let p = Program::build(&code, Kind::Shader).unwrap();
    compile(&p, &mut abi(&w, &b)).unwrap();
    for bit in [16, 17] {
        let mut code = mimg("image_sample", 1, false, false).to_vec();
        code[0] |= 1 << bit;
        code.push(END);
        let p = Program::build(&code, Kind::Shader).unwrap();
        assert!(compile(&p, &mut abi(&w, &b)).is_err());
    }
    let p = program("image_get_lod", false, false);
    let mut a = abi(&w, &b);
    a.image_quads = false;
    assert_eq!(
        compile(&p, &mut a).unwrap_err().reason(),
        "GCN quad topology unavailable"
    );
}

#[test]
fn integer_linear_filtering_is_a_named_error() {
    let mut b = bindings(14, false, false, 0, 0);
    b.resources = vec![Resource::new(&descriptor(14, 4, 4, 0)).unwrap()];
    b.samplers = vec![filtered_sampler([1, 1], 0, [2, 2], 0, 1 << 29 | 1 << 30)];
    let w = wave("image_sample_lz", &b);
    assert_eq!(
        compile(&program("image_sample_lz", false, false), &mut abi(&w, &b))
            .unwrap_err()
            .reason(),
        "linear/comparison sampling of an integer image"
    );
}

fn sop1(name: &str, dst: u32, src: u32) -> u32 {
    let op = opcodes::SOP1.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
    0xbe80_0000 | dst << 16 | op << 8 | src
}

#[test]
fn shader_loaded_descriptors_wqm_narrowing_and_twenty_one_samples_validate() {
    let b = bindings(14, false, false, 0, 0);
    let mut w = wave("image_sample", &b);
    w.exec = 0x1111_1111_1111_1111;
    // Synthetic instruction stream, no capture bytes: descriptor loaded by SMRD,
    // WQM, get_lod, EXEC narrowing and 21 samples, padded to the observed PS extent.
    let mut code = vec![0xc0c8_0100, sop1("s_wqm_b64", 126, 126)];
    // Keep resource at s[4:11]: load into s[16:23], then SGPR moves construct T#.
    // s_load_dwordx8 s[16:23], s[0:1], 0
    w.sgpr[0] = 0x8000;
    w.sgpr[1] = 0;
    for k in 0..8 {
        code.push(sop1("s_mov_b32", 4 + k, 16 + k));
    }
    let mut query = mimg("image_get_lod", 3, false, false);
    query[1] = query[1] & !(255 << 8) | 24 << 8;
    code.extend(query);
    // Narrow only after derivatives, preserving 8c's model. Scalar mask remains
    // shared by the wave; samples themselves have no implicit mip choice here.
    code.extend([0x87fe_817e]); // s_and_b64 exec, 1, exec
    for _ in 0..21 {
        code.extend(mimg("image_sample", 9, false, false));
    }
    code.resize(340, 0xbf80_0000);
    code.push(END);
    let p = Program::build(&code, Kind::Shader).unwrap();
    assert_eq!(
        p.insts
            .iter()
            .filter(|(_, i)| i.name() == "image_sample")
            .count(),
        21
    );
    let mut mem = memory(&b);
    mem.map(0x8000, 32);
    let bytes: Vec<u8> = b.resources[0]
        .words()
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .collect();
    mem.write(0x8000, &bytes).unwrap();
    let words = compile(&p, &mut abi(&w, &b)).unwrap();
    support::spirv_val("synthetic_341dword_ps", &words).unwrap();
    let (_, _, requests) = interpret(&p, &w, &b, &mem);
    assert_eq!(requests, 64 + 21);
}

#[test]
fn nearest_border_offset_and_dmask_have_hand_computed_answers() {
    for (clamp, border, red, alpha) in [
        (0, 0, 128.0f32, 1.0f32),
        (2, 0, 1.0, 1.0),
        (6, 0, 0.0, 0.0),
        (6, 1, 0.0, 1.0),
        (6, 2, 1.0, 1.0),
    ] {
        let b = bindings(14, false, false, clamp, border);
        let w = wave("image_sample_lz_o", &b);
        let (got, _, _) = interpret(
            &program("image_sample_lz_o", false, false),
            &w,
            &b,
            &memory(&b),
        );
        // DMASK 1001 packs red/alpha into v32/v33; offset -1 from x=0.
        assert_eq!(got.vgpr[32][0], red.to_bits());
        assert_eq!(got.vgpr[33][0], alpha.to_bits());
    }
}

#[test]
fn per_lane_wqm_validates_without_a_wave64_operation() {
    let mut code = vec![0x7c02_0300]; // v_cmp_lt_f32 vcc,v0,v1
    code.push(sop1("s_wqm_b64", 126, 106));
    code.push(END);
    let p = Program::build(&code, Kind::Shader).unwrap();
    let mut a = StateAbi::default();
    a.image_quads = true;
    let words = compile(&p, &mut a).unwrap();
    support::spirv_val("lane_wqm", &words).unwrap();
    assert!(compile(&p, &mut StateAbi::default())
        .unwrap_err()
        .reason()
        .contains("quad topology"));
}

#[test]
fn per_lane_exec_narrowing_admits_samples_and_refuses_derivatives() {
    let b = bindings(14, false, false, 0, 0);
    let w = wave("image_sample_lz", &b);
    for name in ["image_sample_lz", "image_get_lod"] {
        // v_cmpx_lt_f32 vcc,v0,v1; s_cbranch_execz end; MIMG; end.
        let mut code = vec![0x7c22_0300, 0xbf88_0002];
        code.extend(mimg(
            name,
            if name == "image_get_lod" { 3 } else { 9 },
            false,
            false,
        ));
        code.push(END);
        let p = Program::build(&code, Kind::Shader).unwrap();
        let result = compile(&p, &mut abi(&w, &b));
        if name == "image_get_lod" {
            assert_eq!(
                result.unwrap_err().reason(),
                "image derivatives under per-lane control flow"
            );
        } else {
            support::spirv_val("narrowed_image", &result.unwrap()).unwrap();
        }
    }
}

#[test]
fn r128_reads_exactly_four_resource_sgprs() {
    let b = bindings(14, true, false, 0, 0);
    let mut w = wave("image_sample_lz", &b);
    w.sgpr[..4].copy_from_slice(&b.samplers[0].words());
    let mut code = mimg("image_sample_lz", 9, true, false).to_vec();
    code[1] &= !(31 << 21); // S# at s[0:3], T# at s[4:7].
    code.push(END);
    let p = Program::build(&code, Kind::Shader).unwrap();
    let mut a = abi(&w, &b);
    a.sgprs = 8;
    support::spirv_val("r128_eight_sgpr_launch", &compile(&p, &mut a).unwrap()).unwrap();
    code[0] &= !(1 << 15);
    let p = Program::build(&code, Kind::Shader).unwrap();
    assert!(compile(&p, &mut a).unwrap_err().reason().contains("SGPR"));
}

#[test]
#[ignore = "requires Vulkan/Metal; native quad mapping and helper mask expansion"]
fn per_lane_wqm_matches_the_wave_interpreter_on_gpu() {
    let vk = support::gpu();
    let code = [0x7c02_0300, sop1("s_wqm_b64", 126, 106), END];
    let p = Program::build(&code, Kind::Shader).unwrap();
    for exec in [u64::MAX, 0x1111_1111_1111_1111, 0x0100_0000_1000_0000, 0] {
        let mut w = Wave {
            exec,
            ..Wave::default()
        };
        for l in 0..LANES {
            w.vgpr[1][l] = 0.5f32.to_bits();
        }
        // v0 is the float lane-within-quad; initially active member 0 selects a quad.
        for l in 0..LANES {
            w.vgpr[0][l] = ((l % 4) as f32).to_bits();
        }
        let (expected, out) = support::run_interp(w.clone(), Regions::default(), &p);
        let mut a = StateAbi::for_wave(&w);
        a.image_quads = true;
        let words = compile(&p, &mut a).unwrap();
        support::spirv_val("lane_wqm_gpu", &words).unwrap();
        let run = support::run_mem(&vk, &words, &w, &Regions::default()).unwrap();
        support::compare(
            &run.out,
            &a.spread,
            &expected,
            &out.unwrap(),
            opgpu_gcn_spirv::NanMode::Gcn,
        )
        .unwrap();
    }
}

#[test]
#[ignore = "requires Vulkan/Metal and a driver whose subgroup quads match local invocation quads"]
fn every_mimg_instruction_matches_gcn_interp_on_gpu() {
    let vk = support::gpu();
    for name in OPS {
        for (tile, r128, levels, clamp, border, sparse) in [
            (8, false, true, 0, 0, false),
            (13, true, false, 2, 0, false),
            (14, false, false, 6, 0, false),
            (10, false, false, 6, 1, true),
            (9, false, false, 6, 2, true),
            (27, false, false, 0, 0, true),
        ] {
            let b = bindings(tile, r128, levels, clamp, border);
            let mut w = wave(name, &b);
            if sparse && *name != "image_get_lod" {
                w.exec = 0x1111_1111_1111_1111;
            }
            let p = program(name, r128, true);
            let mem = memory(&b);
            let (expected, out, _) = interpret(&p, &w, &b, &mem);
            let mut a = abi(&w, &b);
            let words = compile(&p, &mut a).unwrap();
            support::spirv_val(name, &words).unwrap();
            let run = support::run_mem(&vk, &words, &w, &mem).unwrap();
            assert!(!run.boundary);
            support::compare(
                &run.out,
                &a.spread,
                &expected,
                &out,
                opgpu_gcn_spirv::NanMode::Gcn,
            )
            .unwrap_or_else(|e| panic!("{name}: slot {tile} r128={r128}: {e}"));
        }
    }
}

#[test]
#[ignore = "requires Vulkan/Metal; fault guards and native quad topology"]
fn image_faults_and_inactive_memory_guards_on_gpu() {
    let vk = support::gpu();
    let b = bindings(14, false, false, 0, 0);
    for (exec, unknown, expected) in [
        (0, true, 0),
        (u64::MAX, true, Fault::ImageDescriptor.bit()),
        (u64::MAX, false, Fault::Memory.bit()),
    ] {
        let mut w = wave("image_sample_lz", &b);
        w.exec = exec;
        if unknown {
            w.sgpr[4] ^= 1;
        }
        let p = program("image_sample_lz", false, false);
        let words = compile(&p, &mut abi(&w, &b)).unwrap();
        support::spirv_val("image_fault", &words).unwrap();
        let run = support::run_mem(&vk, &words, &w, &Regions::default()).unwrap();
        for l in 0..LANES {
            assert_eq!(run.out[l * OUT_REC as usize + FAULTS as usize], expected);
        }
    }
    for (name, exec, mode, expected) in [
        ("image_get_lod", u64::MAX, 0, 0),
        (
            "image_get_lod",
            0x1111_1111_1111_1111,
            1,
            Fault::ImageQuad.bit(),
        ),
        // A NaN coordinate is converted (to 0), not a fault (S35, ASSUMED).
        ("image_sample_lz", u64::MAX, 2, 0),
    ] {
        let mut w = wave(name, &b);
        w.exec = exec;
        for l in 0..LANES {
            if mode == 0 {
                w.vgpr[0][l] = (if l % 2 == 0 { 0.0f32 } else { 3.0 / 128.0 }).to_bits();
            }
            if mode == 2 {
                w.vgpr[0][l] = f32::NAN.to_bits();
            }
        }
        let p = program(name, false, false);
        let words = compile(&p, &mut abi(&w, &b)).unwrap();
        support::spirv_val("image_domain_fault", &words).unwrap();
        let run = support::run_mem(&vk, &words, &w, &memory(&b)).unwrap();
        for l in 0..LANES {
            assert_eq!(
                run.out[l * OUT_REC as usize + FAULTS as usize],
                if exec >> l & 1 != 0 { expected } else { 0 }
            );
        }
    }
}

/// NaN, infinite, denormal and out-of-range coordinates and LODs, per lane, with the
/// wave whose coordinates already hold what `interp::texture::coordinate` makes of
/// them (S35, ASSUMED: `docs/research/s35-image-coordinates.md`).
fn non_finite_coordinate_cases() -> Vec<(FilterCase, Wave)> {
    const VALUES: [u32; 10] = [
        0x7fc0_0000, // quiet NaN
        0xffc0_1234, // negative NaN with payload
        0x7f80_0000, // +inf
        0xff80_0000, // -inf
        0x0000_0001, // denormal
        0x8000_0001, // negative denormal
        0x4980_0000, // 2^20
        0xcb80_0000, // -2^24
        0x3c00_0000, // 1/128, an ordinary value
        0x3f00_0000, // 0.5
    ];
    let mut cases = Vec::new();
    for (name, levels) in [("image_sample_lz", false), ("image_sample_l", true)] {
        for clamp in [0, 2, 6] {
            let mut b = bindings(14, false, levels, 0, 0);
            b.samplers = vec![filtered_sampler(
                [1, 1],
                u32::from(levels) * 2,
                [clamp, clamp],
                1,
                1 << 29 | 1 << 30,
            )];
            let mut w = wave(name, &b);
            for l in 0..LANES {
                w.vgpr[0][l] = VALUES[l % VALUES.len()];
                w.vgpr[1][l] = VALUES[(l / VALUES.len() + l) % VALUES.len()];
                if levels {
                    w.vgpr[2][l] = VALUES[(l * 3) % VALUES.len()];
                }
            }
            let mut converted = w.clone();
            for v in 0..3 {
                for l in 0..LANES {
                    converted.vgpr[v][l] = interp::texture::coordinate(w.vgpr[v][l]);
                }
            }
            let mem = memory(&b);
            cases.push((
                FilterCase {
                    name: format!("non_finite_{name}_clamp{clamp}"),
                    p: program(name, false, false),
                    w,
                    b,
                    mem,
                },
                converted,
            ));
        }
    }
    cases
}

#[test]
fn non_finite_coordinates_sample_what_the_conversion_predicts() {
    for (c, converted) in non_finite_coordinate_cases() {
        let words =
            compile(&c.p, &mut abi(&c.w, &c.b)).unwrap_or_else(|e| panic!("{}: {e}", c.name));
        support::spirv_val(&c.name, &words).unwrap();
        let (got, outcome, calls) = interpret(&c.p, &c.w, &c.b, &c.mem);
        assert_eq!(calls, 64, "{}: {outcome:?}", c.name);
        let (want, _, _) = interpret(&c.p, &converted, &c.b, &c.mem);
        for v in 32..36 {
            assert_eq!(got.vgpr[v], want.vgpr[v], "{} v{v}", c.name);
        }
    }
    use interp::texture::coordinate;
    assert_eq!(coordinate(0x7fc0_0000), 0);
    assert_eq!(coordinate(0xffc0_1234), 0);
    assert_eq!(coordinate(0x7f80_0000), 0x497f_ffff);
    assert_eq!(coordinate(0xff80_0000), 0xc97f_ffff);
    assert_eq!(coordinate(0x8000_0001), 0x8000_0000);
    assert_eq!(coordinate(0x4980_0000), 0x497f_ffff);
    assert_eq!(coordinate(0x497f_ffff), 0x497f_ffff);
    assert_eq!(coordinate(0x3c00_0000), 0x3c00_0000);
}

#[test]
#[ignore = "requires Vulkan/Metal; NaN/Inf/denormal/out-of-range coordinates render the converted texel"]
fn non_finite_coordinates_render_the_converted_texel_on_gpu() {
    let vk = support::gpu();
    for (c, _) in non_finite_coordinate_cases() {
        let (expected, out, _) = interpret(&c.p, &c.w, &c.b, &c.mem);
        let mut a = abi(&c.w, &c.b);
        let words = compile(&c.p, &mut a).unwrap();
        let run = support::run_mem(&vk, &words, &c.w, &c.mem).unwrap();
        for l in 0..LANES {
            assert_eq!(
                run.out[l * OUT_REC as usize + FAULTS as usize],
                0,
                "{}",
                c.name
            );
        }
        support::compare(
            &run.out,
            &a.spread,
            &expected,
            &out,
            opgpu_gcn_spirv::NanMode::Gcn,
        )
        .unwrap_or_else(|e| panic!("{}: {e}", c.name));
    }
}

fn setup_one_dimensional_cases() -> Vec<FilterCase> {
    OPS.iter()
        .map(|&name| {
            let mut raw = descriptor(8, 4, 7, 2);
            raw[2] = 127;
            raw[3] = (raw[3] & 0x0fff_ffff) | 8 << 28;
            let b = Bindings {
                resources: vec![Resource::new(&raw).unwrap()],
                // Border Y would incorrectly darken bilinear samples if a fictitious
                // second coordinate were admitted. Only X wrap/clamp applies to 1D.
                samplers: vec![filtered_sampler([1, 1], 2, [2, 6], 0, 1 << 29 | 1 << 30)],
            };
            let p = program(name, false, false);
            let w = wave(name, &b);
            let mem = memory(&b);
            FilterCase {
                name: format!("setup_1d_{name}"),
                p,
                w,
                b,
                mem,
            }
        })
        .collect()
}

#[test]
fn setup_one_dimensional_operands_mips_and_filtering_validate() {
    for c in setup_one_dimensional_cases() {
        let words =
            compile(&c.p, &mut abi(&c.w, &c.b)).unwrap_or_else(|e| panic!("{}: {e}", c.name));
        support::spirv_val(&c.name, &words).unwrap();
        let (got, _, calls) = interpret(&c.p, &c.w, &c.b, &c.mem);
        assert_eq!(calls, 64);
        if c.name == "setup_1d_image_load_mip" || c.name == "setup_1d_image_sample_l" {
            assert_eq!(
                got.vgpr[32][0],
                10001f32.to_bits(),
                "1D LOD must immediately follow X"
            );
        }
        if c.name == "setup_1d_image_sample_lz" {
            assert_eq!(got.vgpr[32][0], 1f32.to_bits(), "no Y border taps");
        }
    }
}

#[test]
#[ignore = "requires Vulkan/Metal; all admitted 1D opcodes, offsets, comparison, implicit/explicit LOD and mip differential"]
fn setup_one_dimensional_operations_match_cpu_on_gpu() {
    let vk = support::gpu();
    for c in setup_one_dimensional_cases() {
        let (expected, out, _) = interpret(&c.p, &c.w, &c.b, &c.mem);
        let mut a = abi(&c.w, &c.b);
        let words = compile(&c.p, &mut a).unwrap();
        let run = support::run_mem(&vk, &words, &c.w, &c.mem).unwrap();
        assert!(!run.boundary);
        support::compare(
            &run.out,
            &a.spread,
            &expected,
            &out,
            opgpu_gcn_spirv::NanMode::Gcn,
        )
        .unwrap_or_else(|e| panic!("{}: {e}", c.name));
    }
}

// Query fixtures never map image memory. All operands and code are authored.
fn host_query_binding(df: u32, nf: u32) -> Bindings {
    let mut raw = descriptor(13, df, nf, 2);
    // BC blocks require an aligned pitch in texels, as do the unpacked tests.
    raw[4] = 127 << 13;
    Bindings {
        resources: vec![Resource::new(&raw).unwrap()],
        samplers: vec![filtered_sampler([1, 1], 2, [2, 2], 0, 0)],
    }
}

#[test]
fn host_lod_queries_validate_without_a_sampled_view_or_texel_memory() {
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
        let b = host_query_binding(df, nf);
        let p = program("image_get_lod", false, false);
        let w = wave("image_get_lod", &b);
        let words = compile(&p, &mut abi(&w, &b)).unwrap();
        support::spirv_val("host_lod_query", &words).unwrap();
        let module = opgpu_gcn_spirv::rspirv::dr::load_words(&words).unwrap();
        assert!(!module
            .all_inst_iter()
            .any(|i| i.class.opname.starts_with("Image")));
        // Independent sampler oracle succeeds with no readable texel at all.
        let (got, _, _) = interpret(&p, &w, &b, &Regions::default());
        assert_eq!(got.vgpr[32][0], 0f32.to_bits());
        assert_eq!(got.vgpr[33][0], 0f32.to_bits());
    }
}

fn info_program(mask: u32, r128: bool, alias: bool, flags: u32) -> Program {
    let mut code = mimg("image_get_resinfo", mask, r128, alias).to_vec();
    code[0] |= flags;
    // S# names unallocated registers: this instruction must not read them.
    code[1] = (code[1] & !(31 << 21)) | (31 << 21);
    code.push(END);
    Program::build(&code, Kind::Shader).unwrap()
}

#[test]
fn resinfo_is_samplerless_packed_integer_query_and_validates() {
    for r128 in [false, true] {
        let mut b = bindings(14, r128, true, 0, 0);
        let mut w = wave("image_get_resinfo", &b);
        b.samplers.clear();
        w.sgprs = 16;
        // Just one address register is allocated, even with DA. DMASK=1
        // aliases it; larger packed result spans are checked independently.
        for mask in 1..16 {
            for flags in [0, (1 << 12) | (1 << 13) | (1 << 14) | (1 << 25)] {
                let p = info_program(mask, r128, true, flags);
                let words = compile(&p, &mut abi(&w, &b)).unwrap();
                support::spirv_val("resinfo", &words).unwrap();
                let module = opgpu_gcn_spirv::rspirv::dr::load_words(&words).unwrap();
                assert!(!module
                    .all_inst_iter()
                    .any(|i| i.class.opname.starts_with("Image")));
            }
        }
        w.vgprs = 1;
        compile(&info_program(1, r128, true, 1 << 14), &mut abi(&w, &b)).unwrap();
        assert!(compile(&info_program(3, r128, true, 0), &mut abi(&w, &b)).is_err());
        for flags in [1 << 16, 1 << 17] {
            assert!(
                compile(&info_program(1, r128, true, flags), &mut abi(&w, &b))
                    .unwrap_err()
                    .reason()
                    .contains("TFE/LWE")
            );
        }
        assert!(compile(&info_program(0, r128, true, 0), &mut abi(&w, &b)).is_err());
    }
    // A one-dimensional T# consumes the same single mip register, including DA.
    let mut raw = descriptor(14, 4, 7, 2);
    raw[2] = 127;
    raw[3] = (raw[3] & !(15 << 28)) | (8 << 28);
    let b = Bindings {
        resources: vec![Resource::new(&raw).unwrap()],
        samplers: vec![],
    };
    let mut w = Wave::default();
    w.exec = u64::MAX;
    w.sgpr[4..12].copy_from_slice(&raw);
    let words = compile(&info_program(15, false, false, 1 << 14), &mut abi(&w, &b)).unwrap();
    support::spirv_val("resinfo_1d", &words).unwrap();
    // BASE_LEVEL changes view-relative rules and remains an explicit boundary.
    raw[3] |= 1 << 12;
    let b = Bindings {
        resources: vec![Resource::new(&raw).unwrap()],
        samplers: vec![],
    };
    assert!(compile(&info_program(1, false, false, 0), &mut abi(&w, &b))
        .unwrap_err()
        .reason()
        .contains("base-zero"));
    // Host-only formats query the same descriptor dimensions without a decoder.
    for (df, nf) in [(35, 0), (41, 0), (9, 0)] {
        let mut b = host_query_binding(df, nf);
        let w = wave("image_get_resinfo", &b);
        b.samplers.clear();
        let words = compile(&info_program(15, false, false, 0), &mut abi(&w, &b)).unwrap();
        support::spirv_val("host_resinfo", &words).unwrap();
    }
}

#[test]
#[ignore = "requires Vulkan/Metal; descriptor-only image query results"]
fn descriptor_only_image_queries_execute_without_texels_on_gpu() {
    use opgpu_gcn_spirv::abi::StateReg;
    use support::state_abi::{slot, OUT_REC};
    let vk = support::gpu();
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
        let b = host_query_binding(df, nf);
        let p = program("image_get_lod", false, false);
        let mut w = wave("image_get_lod", &b);
        // Fine derivatives, negative/positive raw LOD, bias and both clamps.
        for bias in [-1.25f32, 0.5, 4.] {
            let mut b = b.clone();
            let mut s = b.samplers[0].words();
            s[2] |= (bias * 256.) as i32 as u32 & 0x3fff;
            s[1] = 128 | (384 << 12); // min=.5, max=1.5
            b.samplers[0] = Sampler::new(s).unwrap();
            w.sgpr[12..16].copy_from_slice(&s);
            let (expected, outcome, _) = interpret(&p, &w, &b, &Regions::default());
            let mut a = abi(&w, &b);
            let words = compile(&p, &mut a).unwrap();
            let run = support::run_mem(&vk, &words, &w, &Regions::default()).unwrap();
            support::compare(
                &run.out,
                &a.spread,
                &expected,
                &outcome,
                opgpu_gcn_spirv::NanMode::Gcn,
            )
            .unwrap();
        }
        let mut b = b;
        b.samplers.clear();
        for mask in [1, 2, 3, 5, 8, 15] {
            for alias in [false, true] {
                let p = info_program(mask, false, alias, 1 << 14);
                let mut w = wave("image_get_resinfo", &host_query_binding(df, nf));
                w.exec = 0x5555_5555_5555_5555;
                for lane in 0..LANES {
                    w.vgpr[0][lane] = (lane % 3) as u32;
                }
                let words = compile(&p, &mut abi(&w, &b)).unwrap();
                let run = support::run_mem(&vk, &words, &w, &Regions::default()).unwrap();
                for lane in 0..LANES {
                    let mip = lane % 3;
                    let expected = [128 >> mip, 64 >> mip, 0, 3];
                    for (dst, k) in (0..4).filter(|k| mask >> k & 1 != 0).enumerate() {
                        let reg = if alias { dst } else { 32 + dst };
                        let want = if w.exec >> lane & 1 != 0 {
                            expected[k]
                        } else {
                            w.vgpr[reg][lane]
                        };
                        assert_eq!(
                            run.out[lane * OUT_REC as usize
                                + slot(StateReg::Vgpr(reg as u8)) as usize],
                            want,
                            "df={df} mask={mask} lane={lane}"
                        );
                    }
                    assert_eq!(run.out[lane * OUT_REC as usize + FAULTS as usize], 0);
                }
            }
        }
    }
}

fn advanced_image_case(
    name: &str,
    mask: u32,
    last: bool,
    alias: bool,
) -> (Program, Bindings, Wave) {
    let b = bindings(8, false, last, 2, 0);
    let mut w = wave("image_sample_lz", &b);
    let parts: Vec<_> = name.split('_').collect();
    let has = |s| parts.contains(&s);
    let mut addr = Vec::new();
    if has("o") {
        addr.push(0);
    }
    if has("b") {
        addr.push(0f32.to_bits());
    }
    if has("c") {
        addr.push(64f32.to_bits());
    }
    if has("d") || has("cd") {
        addr.extend([1. / 128., 0., 0., 1. / 64.].map(f32::to_bits));
    }
    addr.extend([1. / 128., 1. / 64.].map(f32::to_bits));
    if has("l") {
        addr.push(0f32.to_bits());
    }
    if has("cl") {
        addr.push(1f32.to_bits());
    }
    for (k, value) in addr.iter().enumerate() {
        w.vgpr[k].fill(*value);
    }
    let mut code = mimg(name, mask, false, alias).to_vec();
    code.push(END);
    (Program::build(&code, Kind::Shader).unwrap(), b, w)
}

#[test]
fn gather_gradient_clamp_matrix_validates_and_feature_refusals_name_the_opcode() {
    let mut count = 0;
    for (_, name) in opcodes::MIMG {
        let parts: Vec<_> = name.split('_').collect();
        if !(name.starts_with("image_gather4")
            || parts.iter().any(|p| matches!(*p, "d" | "cd" | "cl")))
        {
            continue;
        }
        for alias in [false, true] {
            let masks: &[u32] = if name.starts_with("image_gather4") {
                &[1, 2, 4, 8]
            } else if parts.contains(&"c") {
                &[1]
            } else {
                &[9]
            };
            for &mask in masks {
                let (p, b, w) = advanced_image_case(name, mask, true, alias);
                let mut a = abi(&w, &b);
                a.image_min_lod = true;
                let words =
                    compile(&p, &mut a).unwrap_or_else(|e| panic!("{name} mask={mask}: {e}"));
                support::spirv_val(name, &words).unwrap();
                if parts.contains(&"cl") {
                    let err = compile(&p, &mut abi(&w, &b)).unwrap_err();
                    assert!(err.reason().contains("shaderResourceMinLod"), "{err}");
                    assert_eq!(err.instruction().unwrap().1, *name);
                }
            }
        }
        count += 1;
    }
    assert_eq!(count, 48);
    // Gather always allocates four results, regardless of component mask.
    let (p, b, w) = advanced_image_case("image_gather4_lz", 4, false, false);
    let mut a = abi(&w, &b);
    a.vgprs = 35; // v32..v35; the last destination is out of the allocation.
    assert!(compile(&p, &mut a).unwrap_err().reason().contains("VGPR"));
    let mut code = mimg("image_gather4", 3, false, false).to_vec();
    code.push(END);
    assert!(compile(
        &Program::build(&code, Kind::Shader).unwrap(),
        &mut abi(&w, &b)
    )
    .unwrap_err()
    .reason()
    .contains("DMASK"));
}

#[test]
fn explicit_gradients_allow_per_lane_control_flow_without_implicit_quads() {
    let (p, b, w) = advanced_image_case("image_sample_d", 1, true, false);
    let mut a = abi(&w, &b);
    a.image_quads = false;
    support::spirv_val("explicit_d_no_quads", &compile(&p, &mut a).unwrap()).unwrap();
    let mut code = vec![0x7c22_0300, 0xbf88_0002];
    code.extend(mimg("image_sample_d", 1, false, false));
    code.push(END);
    let p = Program::build(&code, Kind::Shader).unwrap();
    support::spirv_val(
        "divergent_explicit_gradients",
        &compile(&p, &mut a).unwrap(),
    )
    .unwrap();
    let (p, b, w) = advanced_image_case("image_sample_cd", 1, true, false);
    let mut a = abi(&w, &b);
    a.image_quads = false;
    assert!(compile(&p, &mut a).unwrap_err().reason().contains("quad"));
}

#[test]
#[ignore = "requires Vulkan; hand-computed gather order and gradient LOD differential"]
fn gather_gradient_clamp_values_on_gpu() {
    let vk = support::gpu();
    for (name, mask, want, integer) in [
        ("image_gather4_lz", 1, [129., 130., 2., 1.], false),
        ("image_gather4_c_lz", 1, [1., 1., 0., 0.], false),
        ("image_gather4_lz", 8, [1., 1., 1., 1.], false),
        ("image_sample_d", 1, [130., 0., 0., 0.], false),
        ("image_sample_cd", 1, [130., 0., 0., 0.], false),
        ("image_sample_d_cl", 1, [10001., 0., 0., 0.], false),
        ("image_gather4_lz", 1, [258., 259., 131., 130.], true),
    ] {
        let (p, mut b, mut w) = advanced_image_case(name, mask, true, false);
        if integer {
            let mut raw = b.resources[0].words().to_vec();
            raw[1] = (raw[1] & !(15 << 26)) | 4 << 26;
            b.resources[0] = Resource::new(&raw).unwrap();
            w.sgpr[4..12].copy_from_slice(&raw);
        }
        let mut a = abi(&w, &b);
        a.image_min_lod = true;
        let words = compile(&p, &mut a).unwrap();
        support::spirv_val(name, &words).unwrap();
        let run = support::run_mem(&vk, &words, &w, &memory(&b)).unwrap();
        assert_eq!(run.out[FAULTS as usize], 0, "{name}");
        let n = if name.starts_with("image_gather4") {
            4
        } else {
            1
        };
        let mut expected = w.clone();
        for k in 0..n {
            expected.vgpr[32 + k].fill((want[k] as f32).to_bits());
        }
        // The end instruction has no exports, messages or faults.
        let (_, outcome) = support::run_interp(
            w,
            Regions::default(),
            &Program::build(&[END], Kind::Shader).unwrap(),
        );
        support::compare(
            &run.out,
            &a.spread,
            &expected,
            &outcome.unwrap(),
            opgpu_gcn_spirv::NanMode::Gcn,
        )
        .unwrap();
    }
}

#[test]
fn one_dimensional_gradients_read_two_slopes_and_exactly_one_coordinate() {
    for (name, count) in [
        ("image_sample_d", 3),
        ("image_sample_d_cl", 4),
        ("image_sample_c_d_o", 5),
    ] {
        let mut raw = descriptor(8, 4, 7, 0);
        raw[2] = 127;
        raw[3] = (raw[3] & 0x0fff_ffff) | 8 << 28;
        let b = Bindings {
            resources: vec![Resource::new(&raw[..4]).unwrap()],
            samplers: vec![sampler(2, 0, false)],
        };
        let w = wave("image_sample_lz", &b);
        let mut words = mimg(name, 1, true, true).to_vec();
        words.push(END);
        let p = Program::build(&words, Kind::Shader).unwrap();
        let mut a = abi(&w, &b);
        a.image_min_lod = true;
        a.vgprs = count;
        support::spirv_val(name, &compile(&p, &mut a).unwrap()).unwrap();
        a.vgprs = count - 1;
        assert!(
            compile(&p, &mut a).unwrap_err().reason().contains("VGPR"),
            "{name}"
        );
    }
}
