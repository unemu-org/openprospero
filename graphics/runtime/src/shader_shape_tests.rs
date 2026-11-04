// SPDX-License-Identifier: BSD-2-Clause
//! Entirely authored shaders. No external shader/capture inputs are consulted.
use super::*;
use crate::shader::GraphicsAbi;
use opgpu_drawstate::{
    launch,
    state::{Shader, Stage},
};
use opgpu_gcn::{
    cfg::{Kind, Program},
    opcodes,
};
use opgpu_gcn_spirv::{
    compile_full_shape,
    image::{Bindings, Resource, Sampler},
    shape::Compilation,
    Options,
};
use std::collections::BTreeMap;

const END: u32 = 0xbf81_0000;
const EXPORT: [u32; 2] = [0xf800_180f, 0x0706_0504]; // exp mrt0 v4..7 done

fn abi() -> GraphicsAbi {
    let shader = Shader {
        stage: Stage::Ps,
        addr: 0x4000,
        rsrc1: 0x002c_0000 | 7 | (3 << 6), // 32 VGPRs, 32 SGPRs
        rsrc2: 13 << 1,
        user_data: vec![0; 13],
    };
    let launch = launch::pixel(shader.rsrc1, shader.rsrc2, 0, 0).unwrap();
    GraphicsAbi::new(shader, launch, 9, true)
}

fn mov(dst: u32, value: u32) -> [u32; 2] {
    [0x7e00_02ff | dst << 17, value]
}
fn initial() -> Vec<u32> {
    (0..8)
        .flat_map(|r| mov(r, (0.25f32 + r as f32 / 32.).to_bits()))
        .collect()
}
fn alu(count: usize) -> Vec<u32> {
    // v_add_f32 v4, s12, v4: runtime input keeps this chain observable.
    vec![0x0608_080c; count]
}
fn finish(mut code: Vec<u32>) -> Vec<u32> {
    code.extend(EXPORT);
    code.push(END);
    code
}
fn build(code: &[u32], abi: &mut GraphicsAbi) -> Compilation {
    let p = Program::build(code, Kind::Shader).unwrap();
    let result = compile_full_shape(&p, &BTreeMap::new(), abi, &Options::default()).unwrap();
    // The opt-in report API must preserve executable bytes exactly.
    let plain = opgpu_gcn_spirv::compile(&p, abi).unwrap();
    assert_eq!(result.words, plain);
    let s = result.shape.spirv;
    assert_eq!(s.bytes, result.words.len() * 4);
    assert_eq!(
        s.instructions,
        s.memory + s.arithmetic + s.control_flow + s.image + s.other
    );
    assert_eq!(s, SpirvShape::from_words(&result.words).unwrap());
    validate(&result.words);
    result
}

fn validate(words: &[u32]) {
    if std::env::var_os("OPGPU_SYNTHETIC_VALIDATE").is_none() {
        return;
    }
    // Parallel fixtures can emit identical modules. Each validation owns its
    // file so another test cannot remove it while spirv-val is opening it.
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_VALIDATION: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "opgpu-authored-shape-{}-{}-{:016x}.spv",
        std::process::id(),
        NEXT_VALIDATION.fetch_add(1, Ordering::Relaxed),
        fingerprint(words)
    ));
    let bytes: Vec<_> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    std::fs::write(&path, bytes).unwrap();
    let result = std::process::Command::new("spirv-val")
        .args(["--target-env", "vulkan1.1"])
        .arg(&path)
        .output();
    std::fs::remove_file(&path).unwrap();
    let result = result.expect("OPGPU_SYNTHETIC_VALIDATE requires spirv-val");
    assert!(
        result.status.success(),
        "authored module validation: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}
fn report(name: &str, c: &Compilation) {
    eprintln!("synthetic_shape case={name} shape={:?}", c.shape);
}

fn binding(last: u32, linear: bool) -> Bindings {
    let descriptor = [
        0x10000 >> 8,
        10 << 20,
        63 | 63 << 14,
        4 | 5 << 3 | 6 << 6 | 7 << 9 | last << 16 | 8 << 20 | 9 << 28,
        63 << 13,
        0,
        0,
        0,
    ]; // RGBA8 UNORM, 64x64, 1D-thin tiling
    Bindings {
        resources: vec![Resource::new(&descriptor).unwrap()],
        samplers: vec![Sampler::new([
            2 | 2 << 3,
            15 * 256 << 12,
            if linear {
                1 << 20 | 1 << 22 | 2 << 26
            } else {
                0
            },
            0,
        ])
        .unwrap()],
    }
}
fn image_code(count: usize) -> (Vec<u32>, Vec<usize>) {
    let mut code = initial();
    let opcode = opcodes::MIMG
        .iter()
        .find(|(_, n)| *n == "image_sample_l")
        .unwrap()
        .0 as u32;
    let mut sites = Vec::new();
    for _ in 0..count {
        sites.push(code.len());
        // Coordinates v0..2, output v4..7, T# s0..7, S# s8..11.
        code.extend([0xf000_0000 | opcode << 18 | 15 << 8, 4 << 8 | 2 << 21]);
    }
    (finish(code), sites)
}
fn image_abi(
    sites: &[usize],
    last: u32,
    linear: bool,
    candidates: usize,
    hybrid: bool,
) -> GraphicsAbi {
    let mut b = binding(last, linear);
    for n in 1..candidates {
        let mut raw = b.resources[0].words().to_vec();
        raw[0] += n as u32 * 256;
        b.resources.push(Resource::new(&raw).unwrap());
    }
    let mut a = abi().with_images(sites.iter().map(|&s| (s, b.clone())).collect());
    if hybrid {
        a = a.with_native_images(
            sites
                .iter()
                .map(|&s| {
                    (
                        (s, 0, 0),
                        (0, opgpu_gcn_spirv::image::SampleType::FloatBounded),
                    )
                })
                .collect(),
        );
    }
    a
}

#[test]
fn software_mips_taps_candidates_and_repeated_sites_expand_modules() {
    let (one, sites) = image_code(1);
    let point = build(&one, &mut image_abi(&sites, 0, false, 1, false));
    let linear = build(&one, &mut image_abi(&sites, 0, true, 1, false));
    let mip = build(&one, &mut image_abi(&sites, 3, true, 1, false));
    let candidates = build(&one, &mut image_abi(&sites, 0, true, 4, false));
    let hybrid = build(&one, &mut image_abi(&sites, 0, true, 1, true));
    let (many, many_sites) = image_code(4);
    let repeated = build(&many, &mut image_abi(&many_sites, 0, true, 1, false));
    for (name, c) in [
        ("software_point", &point),
        ("software_linear", &linear),
        ("software_four_mips", &mip),
        ("software_four_candidates", &candidates),
        ("hybrid_linear", &hybrid),
        ("software_four_sites", &repeated),
    ] {
        report(name, c);
    }
    assert_eq!(point.shape.lowering.software_taps, 1);
    assert_eq!(linear.shape.lowering.software_taps, 4);
    assert_eq!(mip.shape.lowering.software_levels, 4);
    assert_eq!(mip.shape.lowering.software_taps, 16);
    assert_eq!(candidates.shape.lowering.software_samples, 4);
    assert_eq!(repeated.shape.lowering.software_samples, 4);
    assert_eq!(hybrid.shape.lowering.hybrid_samples, 1);
    assert_eq!(hybrid.shape.lowering.software_samples, 0);
    assert!(hybrid.shape.spirv.image > 0);
    assert_eq!(linear.shape.spirv.image, 0);
    assert!(mip.shape.spirv.bytes > linear.shape.spirv.bytes * 2);
    assert!(candidates.shape.spirv.bytes > linear.shape.spirv.bytes * 2);
    assert!(repeated.shape.spirv.bytes > linear.shape.spirv.bytes * 2);
    assert!(hybrid.shape.spirv.bytes < linear.shape.spirv.bytes);
}

#[test]
fn native_hardware_sampling_is_distinct_from_shader_filtering() {
    let (mut code, sites) = image_code(1);
    let opcode = opcodes::MIMG
        .iter()
        .find(|(_, n)| *n == "image_sample")
        .unwrap()
        .0 as u32;
    code[sites[0]] = 0xf000_0000 | opcode << 18 | 15 << 8;
    let mut b = binding(0, false);
    b.samplers[0] = Sampler::new([2 | 2 << 3 | 1 << 9 | 1 << 21, 0, 3 << 20 | 3 << 22, 0]).unwrap();
    let p = Program::build(&code, Kind::Shader).unwrap();
    let instruction = &p.insts.iter().find(|(at, _)| *at == sites[0]).unwrap().1;
    opgpu_gcn_spirv::image::native_format(instruction, &b.resources[0], Some(&b.samplers[0]))
        .unwrap();
    let mut a = abi()
        .with_images(BTreeMap::from([(sites[0], b)]))
        .with_native_images(BTreeMap::from([(
            (sites[0], 0, 0),
            (0, opgpu_gcn_spirv::image::SampleType::FloatBounded),
        )]));
    let c = build(&code, &mut a);
    report("native_anisotropic", &c);
    assert_eq!(c.shape.lowering.native_samples, 1);
    assert_eq!(c.shape.lowering.hybrid_samples, 0);
    assert_eq!(c.shape.lowering.software_samples, 0);
    assert!(c.shape.spirv.image > 0);
}

fn loop_code(iterations: u32, unrolled: bool) -> Vec<u32> {
    let mut code = initial();
    if unrolled {
        code.extend(alu(iterations as usize));
    } else {
        code.extend([0xbe94_03ff, iterations]); // s_mov_b32 s20, iterations
        code.extend(alu(1));
        let sub = opcodes::SOP2
            .iter()
            .find(|(_, n)| *n == "s_sub_u32")
            .unwrap()
            .0 as u32;
        code.push(0x8000_0000 | sub << 23 | 20 << 16 | 129 << 8 | 20);
        code.push(0xbf06_8014); // s_cmp_eq_u32 s20, 0
        code.push(0xbf84_fffc); // s_cbranch_scc0 -4
    }
    finish(code)
}

#[test]
fn loops_stay_compact_while_straight_line_repetition_and_exact_fp_grow() {
    let short = build(&loop_code(4, false), &mut abi());
    let long = build(&loop_code(64, false), &mut abi());
    let unrolled = build(&loop_code(64, true), &mut abi());
    for (name, c) in [
        ("loop_4", &short),
        ("loop_64", &long),
        ("straight_line_64", &unrolled),
    ] {
        report(name, c);
    }
    assert_eq!(long.shape.lowering.source_loops, 1);
    assert_eq!(long.shape.spirv.loops, 1);
    assert_eq!(unrolled.shape.spirv.loops, 0);
    assert_eq!(short.shape.spirv.bytes, long.shape.spirv.bytes);
    // Exact FP helpers are shared already: repetition grows calls and register
    // traffic rather than copying the entire arithmetic implementation.
    assert!(unrolled.shape.spirv.bytes > long.shape.spirv.bytes);
}

fn tail_code() -> Vec<u32> {
    let mut code = initial();
    // Two nested wave-uniform tests reach the same early-exit tail. The other
    // paths reach a different end. All arithmetic here is authored above.
    code.extend([0xbf06_800c, 0xbf85_0004, 0xbf06_810c, 0xbf85_0006]);
    code.extend(alu(1));
    code.push(0xbf82_0003);
    code.extend([0xbf06_820c, 0xbf85_0002]);
    code.extend(alu(1));
    code.push(END);
    code.extend(alu(16));
    finish(code)
}

#[test]
fn shared_early_exit_tail_is_duplicated() {
    let c = build(&tail_code(), &mut abi());
    report("duplicated_tail", &c);
    assert!(c.shape.lowering.duplicated_blocks > 0);
}

#[cfg(test)]
#[path = "shader_shape_gpu.rs"]
mod gpu_cost;
#[path = "shader_route_tests.rs"]
mod routes;

#[test]
fn register_array_fallback_adds_memory_and_logs_actual_retry_shape() {
    let c = build(&loop_code(16, true), &mut abi());
    let spilled = crate::spill::register_array(&c.words).unwrap();
    let shape = SpirvShape::from_words(&spilled).unwrap();
    validate(&spilled);
    report("scalar_registers", &c);
    eprintln!("synthetic_shape case=register_array_spill shape={shape:?}");
    assert!(shape.memory > c.shape.spirv.memory * 2);
    assert!(shape.bytes > c.shape.spirv.bytes);
    let record = |words: &[u32], ordinal, success| opgpu_vulkan::PipelineCompilation {
        ordinal,
        compile_us: 1,
        success,
        shaders: vec![opgpu_vulkan::PipelineShaderInput {
            module_id: 1,
            stage: 16,
            spirv_bytes: words.len() * 4,
            spirv_fingerprint: fingerprint(words),
        }],
    };
    let stage = [StageShape {
        stage: 16,
        words: &c.words,
        shape: c.shape,
    }];
    let original = pipeline_shape_lines(0x1234, &record(&c.words, 1, false), &stage);
    let retry = pipeline_shape_lines(0x1234, &record(&spilled, 2, true), &stage);
    assert!(original[0].contains("register_array_spill=false"));
    assert!(original[0].contains("success=false"));
    assert!(retry[0].contains("register_array_spill=true"));
    assert!(retry[0].contains(&format!("spirv_bytes={}", spilled.len() * 4)));
    assert!(retry[0].contains("profile_key=0000000000001234 ordinal=2 success=true stage=ps"));
    eprintln!("{}", retry[0]);
    let unavailable = pipeline_shape_lines(0, &record(&[0; 5], 3, false), &stage);
    assert!(unavailable[0].ends_with("shape=unavailable"));
}

#[test]
fn buffer_format_and_inline_candidates_have_aggregate_sites() {
    let mut code = initial();
    // buffer_load_format_xyzw v4..7, v0, s0..3, 0 offen
    let op = opcodes::MUBUF
        .iter()
        .find(|(_, n)| *n == "buffer_load_format_xyzw")
        .unwrap()
        .0 as u32;
    code.extend([0xe000_0000 | op << 18 | 1 << 12, 0x8000_0400]);
    let c = build(&finish(code), &mut abi());
    report("buffer_dynamic_format", &c);
    assert_eq!(c.shape.lowering.buffer_sites, 1);
    assert_eq!(c.shape.lowering.software_samples, 0);

    let mut code = initial();
    code.extend([0xbe80_030c, 0xbe81_0380, 0xbe82_2100]); // dynamic call target s12, high=0
    let p = Program::build(&finish(code), Kind::Shader).unwrap();
    let subs: BTreeMap<_, _> = (0..4)
        .map(|n| {
            let mut body = alu(8);
            body.push(0xbe80_2002); // s_setpc_b64 s2..3
            (
                0x10000 + n * 4096,
                Program::build(&body, Kind::Subroutine).unwrap(),
            )
        })
        .collect();
    let one = BTreeMap::from([subs
        .first_key_value()
        .map(|(&va, p)| (va, p.clone()))
        .unwrap()]);
    let small = compile_full_shape(&p, &one, &mut abi(), &Options::default()).unwrap();
    let large = compile_full_shape(&p, &subs, &mut abi(), &Options::default()).unwrap();
    validate(&small.words);
    validate(&large.words);
    report("inline_one_candidate", &small);
    report("inline_four_candidates", &large);
    assert_eq!(large.shape.lowering.inlined_subroutines, 4);
    assert!(large.shape.spirv.bytes > small.shape.spirv.bytes);
}

fn relative_code(size: u32, vector: bool) -> Vec<u32> {
    let mut code = if vector {
        (0..size)
            .flat_map(|r| mov(r, (r as f32 / 256.).to_bits()))
            .collect()
    } else {
        let mut code = initial();
        for r in 13..size {
            code.push(0xbe80_0380 | r << 16);
        } // initialize non-user SGPRs
        code
    };
    code.push(0xbefc_030b); // s_mov_b32 m0, s11 (runtime index)
    if vector {
        let op = opcodes::VOP1
            .iter()
            .find(|(_, n)| *n == "v_movrelsd_b32")
            .unwrap()
            .0 as u32;
        code.push(0x7e00_0000 | 4 << 17 | op << 9 | 256);
    } else {
        let op = opcodes::SOP1
            .iter()
            .find(|(_, n)| *n == "s_movrels_b32")
            .unwrap()
            .0 as u32;
        code.extend([0xbe80_0000 | 14 << 16 | op << 8, 0x7e08_020e]);
    }
    finish(code)
}

#[test]
fn relative_register_moves_expand_with_the_launch_allocation() {
    for vector in [false, true] {
        let compile = |size: u32| {
            let mut a = abi();
            if vector {
                a.launch.rsrc1.vgprs = size;
            } else {
                a.launch.rsrc1.sgprs = size;
            }
            build(&relative_code(size, vector), &mut a)
        };
        let small = compile(32);
        let large = compile(if vector { 256 } else { 96 });
        report(
            if vector {
                "vgpr_relative_32"
            } else {
                "sgpr_relative_32"
            },
            &small,
        );
        report(
            if vector {
                "vgpr_relative_256"
            } else {
                "sgpr_relative_96"
            },
            &large,
        );
        assert_eq!(large.shape.lowering.relative_register_sites, 1);
        assert!(large.shape.spirv.bytes > small.shape.spirv.bytes);
        assert!(large.shape.spirv.memory > small.shape.spirv.memory);
    }
}

#[test]
fn compact_native_count_is_logged_with_the_pipeline_key() {
    let (code, sites) = image_code(1);
    let mut a = image_abi(&sites, 0, true, 1, false).with_native_images(BTreeMap::from([(
        (sites[0], 0, 0),
        (0, opgpu_gcn_spirv::image::SampleType::CompactNativeFloat),
    )]));
    let c = build(&code, &mut a);
    assert_eq!(c.shape.lowering.native_samples, 1);
    assert_eq!(c.shape.lowering.compact_native_sites, 1);
    assert_eq!(c.shape.lowering.hybrid_samples, 0);
    let record = opgpu_vulkan::PipelineCompilation {
        ordinal: 1,
        compile_us: 0,
        success: true,
        shaders: vec![opgpu_vulkan::PipelineShaderInput {
            module_id: 1,
            stage: 16,
            spirv_bytes: c.words.len() * 4,
            spirv_fingerprint: fingerprint(&c.words),
        }],
    };
    let lines = pipeline_shape_lines(
        0x1234,
        &record,
        &[StageShape {
            stage: 16,
            words: &c.words,
            shape: c.shape,
        }],
    );
    assert!(lines[0].contains("profile_key=0000000000001234"));
    assert!(lines[0].contains("native_sample_sites=1 compact_native_sites=1 hybrid_sample_sites=0 software_sample_sites=0"));
    eprintln!("{}", lines[0]);
}
