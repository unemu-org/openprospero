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
    // One tap body per site, run over (level slot, tap) in a loop: the bilinear
    // taps and the levels of a mip chain share it (S35 LN15 size fix).
    assert_eq!(point.shape.lowering.software_taps, 1);
    assert_eq!(linear.shape.lowering.software_taps, 1);
    assert_eq!(mip.shape.lowering.software_levels, 2);
    assert_eq!(mip.shape.lowering.software_taps, 1);
    assert_eq!(candidates.shape.lowering.software_samples, 4);
    assert_eq!(repeated.shape.lowering.software_samples, 4);
    assert_eq!(hybrid.shape.lowering.hybrid_samples, 1);
    assert_eq!(hybrid.shape.lowering.software_samples, 0);
    assert!(hybrid.shape.spirv.image > 0);
    assert_eq!(linear.shape.spirv.image, 0);
    // Mip levels are run-time data: four levels cost less than twice one level.
    assert!(mip.shape.spirv.bytes > linear.shape.spirv.bytes);
    assert!(mip.shape.spirv.bytes < linear.shape.spirv.bytes * 2);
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
#[path = "shader_pos_zw_tests.rs"]
mod pos_zw;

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

#[path = "../../gcn-spirv/tests/support/spirv_cpu.rs"]
mod spirv_cpu;

#[test]
fn image_coordinates_are_converted_and_reported_without_stopping_the_draw() {
    use opgpu_gcn::interp::texture::coordinate;
    use opgpu_gcn_spirv::rspirv::{dr::Operand, spirv::StorageClass};
    use spirv_cpu::{Cpu, Value};
    const ROOT: u64 = 0x1000_0000;
    const L2: u64 = 0x2000_0000;
    const DATA: u64 = 0x3000_0000;
    const USER: u64 = 0x4000_0000;
    const FAULT: u64 = 0x5000_0000;
    const PARAM: u64 = 0x6000_0000;
    fn put(words: &mut [u32], byte: usize, value: u64) {
        words[byte / 4] = value as u32;
        words[byte / 4 + 1] = (value >> 32) as u32;
    }
    // Runs the authored image_sample_l with `bits` written into component
    // `component` (X, Y or LOD) by a guest move; returns the published fault word,
    // whether the invocation was killed and the exported colour.
    let run = |component: usize, bits: u32| {
        let (mut code, sites) = image_code(1);
        code[component * 2 + 1] = bits;
        let mut a = image_abi(&sites, 0, false, 1, false);
        let b = binding(0, false);
        let mut user = vec![0; 13];
        user[..8].copy_from_slice(b.resources[0].words());
        user[8..12].copy_from_slice(&b.samplers[0].words());
        let compiled = build(&code, &mut a);
        let mut cpu = Cpu::new(&compiled.words);
        let mut root = vec![0; crate::mirror::ROOT_BYTES / 4];
        put(&mut root, 0, L2);
        // The 64x64 RGBA8 image at 0x10000 spans four pages.
        let mut l2 = vec![0; crate::mirror::L2_BYTES / 4];
        for k in 0..4 {
            put(&mut l2, (16 + k) * 8, (DATA + k as u64 * 4096) | 1);
        }
        let data: Vec<u32> = (0..4 * 4096 / 4)
            .map(|k: u32| k.wrapping_mul(0x9e37_79b9))
            .collect();
        let mut push = vec![0; 24];
        put(&mut push, 0, ROOT);
        put(&mut push, 8, FAULT);
        put(&mut push, 24, USER);
        put(&mut push, 88, PARAM);
        cpu.storage(StorageClass::PushConstant, Value::words(&push));
        cpu.memory = vec![
            (ROOT, root),
            (L2, l2),
            (DATA, data),
            (USER, user),
            (FAULT, vec![0; 4]),
            (PARAM, a.runtime_words()),
        ];
        cpu.run();
        let output = cpu
            .module
            .types_global_values
            .iter()
            .find(|i| {
                i.class.opcode == opgpu_gcn_spirv::rspirv::spirv::Op::Variable
                    && i.operands[0] == Operand::StorageClass(StorageClass::Output)
            })
            .unwrap()
            .result_id
            .unwrap();
        let detail: Vec<u32> = (1..4).map(|i| cpu.read32(FAULT + i * 4)).collect();
        assert_eq!(detail, [0; 3], "a diagnostic writes no fault detail");
        (
            cpu.read32(FAULT),
            cpu.killed,
            cpu.variables[&output].clone(),
        )
    };
    for bits in [
        0x7fc0_1234, // NaN
        0xff80_0000, // -infinity
        0x7f80_0000, // +infinity
        1,           // denormal
        0x4980_0000, // 2^20
    ] {
        for component in 0..3 {
            let (flags, killed, colour) = run(component, bits);
            assert!(
                !killed,
                "{bits:#x} in component {component} must not stop the draw"
            );
            assert_eq!(flags, crate::shader::COORDINATE_CONVERTED);
            assert!(!opgpu_vulkan::draw_failed(flags));
            // The texel is the one the converted coordinate selects.
            // A saturated X or Y saturates again once scaled by the 64-texel size.
            let rescaled =
                component < 2 && f32::from_bits(coordinate(bits)).abs() * 64. >= 1_048_576.;
            let (flags, killed, want) = run(component, coordinate(bits));
            let again = if rescaled {
                crate::shader::COORDINATE_CONVERTED
            } else {
                0
            };
            assert_eq!((flags, killed), (again, false));
            assert_eq!(colour, want, "{bits:#x} in component {component}");
            assert_ne!(want, Value::words(&[0; 4]), "the sample reads the image");
        }
    }
}

// Full production ABI: MAP permissions, partial-page coverage, feedback retry
// bits, the common publication epilogue, and fragment discard all execute here.
#[test]
fn scalar_range_graphics_outputs_and_fault_publication_are_exact() {
    memory_graphics_outputs_and_fault_publication_are_exact(0);
}

#[test]
fn buffer_range_graphics_outputs_and_fault_publication_are_exact() {
    for vector in 1..=3 {
        memory_graphics_outputs_and_fault_publication_are_exact(vector);
    }
}

#[test]
fn fetch_tables_graphics_outputs_and_fault_publication_are_exact() {
    for vector in 1..=3 {
        memory_graphics_outputs_and_fault_publication_impl(vector, true);
    }
}

fn memory_graphics_outputs_and_fault_publication_are_exact(vector: u32) {
    memory_graphics_outputs_and_fault_publication_impl(vector, false);
}

fn memory_graphics_outputs_and_fault_publication_impl(vector: u32, table: bool) {
    use opgpu_gcn_spirv::{abi::Fault, rspirv::spirv::StorageClass};
    use spirv_cpu::{Cpu, Value};
    const ROOT: u64 = 0x1000_0000;
    const L2: u64 = 0x2000_0000;
    const DATA: u64 = 0x3000_0000;
    const USER: u64 = 0x4000_0000;
    const FAULT: u64 = 0x5000_0000;
    const PARAM: u64 = 0x6000_0000;
    const FEEDBACK: u64 = 0x7000_0000;
    const COVERAGE: u64 = 0x8000_0000;
    fn put(words: &mut [u32], byte: usize, value: u64) {
        words[byte / 4] = value as u32;
        words[byte / 4 + 1] = (value >> 32) as u32;
    }
    for (base, records, mapped, partial, dirty) in [
        (0x10000, 64, true, false, false),
        (0x10000, 6, true, false, false),
        (0x10000, 0, false, false, true),
        (0x10000, 64, false, false, false),
        (0x10ffc, 64, true, false, false),
        (0x10000, 64, true, true, false),
        (0x10000, 64, true, false, true),
        (0x10000, 64, false, false, true),
        (0x10000, 64, true, true, true),
    ] {
        for early_end in [false, true] {
            for undefined_destination in [false, true] {
                if vector != 0 && undefined_destination {
                    continue;
                }
                let mut a = abi();
                // Poison initialized destinations as well as testing fresh temporaries.
                let mut user = vec![0; 13];
                user[0] = base;
                user[2] = records;
                if vector != 0 {
                    user[3] = 4 | 5 << 3 | 6 << 6 | 7 << 9 | 14 << 15;
                }
                for k in 8..12 {
                    user[k] = (0.25f32 + k as f32 / 32.).to_bits();
                }
                let destination = if undefined_destination { 16 } else { 8 };
                // s_buffer_load_dwordx4, s0..3, 0
                let mut code = if vector == 0 {
                    vec![0xc280_0100 | destination << 15]
                } else if vector == 2 {
                    vec![0xe800_0000 | 7 << 23 | 14 << 19 | 3 << 16, 0x8000_0400]
                } else {
                    let name = if vector == 1 {
                        "buffer_load_dwordx4"
                    } else {
                        "buffer_load_format_xyzw"
                    };
                    let op = opcodes::MUBUF.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
                    vec![0xe000_0000 | op << 18, 0x8000_0400]
                };
                if table {
                    let fetch = [code[0], code[1]];
                    for offset in [16, 32] {
                        code.extend([fetch[0] | offset, fetch[1]]);
                    }
                }
                if !early_end {
                    if vector == 0 {
                        for k in 0..4 {
                            code.push(0x7e00_0200 | (4 + k) << 17 | (destination + k));
                        }
                    }
                    code.extend(EXPORT);
                }
                code.push(END);
                let c = build(&code, &mut a);
                let mut cpu = Cpu::new(&c.words);
                let mut root = vec![0; crate::mirror::ROOT_BYTES / 4];
                put(&mut root, 0, L2);
                let mut l2 = vec![0; crate::mirror::L2_BYTES / 4];
                if mapped {
                    put(&mut l2, 16 * 8, DATA | 1);
                }
                // The second page stays unmapped: a late fault must not touch it.
                if partial {
                    put(&mut l2, crate::mirror::COVERAGE_OFFSET + 16 * 8, COVERAGE);
                }
                let mut coverage = vec![u32::MAX; 4096 / 8 / 4];
                coverage[0] &= !(1 << 8); // only one byte missing in component 2
                let data: Vec<_> = (0..4096 / 4)
                    .map(|k| (0.5f32 + k as f32 / 4096.).to_bits())
                    .collect();
                let aliases = [(if partial { 0x1000c } else { 0x10008 }, 0x10010)];
                let mut feedback = crate::feedback::Table::new(if dirty { &aliases } else { &[] });
                feedback.relocate(FEEDBACK);
                let feedback_words: Vec<_> = feedback
                    .bytes
                    .chunks_exact(4)
                    .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                    .collect();
                let mut push = vec![0; 96 / 4];
                put(&mut push, 0, ROOT);
                put(&mut push, 8, FAULT);
                put(&mut push, 24, USER);
                put(&mut push, 88, PARAM);
                if dirty {
                    put(&mut push, 48, FEEDBACK);
                }
                cpu.storage(StorageClass::PushConstant, Value::words(&push));
                cpu.memory = vec![
                    (ROOT, root),
                    (L2, l2),
                    (DATA, data.clone()),
                    (USER, user.clone()),
                    (FAULT, vec![0; 4]),
                    (PARAM, a.runtime_words()),
                    (FEEDBACK, feedback_words),
                    (COVERAGE, coverage),
                ];
                cpu.run();
                let in_words = if vector >= 2 {
                    if records >= 16 {
                        4
                    } else {
                        0
                    }
                } else {
                    (records / 4).min(4)
                };
                let bad_map = in_words > 0
                    && (!mapped || base == 0x10ffc && in_words > 1 || partial && in_words > 2);
                let feedback_hit = dirty && in_words > 2 && mapped && !partial;
                let want_fault = if bad_map || feedback_hit {
                    Fault::Memory.bit()
                } else if early_end {
                    // A live PS ending without color now refuses the draw.
                    Fault::MissingExport.bit()
                } else {
                    0
                } | if feedback_hit {
                    crate::shader::RESIDENT_FEEDBACK
                } else {
                    0
                };
                assert_eq!(cpu.read32(FAULT), want_fault, "base={base:x} records={records} mapped={mapped} partial={partial} dirty={dirty} early={early_end}");
                if want_fault == 0 {
                    // Successful draws never access the new diagnostic tuple.
                    assert!(!cpu
                        .reads
                        .iter()
                        .any(|at| (FAULT + 4..FAULT + 16).contains(at)));
                    assert_eq!(
                        &cpu.memory.iter().find(|(at, _)| *at == FAULT).unwrap().1,
                        &[0; 4]
                    );
                }
                assert_eq!(
                    cpu.atomics,
                    if want_fault == 0 {
                        vec![]
                    } else {
                        vec![(FAULT, want_fault)]
                    }
                );
                assert_eq!(cpu.killed, early_end || want_fault != 0);
                if !cpu.killed {
                    let output = cpu
                        .module
                        .types_global_values
                        .iter()
                        .find(|i| {
                            i.class.opcode == opgpu_gcn_spirv::rspirv::spirv::Op::Variable
                                && i.operands[0]
                                    == opgpu_gcn_spirv::rspirv::dr::Operand::StorageClass(
                                        StorageClass::Output,
                                    )
                        })
                        .unwrap()
                        .result_id
                        .unwrap();
                    let final_words = if !table {
                        in_words
                    } else if vector >= 2 {
                        if records >= 48 {
                            4
                        } else {
                            0
                        }
                    } else {
                        (records.saturating_sub(32) / 4).min(4)
                    };
                    let want: Vec<_> = (0..4)
                        .map(|k| {
                            if k < final_words as usize {
                                data[(base as usize & 4095) / 4 + if table { 8 } else { 0 } + k]
                            } else {
                                0
                            }
                        })
                        .collect();
                    assert_eq!(cpu.variables[&output], Value::words(&want));
                }
            }
        }
    }
}

#[test]
fn strided_fetch_tables_preserve_fragment_vertex_and_prepass_outputs() {
    use opgpu_gcn_spirv::rspirv::{dr::Operand, spirv::StorageClass};
    use spirv_cpu::{Cpu, Value};
    const ROOT: u64 = 0x1000_0000;
    const L2: u64 = 0x2000_0000;
    const DATA: u64 = 0x3000_0000;
    const USER: u64 = 0x4000_0000;
    const FAULT: u64 = 0x5000_0000;
    const PARAM: u64 = 0x6000_0000;
    const IDS: u64 = 0x7000_0000;
    const RECORD: u64 = 0x8000_0000;
    let op = opcodes::MUBUF
        .iter()
        .find(|(_, n)| *n == "buffer_load_dwordx4")
        .unwrap()
        .0 as u32;
    for stage in ["fragment", "vertex", "prepass"] {
        eprintln!("strided fetch output check: {stage}");
        let mut a = if stage == "fragment" {
            abi()
        } else {
            vertex_abi()
        };
        if stage == "prepass" {
            a = a.with_vertex_mode(crate::shader::VertexMode::Precompute);
        }
        let mut code = initial();
        code.extend(mov(0, 0));
        for offset in [0, 16] {
            code.extend([0xe000_0000 | op << 18 | 1 << 13 | offset, 0x8000_0800]);
        }
        if stage == "fragment" {
            code.extend([0xf800_180f, 0x0b0a_0908]); // mrt0 = v8..11
        } else {
            code.extend([0xf800_00cf, 0x0706_0504]); // safe position
            code.extend([0xf800_020f, 0x0b0a_0908]); // param0 = v8..11
        }
        code.push(END);
        let c = build(&code, &mut a);
        let mut cpu = Cpu::new(&c.words);
        for name in [
            "buffer_fetch_table_inputs",
            "buffer_fetch_table_descriptors",
        ] {
            assert!(
                cpu.module.debug_names.iter().any(|i| matches!(
                    i.operands.as_slice(),
                    [Operand::IdRef(_), Operand::LiteralString(n)] if n == name
                )),
                "{stage}: missing compact table {name}"
            );
        }
        let mut root = vec![0; crate::mirror::ROOT_BYTES / 4];
        root[0] = L2 as u32;
        let mut l2 = vec![0; crate::mirror::L2_BYTES / 4];
        l2[16 * 2] = DATA as u32 | 1;
        let mut user = vec![0; 13];
        user[..4].copy_from_slice(&[0x10000, 20 << 16, 4, 14 << 15]);
        let data: Vec<_> = (0..4096 / 4).map(|k| 1f32.to_bits() + k).collect();
        let mut push = vec![0; 24];
        for (byte, address) in [
            (0, ROOT),
            (8, FAULT),
            (16, USER),
            (24, USER),
            (40, IDS),
            (56, RECORD),
            (80, PARAM),
            (88, PARAM),
        ] {
            push[byte / 4] = address as u32;
        }
        push[36 / 4] = 1;
        cpu.storage(StorageClass::PushConstant, Value::words(&push));
        if stage != "fragment" {
            cpu.storage(
                StorageClass::Input,
                if stage == "prepass" {
                    Value::words(&[0; 3])
                } else {
                    Value::Int(0)
                },
            );
        }
        cpu.memory = vec![
            (ROOT, root),
            (L2, l2),
            (DATA, data.clone()),
            (USER, user),
            (FAULT, vec![0; 4]),
            (PARAM, a.runtime_words()),
            (IDS, vec![0; 3]),
            (
                RECORD,
                vec![
                    0;
                    if stage == "fragment" {
                        4
                    } else {
                        a.vertex_record_bytes() / 4
                    }
                ],
            ),
        ];
        cpu.run();
        assert_eq!(cpu.read32(FAULT), 0, "{stage}");
        assert!(cpu.atomics.is_empty());
        let want = [data[4], 0, 0, 0];
        if stage == "prepass" {
            for (k, value) in want.into_iter().enumerate() {
                assert_eq!(cpu.read32(RECORD + 16 + k as u64 * 4), value, "{stage}");
            }
        } else {
            let output = if stage == "fragment" {
                a.output
            } else {
                a.params[0]
            };
            assert_eq!(cpu.variables[&output], Value::words(&want), "{stage}");
        }
        let reads: Vec<_> = cpu
            .reads
            .iter()
            .copied()
            .filter(|a| (DATA..DATA + 4096).contains(a))
            .collect();
        let repeats = if stage == "vertex" { 3 } else { 1 };
        let expected: Vec<_> = (0..repeats)
            .flat_map(|_| (0..5).map(|k| DATA + k * 4))
            .collect();
        assert_eq!(reads, expected, "{stage}: no read beyond the stride");
    }
}

#[test]
fn scalar_range_instruction_counts_for_large_authored_shaders() {
    use opgpu_gcn_spirv::rspirv::{dr::load_words, spirv::Op};
    // Comparable to the diagnosed 187 read sites, without external shader bytes.
    for (n, sites) in [(16, 12), (8, 24), (4, 48)] {
        let mut code = initial();
        for r in 16..32 {
            code.extend([0xbe80_03ff | r << 16, 0x3f00_0000]);
        }
        let name = format!("s_buffer_load_dwordx{n}");
        let op = opcodes::SMRD.iter().find(|(_, s)| *s == name).unwrap().0 as u32;
        let xor = opcodes::VOP2
            .iter()
            .find(|(_, s)| *s == "v_xor_b32")
            .unwrap()
            .0 as u32;
        for site in 0..sites {
            code.push(0xc000_0000 | op << 22 | 16 << 15 | 1 << 8 | (site * n) % 256);
            for k in 0..n {
                code.push(xor << 25 | 4 << 17 | 4 << 9 | (16 + k));
            }
        }
        let c = build(&finish(code), &mut abi());
        let m = load_words(&c.words).unwrap();
        let atomic_sites = m
            .functions
            .iter()
            .flat_map(|f| &f.blocks)
            .flat_map(|b| &b.instructions)
            .filter(|i| i.class.opcode == Op::AtomicOr)
            .count();
        assert_eq!(atomic_sites, 1);
        report(&format!("scalar_{sites}x{n}"), &c);
        if let Some(dir) = std::env::var_os("OPGPU_SCALAR_SIZE_DUMP") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                std::path::Path::new(&dir).join(format!("scalar_{sites}x{n}.spv")),
                c.words
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        }
    }
}

fn vertex_abi() -> GraphicsAbi {
    let mut a = abi();
    a.shader.stage = Stage::Vs;
    a.launch = launch::vertex(a.shader.rsrc1, a.shader.rsrc2, Some(0)).unwrap();
    a.with_io(opgpu_drawstate::state::ShaderIo {
        vs_out_config: 0,
        pos_format: 4,
        ps_input_ena: 0,
        ps_input_addr: 0,
        ps_in_control: 1,
        baryc_cntl: 0,
        z_format: 0,
        col_format: 9,
        ps_input_cntl: [0; 32],
        primitive_id_en: 0,
    })
}

// Authored Shell UI shape: 52 word/component reads and 12 MADs per guest
// evaluation, including ten dynamic-format components (30 exact quotients).
fn shell_vertex_code() -> Vec<u32> {
    let mut code = initial();
    for (name, count) in [("buffer_load_format_xyzw", 2), ("buffer_load_format_xy", 1)] {
        let op = opcodes::MUBUF.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
        for site in 0..count {
            code.extend([0xe000_0000 | op << 18 | 1 << 13 | site * 16, 0x8000_0400]);
        }
    }
    for site in 0..11 {
        let n = if site == 10 { 1 } else { 3 };
        // tbuffer_load_format_{xy,xyzw}, 32-bit components, indexed by v0.
        code.extend([
            0xe800_0000 | 7 << 23 | 14 << 19 | n << 16 | 1 << 13 | site * 16,
            0x8000_0400,
        ]);
    }
    for _ in 0..12 {
        code.extend([0xd282_0004, 260 | 261 << 9 | 262 << 18]); // v_mad_f32
    }
    code.extend(mov(7, 1f32.to_bits()));
    code.extend([0xf800_00cf, 0x0706_0504]); // exp pos0
    code.extend([0xf800_0a0f, 0x0706_0504]); // exp param0 done
    code.push(END);
    code
}

fn expanded_instructions(words: &[u32]) -> usize {
    use opgpu_gcn_spirv::rspirv::{
        dr::{load_words, Module, Operand},
        spirv::Op,
    };
    fn expanded(m: &Module, function: u32) -> usize {
        let f = m
            .functions
            .iter()
            .find(|f| f.def.as_ref().unwrap().result_id == Some(function))
            .unwrap();
        f.blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .map(|i| {
                if i.class.opcode == Op::FunctionCall {
                    let Operand::IdRef(callee) = i.operands[0] else {
                        panic!("callee");
                    };
                    expanded(m, callee)
                } else {
                    1
                }
            })
            .sum()
    }
    let m = load_words(words).unwrap();
    let Operand::IdRef(entry) = m.entry_points[0].operands[1] else {
        panic!("entry");
    };
    expanded(&m, entry)
}

#[test]
fn shell_vertex_instruction_count() {
    let c = build(&shell_vertex_code(), &mut vertex_abi());
    let size = expanded_instructions(&c.words);
    eprintln!("shell_vertex expanded_body_instructions={size}");
    assert!(size < 11_000, "vertex helper expansion regressed: {size}");
    assert_eq!(c.shape.lowering.buffer_sites, 14);
    report("shell_vertex_52_reads", &c);
    if let Some(dir) = std::env::var_os("OPGPU_VERTEX_SIZE_DUMP") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            std::path::Path::new(&dir).join("shell_vertex.spv"),
            c.words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
    }
}

#[test]
fn vertex_corner_loop_preserves_position_parameters_and_id_order() {
    use opgpu_gcn_spirv::rspirv::{
        dr::Operand,
        spirv::{BuiltIn, Decoration, Op, StorageClass},
    };
    use spirv_cpu::{Cpu, Value};
    // Position is exact finite constants; every parameter channel exposes the
    // raw guest vertex ID. Distinct indices catch sharing the wrong evaluation.
    let mut code = initial();
    let convert = opcodes::VOP1
        .iter()
        .find(|(_, n)| *n == "v_cvt_f32_u32")
        .unwrap()
        .0 as u32;
    code.push(0x7e00_0000 | 4 << 17 | convert << 9 | 256);
    code.extend(mov(7, 1f32.to_bits()));
    code.extend([0xf800_00cf, 0x0706_0504]);
    code.extend([0xf800_0a0f, 0]); // param0 = v0 in all channels
    code.push(END);
    // initial() must not replace the input vertex ID.
    code.drain(..2);
    for rect in [false, true] {
        let c = build(&code, &mut vertex_abi().with_rectlist(rect, false));
        for vertex in 0..6 {
            let mut cpu = Cpu::new(&c.words);
            let mut push = vec![0; 24];
            push[2] = 0x1000_0000; // fault address
            push[10] = 0x2000_0000; // vertex-ID stream
            cpu.storage(StorageClass::PushConstant, Value::words(&push));
            cpu.storage(StorageClass::Input, Value::Int(vertex));
            cpu.memory = vec![
                (0x1000_0000, vec![0]),
                (0x2000_0000, vec![7, 13, 29, 3, 5, 11]),
            ];
            cpu.run();
            assert_eq!(cpu.read32(0x1000_0000), 0);
            assert!(cpu.atomics.is_empty());
            let repetitions = if rect { 3 } else { 1 };
            let stream_first = if rect { 0 } else { vertex / 3 * 3 };
            assert_eq!(
                cpu.reads
                    .iter()
                    .filter(|&&a| a >= 0x2000_0000 && a < 0x2000_0018)
                    .copied()
                    .collect::<Vec<_>>(),
                (0..repetitions)
                    .flat_map(|_| (0..3).map(|k| 0x2000_0000 + (stream_first + k) * 4))
                    .collect::<Vec<_>>()
            );
            let first = vertex as usize / 3 * 3;
            let ids = if rect {
                [7, 13, 29, 35, 29, 13]
            } else {
                [7, 13, 29, 3, 5, 11]
            };
            for (corner, id) in ids[first..first + 3].iter().enumerate() {
                let var = cpu.module.annotations.iter().find_map(|i| match i.operands.as_slice() {
                [Operand::IdRef(var), Operand::Decoration(Decoration::Location), Operand::LiteralBit32(n)] if *n == corner as u32 => Some(*var), _ => None,
            }).unwrap();
                assert_eq!(cpu.variables[&var], Value::words(&[*id; 4]));
            }
            let position = cpu.module.annotations.iter().find_map(|i| match i.operands.as_slice() {
            [Operand::IdRef(var), Operand::Decoration(Decoration::BuiltIn), Operand::BuiltIn(BuiltIn::Position)] => Some(*var), _ => None,
        }).unwrap();
            assert_eq!(
                cpu.variables[&position],
                Value::words(&[
                    (ids[vertex as usize] as f32).to_bits(),
                    0.40625f32.to_bits(),
                    0.71875f32.to_bits(),
                    1f32.to_bits()
                ])
            );
            assert_eq!(
                cpu.module
                    .functions
                    .iter()
                    .flat_map(|f| &f.blocks)
                    .flat_map(|b| &b.instructions)
                    .filter(|i| i.class.opcode == Op::LoopMerge)
                    .count(),
                if rect { 2 } else { 1 }
            );
        }
    }
}

// Authored from the published operation counts, never external shader bytes.
fn fetch_cut_code(vertex: bool) -> Vec<u32> {
    let mut code = initial();
    let mut destinations = Vec::new();
    let vector = opcodes::MUBUF
        .iter()
        .find(|(_, n)| *n == "buffer_load_dwordx3")
        .unwrap()
        .0 as u32;
    let word = opcodes::MUBUF
        .iter()
        .find(|(_, n)| *n == "buffer_load_dword")
        .unwrap()
        .0 as u32;
    let mut dst = 8;
    if vertex {
        for site in 0..44 {
            // Three stable descriptors; per-vertex index plus constant deltas.
            let descriptor = site / 15;
            code.extend([
                0xe000_0000 | vector << 18 | 1 << 13 | (site % 15) * 12,
                0x8000_0000 | descriptor << 16 | dst << 8,
            ]);
            destinations.extend(dst..dst + 3);
            dst += 3;
        }
    }
    for site in 0..if vertex { 62 } else { 117 } {
        let descriptor = site / 39;
        // Vector-register addressed reads from the same descriptor with deltas.
        code.extend([
            0xe000_0000 | word << 18 | 1 << 12 | (site % 39) * 4,
            0x8000_0000 | descriptor << 16 | dst << 8,
        ]);
        destinations.push(dst);
        dst += 1;
    }
    let xor = opcodes::VOP2
        .iter()
        .find(|(_, n)| *n == "v_xor_b32")
        .unwrap()
        .0 as u32;
    for dst in destinations {
        code.push(xor << 25 | 4 << 17 | 4 << 9 | (256 + dst));
    }
    for _ in 0..if vertex { 141 } else { 146 } {
        code.extend([0xd282_0005, 261 | 262 << 9 | 263 << 18]);
    }
    if vertex {
        code.extend([0xf800_00cf, 0x0302_0100]);
        code.extend([0xf800_0a0f, 0x0706_0504]);
        code.push(END);
        code
    } else {
        finish(code)
    }
}

#[test]
fn fetch_cut_instruction_counts_for_large_authored_shaders() {
    for (name, vertex, precompute) in [
        ("fetch_vertex_44_vectors_62_words", true, false),
        ("fetch_prepass_44_vectors_62_words", true, true),
        ("fetch_fragment_117_words", false, false),
    ] {
        let mut a = if vertex { vertex_abi() } else { abi() };
        a.shader.rsrc1 = a.shader.rsrc1 & !63 | 63; // all 256 VGPRs
        a.launch = if vertex {
            launch::vertex(a.shader.rsrc1, a.shader.rsrc2, Some(0)).unwrap()
        } else {
            launch::pixel(a.shader.rsrc1, a.shader.rsrc2, 0, 0).unwrap()
        };
        if precompute {
            a = a.with_vertex_mode(crate::shader::VertexMode::Precompute);
        }
        let c = build(&fetch_cut_code(vertex), &mut a);
        let expanded = expanded_instructions(&c.words);
        let limit = if vertex { 6_000 } else { 4_500 };
        assert!(
            expanded < limit,
            "{name}: {expanded} expanded instructions exceed {limit}"
        );
        assert_eq!(
            c.shape.lowering.buffer_sites,
            if vertex { 106 } else { 117 }
        );
        assert!(c.shape.spirv.bytes < if vertex { 85_000 } else { 60_000 });
        eprintln!("{name} expanded_body_instructions={expanded}");
        report(name, &c);
        if let Some(dir) = std::env::var_os("OPGPU_FETCH_SIZE_DUMP") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                std::path::Path::new(&dir).join(format!("{name}.spv")),
                c.words
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        }
    }
}

// Runtime MAD inputs make these fixtures useful even after driver constant folding.
// Keep the earlier, identical fetch fixtures for comparison with the Fetch cut.
#[test]
fn fragment_cut_instruction_counts_for_runtime_operands_and_images() {
    for (name, vertex, bounded) in [
        ("fragment_prepass_bounded", true, true),
        ("fragment_prepass_arbitrary", true, false),
        ("fragment_pixel_bounded", false, true),
        ("fragment_pixel_arbitrary", false, false),
    ] {
        let mut code = fetch_cut_code(vertex);
        // Keep the runtime seed observable through the complete chain, rather
        // than converging to a constant through repeated multiplication by <1.
        code[6 * 2 + 1] = 1f32.to_bits();
        code[7 * 2 + 1] = (1.0f32 / 1024.0).to_bits();
        let mut seed = vec![0x7e00_0000 | 5 << 17 | 1 << 9 | 12]; // v_mov_b32 v5, s12
        if bounded {
            for (name, bits) in [("v_and_b32", 0x7f_ffff), ("v_or_b32", 0x3f00_0000)] {
                let op = opcodes::VOP2.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
                seed.extend([op << 25 | 5 << 17 | 5 << 9 | 255, bits]);
            }
        }
        code.splice(initial().len()..initial().len(), seed);
        let mut a = if vertex { vertex_abi() } else { abi() };
        a.shader.rsrc1 = a.shader.rsrc1 & !63 | 63;
        a.launch = if vertex {
            launch::vertex(a.shader.rsrc1, a.shader.rsrc2, Some(0)).unwrap()
        } else {
            launch::pixel(a.shader.rsrc1, a.shader.rsrc2, 0, 0).unwrap()
        };
        if vertex {
            a = a.with_vertex_mode(crate::shader::VertexMode::Precompute);
        }
        let c = build(&code, &mut a);
        eprintln!(
            "{name} expanded_body_instructions={}",
            expanded_instructions(&c.words)
        );
        assert!(expanded_instructions(&c.words) < if bounded { 6000 } else { 9000 });
        report(name, &c);
        dump_fragment_fixture(name, &c);
    }
    let (code, sites) = image_code(4);
    let mut b = binding(0, true);
    let mut raw = b.resources[0].words().to_vec();
    raw[1] = 12 << 20 | 7 << 26; // RGBA16 FLOAT
    b.resources[0] = Resource::new(&raw).unwrap();
    let mut a = abi().with_images(sites.iter().map(|&s| (s, b.clone())).collect());
    let c = build(&code, &mut a);
    report("fragment_four_rgba16_linear_samples", &c);
    dump_fragment_fixture("fragment_four_rgba16_linear_samples", &c);
}

fn dump_fragment_fixture(name: &str, c: &Compilation) {
    if let Some(dir) = std::env::var_os("OPGPU_FRAGMENT_SIZE_DUMP") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            std::path::Path::new(&dir).join(format!("{name}.spv")),
            c.words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
    }
}

#[test]
fn fetch_range_proofs_reuse_only_a_common_dominator() {
    use opgpu_gcn_spirv::rspirv::{
        dr::{load_words, Operand},
        spirv::Op,
    };
    let op = opcodes::MUBUF
        .iter()
        .find(|(_, n)| *n == "buffer_load_dwordx4")
        .unwrap()
        .0 as u32;
    for dominating in [false, true] {
        let fetch = |offset| [0xe000_0000 | op << 18 | offset, 0x8000_0400];
        let mut code = initial();
        if dominating {
            code.extend(fetch(0));
        }
        code.extend([0xbf06_800c, 0xbf85_0003]); // if s12 == 0
        code.extend(fetch(16));
        code.push(0xbf82_0002);
        code.extend(fetch(32));
        code.extend(fetch(48));
        let c = build(&finish(code), &mut abi());
        let m = load_words(&c.words).unwrap();
        let proofs: Vec<_> = m
            .debug_names
            .iter()
            .filter_map(|i| match i.operands.as_slice() {
                [Operand::IdRef(id), Operand::LiteralString(n)]
                    if n.starts_with("graphics_buffer_block_") =>
                {
                    Some(*id)
                }
                _ => None,
            })
            .collect();
        let count = m
            .functions
            .iter()
            .flat_map(|f| &f.blocks)
            .flat_map(|b| &b.instructions)
            .filter(|i| {
                i.class.opcode == Op::FunctionCall
                    && matches!(i.operands.first(), Some(Operand::IdRef(id)) if proofs.contains(id))
            })
            .count();
        assert_eq!(
            count,
            if dominating { 1 } else { 3 },
            "sibling proofs cannot escape their arms"
        );
    }
}

#[test]
fn image_weight_complements_are_shared_and_interpolation_bits_are_exact() {
    use opgpu_gcn_spirv::rspirv::{dr::Operand, spirv::Op};
    use spirv_cpu::{Cpu, Value};
    let (code, sites) = image_code(1);
    let c = build(&code, &mut image_abi(&sites, 0, true, 1, false));
    let mut cpu = Cpu::new(&c.words);
    let named = |name: &str| {
        cpu.module
            .debug_names
            .iter()
            .find_map(|i| match i.operands.as_slice() {
                [Operand::IdRef(id), Operand::LiteralString(n)] if n == name => Some(*id),
                _ => None,
            })
            .unwrap()
    };
    let complement = named("image_weight_complement");
    let lerp = named("image_lerp");
    let calls = cpu
        .module
        .functions
        .iter()
        .flat_map(|f| &f.blocks)
        .flat_map(|b| &b.instructions)
        .filter(|i| {
            i.class.opcode == Op::FunctionCall && i.operands[0] == Operand::IdRef(complement)
        })
        .count();
    assert_eq!(
        calls, 2,
        "one complement per x/y weight, shared across all channels/taps"
    );
    let edges = [
        0,
        0x8000_0000,
        1,
        0x8000_0001,
        0x0080_0000,
        0x8080_0000,
        0x3f80_0000,
        0xbf80_0000,
        0x7f80_0000,
        0xff80_0000,
        0x7fa1_2345,
        0xffc2_3456,
    ];
    for weight in [0.0f32, 1.0 / 256.0, 0.25, 0.5, 255.0 / 256.0, 1.0] {
        let inv = cpu.call(complement, &[Value::Int(u64::from(weight.to_bits()))]);
        for a in edges {
            for b in edges {
                let got = cpu
                    .call(
                        lerp,
                        &[
                            Value::Int(a.into()),
                            Value::Int(b.into()),
                            Value::Int(u64::from(weight.to_bits())),
                            inv.clone(),
                        ],
                    )
                    .int() as u32;
                let want = opgpu_gcn::interp::texture::lerp(a, b, weight);
                assert_eq!(got, want, "lerp {a:08x} {b:08x} weight={weight}");
            }
        }
    }
    let mut seed = 0x2026_1207u32;
    for index in 0..2048 {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let weight = (index % 257) as f32 / 256.0;
        let (a, b) = (seed, seed.rotate_left(13));
        let inv = cpu.call(complement, &[Value::Int(u64::from(weight.to_bits()))]);
        let got = cpu
            .call(
                lerp,
                &[
                    Value::Int(a.into()),
                    Value::Int(b.into()),
                    Value::Int(u64::from(weight.to_bits())),
                    inv,
                ],
            )
            .int() as u32;
        assert_eq!(
            got,
            opgpu_gcn::interp::texture::lerp(a, b, weight),
            "lerp {a:08x} {b:08x} weight={weight}"
        );
    }
}

#[test]
fn software_texel_channels_preserve_bits_read_order_and_first_fault() {
    use opgpu_gcn_spirv::{abi::Fault, rspirv::spirv::StorageClass};
    use spirv_cpu::{Cpu, Value};
    const ROOT: u64 = 0x1000_0000;
    const L2: u64 = 0x2000_0000;
    const DATA: u64 = 0x3000_0000;
    const USER: u64 = 0x4000_0000;
    const FAULT: u64 = 0x5000_0000;
    const PARAM: u64 = 0x6000_0000;
    const FEEDBACK: u64 = 0x7000_0000;
    const COVERAGE: u64 = 0x8000_0000;
    fn put(words: &mut [u32], byte: usize, value: u64) {
        words[byte / 4] = value as u32;
        words[byte / 4 + 1] = (value >> 32) as u32;
    }
    for (dfmt, nf, bits, components) in [
        (10, 0, 8, 4),
        (12, 7, 16, 4),
        (14, 7, 32, 4),
        (11, 4, 32, 2),
    ] {
        for (missing, partial, dirty, outside) in [
            (false, false, false, false),
            (true, false, false, false),
            (false, true, false, false),
            (false, false, true, false),
            (false, true, true, false),
            (true, false, true, false),
            (true, true, true, true),
        ] {
            let mut b = binding(0, false);
            let mut raw = b.resources[0].words().to_vec();
            raw[1] = dfmt << 20 | nf << 26;
            b.resources[0] = Resource::new(&raw).unwrap();
            let mut code = mov(0, if outside { 64 } else { 0 }).to_vec();
            code.extend(mov(1, 0));
            let site = code.len();
            let opcode = opcodes::MIMG
                .iter()
                .find(|(_, n)| *n == "image_load")
                .unwrap()
                .0 as u32;
            code.extend([0xf000_0000 | opcode << 18 | 15 << 8, 4 << 8]);
            let mut a = abi().with_images(BTreeMap::from([(site, b)]));
            let c = build(&finish(code), &mut a);
            let mut root = vec![0; crate::mirror::ROOT_BYTES / 4];
            put(&mut root, 0, L2);
            let mut l2 = vec![0; crate::mirror::L2_BYTES / 4];
            if !missing {
                put(&mut l2, 16 * 8, DATA | 1);
            }
            if partial {
                put(&mut l2, crate::mirror::COVERAGE_OFFSET + 16 * 8, COVERAGE);
            }
            let mut coverage = vec![u32::MAX; 4096 / 8 / 4];
            coverage[0] &= !(1 << 4); // second word is missing one byte
            let data = vec![0x80003c00, 0x00017d45, 0x7fa12345, 0xffc23456];
            let mut feedback =
                crate::feedback::Table::new(if dirty { &[(0x10004, 0x10008)] } else { &[] });
            feedback.relocate(FEEDBACK);
            let feedback = feedback
                .bytes
                .chunks_exact(4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                .collect();
            let mut user = vec![0; 13];
            user[..8].copy_from_slice(&raw);
            let mut push = vec![0; 24];
            for (at, address) in [
                (0, ROOT),
                (8, FAULT),
                (24, USER),
                (48, if dirty { FEEDBACK } else { 0 }),
                (88, PARAM),
            ] {
                put(&mut push, at, address);
            }
            let mut cpu = Cpu::new(&c.words);
            cpu.storage(StorageClass::PushConstant, Value::words(&push));
            cpu.memory = vec![
                (ROOT, root),
                (L2, l2),
                (DATA, data.clone()),
                (USER, user),
                (FAULT, vec![0; 4]),
                (PARAM, a.runtime_words()),
                (FEEDBACK, feedback),
                (COVERAGE, coverage),
            ];
            cpu.run();
            let reaches_second = components * bits / 8 > 4;
            let fails = !outside && (missing || (partial || dirty) && reaches_second);
            let want_fault = if fails {
                1 << (Fault::Memory as u32)
            } else {
                0
            } | if !outside && dirty && reaches_second && !missing {
                crate::shader::RESIDENT_FEEDBACK
            } else {
                0
            };
            assert_eq!(
                cpu.read32(FAULT),
                want_fault,
                "dfmt={dfmt} missing={missing} partial={partial} dirty={dirty} outside={outside}"
            );
            assert_eq!(
                cpu.atomics,
                if want_fault == 0 {
                    vec![]
                } else {
                    vec![(FAULT, want_fault)]
                }
            );
            let read_components = if outside || missing {
                0
            } else if fails {
                32 / bits
            } else {
                components
            };
            let reads: Vec<_> = cpu
                .reads
                .iter()
                .copied()
                .filter(|a| (DATA..DATA + 16).contains(a))
                .collect();
            assert_eq!(
                reads,
                (0..read_components)
                    .map(|k| DATA + u64::from(k * bits / 8 / 4 * 4))
                    .collect::<Vec<_>>()
            );
            if !outside && !fails {
                let output = cpu
                    .module
                    .types_global_values
                    .iter()
                    .find(|i| {
                        i.class.opcode == opgpu_gcn_spirv::rspirv::spirv::Op::Variable
                            && i.operands.first()
                                == Some(&opgpu_gcn_spirv::rspirv::dr::Operand::StorageClass(
                                    StorageClass::Output,
                                ))
                    })
                    .unwrap()
                    .result_id
                    .unwrap();
                let bytes: Vec<_> = data.iter().flat_map(|x| x.to_le_bytes()).collect();
                let mut expected = [
                    0,
                    0,
                    0,
                    if matches!(nf, 4 | 5) {
                        1
                    } else {
                        1f32.to_bits()
                    },
                ];
                for k in 0..components as usize {
                    let mut raw = [0; 4];
                    let n = bits as usize / 8;
                    raw[..n].copy_from_slice(&bytes[k * n..(k + 1) * n]);
                    expected[k] = opgpu_gcn::interp::texture::component(
                        u32::from_le_bytes(raw),
                        bits,
                        nf as u8,
                    )
                    .unwrap();
                }
                assert_eq!(cpu.variables[&output], Value::words(&expected));
            }
        }
    }
}

#[test]
fn real_pattern_instruction_counts_for_independent_runtime_fetches_and_mads() {
    // Authored operation shapes from the SPIR-V diagnosis: independent runtime
    // index/offset pairs, no positive float-class assumption, no captured ISA.
    let mut code = Vec::new();
    for r in 0..122 {
        code.push(0x7e00_020c | r << 17); // v_mov_b32 vR, s12
    }
    let word = opcodes::MUBUF
        .iter()
        .find(|(_, n)| *n == "buffer_load_dword")
        .unwrap()
        .0 as u32;
    for k in 0..17 {
        code.extend([
            0xe000_0000 | word << 18 | 3 << 12,
            0x8000_0000 | 124 << 8 | k * 2,
        ]);
    }
    for k in 0..44 {
        code.extend([
            0xe800_0000 | 2 << 16 | 13 << 19 | 7 << 23 | 3 << 12,
            0x8001_0000 | (124 + k * 3) << 8 | (17 + k) * 2,
        ]);
    }
    for _ in 0..141 {
        code.extend([0xd282_007c, 380 | 12 << 9 | 11 << 18]); // arbitrary runtime operands
    }
    for k in 0..4 {
        code.push(0x7e00_0200 | k << 17 | (256 + 124 + k));
    }
    code.extend([0xf800_00cf, 0x0302_0100, END]);
    for prepass in [false, true] {
        let mut a = vertex_abi();
        a.shader.rsrc1 = a.shader.rsrc1 & !63 | 63;
        a.launch = launch::vertex(a.shader.rsrc1, a.shader.rsrc2, Some(0)).unwrap();
        if prepass {
            a = a.with_vertex_mode(crate::shader::VertexMode::Precompute);
        }
        let c = build(&code, &mut a);
        let expanded = expanded_instructions(&c.words);
        let module = opgpu_gcn_spirv::rspirv::dr::load_words(&c.words).unwrap();
        let tables = module.debug_names.iter().filter(|i| matches!(i.operands.as_slice(),
            [_, opgpu_gcn_spirv::rspirv::dr::Operand::LiteralString(n)] if n == "buffer_fetch_table")).count();
        assert_eq!(
            tables, 2,
            "one shared loop for 17 raw and one for 44 typed runtime-address reads"
        );
        assert_eq!(c.shape.lowering.buffer_sites, 61);

        assert!(
            expanded < 11_500,
            "runtime-address fetches expanded to {expanded}"
        );
        let name = if prepass {
            "runtime_addresses_prepass"
        } else {
            "runtime_addresses_vertex"
        };
        eprintln!("{name} expanded_body_instructions={expanded}");
        report(name, &c);
        if let Some(dir) = std::env::var_os("OPGPU_REAL_PATTERN_DUMP") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                std::path::Path::new(&dir).join(format!("{name}.spv")),
                c.words
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        }
    }
    // One genuinely arbitrary operand and addend; multiplying by +1 is the
    // real fragment's frequent exact specialization, independent of classes.
    let mut code = initial();
    for _ in 0..146 {
        code.extend([0xd282_0005, 261 | 242 << 9 | 12 << 18]);
    }
    let c = build(&finish(code), &mut abi());
    assert!(expanded_instructions(&c.words) < 6_000);
    eprintln!(
        "runtime_unit_fragment expanded_body_instructions={}",
        expanded_instructions(&c.words)
    );
    if let Some(dir) = std::env::var_os("OPGPU_REAL_PATTERN_DUMP") {
        std::fs::write(
            std::path::Path::new(&dir).join("runtime_unit_fragment.spv"),
            c.words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
    }
}

#[test]
fn real_pattern_instruction_counts_for_segmented_runtime_fetches() {
    // The real dump interleaves math and address changes: it cannot collapse
    // all 61 fetches into two batches. These authored groups exercise that limit.
    let mut code = Vec::new();
    for r in 0..122 {
        code.push(0x7e00_020c | r << 17);
    }
    let word = opcodes::MUBUF
        .iter()
        .find(|(_, n)| *n == "buffer_load_dword")
        .unwrap()
        .0 as u32;
    let mut address = 0;
    let mut dst = 124;
    let mut mads = 0;
    for (typed, groups) in [
        (false, &[4, 4, 4, 3, 1, 1][..]),
        (true, &[4, 4, 4, 4, 4, 4, 3, 3, 4, 4, 6][..]),
    ] {
        for &count in groups {
            for _ in 0..count {
                code.extend(if typed {
                    [
                        0xe800_0000 | 2 << 16 | 13 << 19 | 7 << 23 | 3 << 12,
                        0x8001_0000 | dst << 8 | address,
                    ]
                } else {
                    [
                        0xe000_0000 | word << 18 | 3 << 12,
                        0x8000_0000 | 124 << 8 | address,
                    ]
                });
                address += 2;
                if typed {
                    dst += 3;
                }
            }
            // Math is a batching barrier, even when it cannot fault in this MODE.
            for _ in 0..8 {
                code.extend([0xd282_007c, 380 | 12 << 9 | 11 << 18]);
                mads += 1;
            }
        }
    }
    for _ in mads..141 {
        code.extend([0xd282_007c, 380 | 12 << 9 | 11 << 18]);
    }
    for k in 0..4 {
        code.push(0x7e00_0200 | k << 17 | (256 + 124 + k));
    }
    code.extend([0xf800_00cf, 0x0302_0100, END]);
    for prepass in [false, true] {
        let mut a = vertex_abi();
        a.shader.rsrc1 = a.shader.rsrc1 & !63 | 63;
        a.launch = launch::vertex(a.shader.rsrc1, a.shader.rsrc2, Some(0)).unwrap();
        if prepass {
            a = a.with_vertex_mode(crate::shader::VertexMode::Precompute);
        }
        let c = build(&code, &mut a);
        let expanded = expanded_instructions(&c.words);
        assert!(
            expanded < 25_000,
            "segmented runtime fetches expanded to {expanded}"
        );
        let module = opgpu_gcn_spirv::rspirv::dr::load_words(&c.words).unwrap();
        let tables = module.debug_names.iter().filter(|i| matches!(i.operands.as_slice(),
            [_, opgpu_gcn_spirv::rspirv::dr::Operand::LiteralString(n)] if n == "buffer_fetch_table")).count();
        assert_eq!(tables, 15);
        let name = if prepass {
            "runtime_segmented_prepass"
        } else {
            "runtime_segmented_vertex"
        };
        eprintln!("{name} expanded_body_instructions={expanded}");
        report(name, &c);
        if let Some(dir) = std::env::var_os("OPGPU_REAL_PATTERN_DUMP") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                std::path::Path::new(&dir).join(format!("{name}.spv")),
                c.words
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        }
    }
}

#[test]
fn full_range_varying_interfaces_match_and_compact_sparse_offsets() {
    use opgpu_gcn_spirv::rspirv::{
        dr::{load_words, Operand},
        spirv::{Decoration, StorageClass},
    };
    fn locations(words: &[u32], class: StorageClass) -> Vec<u32> {
        let module = load_words(words).unwrap();
        let mut locations: Vec<_> = module.annotations.iter().filter_map(|i| {
            let [Operand::IdRef(var), Operand::Decoration(Decoration::Location), Operand::LiteralBit32(location)] = i.operands.as_slice() else { return None };
            module.types_global_values.iter().any(|v| v.result_id == Some(*var)
                && v.operands.first() == Some(&Operand::StorageClass(class)))
                .then_some(*location)
        }).collect();
        locations.sort_unstable();
        locations
    }
    for offsets in [
        (0..6).collect::<Vec<_>>(),
        (0..16).collect(),
        (0..17).collect(),
        (0..32).collect(),
        vec![0, 2, 3, 5],
        vec![31; 17],
    ] {
        for rect in [false, true] {
            let mut io = vertex_abi().io.unwrap();
            io.vs_out_config = 31 << 1;
            io.ps_in_control = offsets.len() as u32;
            for (ctl, offset) in io.ps_input_cntl.iter_mut().zip(&offsets) {
                *ctl = offset | 1 << 10; // also exercise RECTLIST flat locations
            }
            let mut vs_code = initial();
            vs_code.extend(mov(7, 1f32.to_bits()));
            vs_code.extend([0xf80000cf, 0x07060504]); // exp pos0
            for param in 0..32 {
                vs_code.extend([0xf800000f | (32 + param) << 4, 0x07060504]);
            }
            vs_code.push(END);
            let vs = build(
                &vs_code,
                &mut vertex_abi().with_io(io).with_rectlist(rect, false),
            );
            let mut ps_code = initial();
            ps_code.push(0xbefc0380); // s_mov_b32 m0,0
            for attr in 0..offsets.len() {
                // v_interp_mov_f32 v4,p0,attr.x; attr31 must remain addressable.
                ps_code.push(0xc8020002 | 4 << 18 | (attr as u32) << 10);
            }
            let ps = build(
                &finish(ps_code),
                &mut abi().with_io(io).with_rectlist(rect, false),
            );
            let used = offsets
                .iter()
                .copied()
                .collect::<std::collections::BTreeSet<_>>()
                .len() as u32;
            let expected: Vec<_> = (0..used * (if rect { 4 } else { 3 }) + 2).collect();
            assert_eq!(locations(&vs.words, StorageClass::Output), expected);
            assert_eq!(locations(&ps.words, StorageClass::Input), expected);
            // Execute the fragment module with distinguishable hardware
            // parameter values. Sparse offsets must keep their original meaning
            // after compaction, including input slot/parameter 31.
            let mut cpu = spirv_cpu::Cpu::new(&ps.words);
            let mut push = vec![0; 24];
            push[2] = 0x1000_0000;
            cpu.storage(StorageClass::PushConstant, spirv_cpu::Value::words(&push));
            cpu.memory = vec![(0x1000_0000, vec![0])];
            let parameters: Vec<_> = offsets
                .iter()
                .copied()
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            for i in cpu.module.annotations.clone() {
                let [Operand::IdRef(var), Operand::Decoration(Decoration::Location), Operand::LiteralBit32(location)] =
                    i.operands.as_slice()
                else {
                    continue;
                };
                if *location < used * 3 || rect && *location >= used * 3 + 2 {
                    let param = if *location < used * 3 {
                        *location / 3
                    } else {
                        *location - used * 3 - 2
                    };
                    let bits = ((parameters[param as usize] + 1) as f32).to_bits();
                    cpu.variables
                        .insert(*var, spirv_cpu::Value::words(&[bits; 4]));
                }
            }
            cpu.run();
            assert_eq!(cpu.read32(0x1000_0000), 0);
            let output = cpu
                .module
                .types_global_values
                .iter()
                .find(|i| {
                    i.class.opcode == opgpu_gcn_spirv::rspirv::spirv::Op::Variable
                        && i.operands.first() == Some(&Operand::StorageClass(StorageClass::Output))
                })
                .unwrap()
                .result_id
                .unwrap();
            assert_eq!(
                cpu.variables[&output].at(&[0]).int() as u32,
                ((*offsets.last().unwrap() + 1) as f32).to_bits()
            );
        }
    }
}

#[test]
fn unused_pos1_to_pos3_exports_write_nothing() {
    // Draw admission takes POS1-3 only with PA_CL_VS_OUT_CNTL 0 (draw.rs,
    // pos_format_admitted): no consumer, so the exports are dropped.
    let pos0_only = [initial(), vec![0xf800_08cf, 0x0706_0504, END]].concat();
    let with_pos1_3 = [
        initial(),
        // exp pos0 v4..7; exp pos1, pos2 v0..3; exp pos3 v0..3 done.
        vec![
            0xf800_00cf,
            0x0706_0504,
            0xf800_00df,
            0x0302_0100,
            0xf800_00ef,
            0x0302_0100,
            0xf800_08ff,
            0x0302_0100,
            END,
        ],
    ]
    .concat();
    let a = build(&pos0_only, &mut vertex_abi());
    let b = build(&with_pos1_3, &mut vertex_abi());
    // The generic EXP lowering still loads the dropped exports' VGPRs (dead private
    // loads), but the module has the same outputs, stores and control flow.
    use opgpu_gcn_spirv::rspirv::{
        dr::{load_words, Operand},
        spirv::{Op, StorageClass},
    };
    let effects = |words: &[u32]| {
        let m = load_words(words).unwrap();
        let outputs = m
            .types_global_values
            .iter()
            .filter(|i| {
                i.class.opcode == Op::Variable
                    && i.operands.first() == Some(&Operand::StorageClass(StorageClass::Output))
            })
            .count();
        let stores = m
            .functions
            .iter()
            .flat_map(|f| &f.blocks)
            .flat_map(|b| &b.instructions)
            .filter(|i| matches!(i.class.opcode, Op::Store | Op::AtomicOr))
            .count();
        (outputs, stores)
    };
    assert_eq!(effects(&a.words), effects(&b.words));
    assert_eq!(a.shape.spirv.control_flow, b.shape.spirv.control_flow);
}

#[path = "shader_size_tests.rs"]
mod size;

#[test]
fn unsupported_ps_system_inputs_are_refused_by_name() {
    // LINEAR_CENTER (I, J in v0/v1) and ANCILLARY (v2): the LN ln25 layered
    // pass's SPI_PS_INPUT_ENA 0x2020. The shader reads the ancillary word.
    let mut a = abi();
    a.launch = launch::pixel(a.shader.rsrc1, a.shader.rsrc2, 0x2020, 0x2020).unwrap();
    let mut a = a.with_io(opgpu_drawstate::state::ShaderIo {
        vs_out_config: 0,
        pos_format: 4,
        ps_input_ena: 0x2020,
        ps_input_addr: 0x2020,
        ps_in_control: 1,
        baryc_cntl: 0,
        z_format: 0,
        col_format: 9,
        ps_input_cntl: [0; 32],
        primitive_id_en: 0,
    });
    let mut code = vec![0x7e00_0000 | 4 << 17 | 1 << 9 | (256 + 2)]; // v_mov_b32 v4, v2
    for r in 5..8 {
        code.extend(mov(r, 0));
    }
    let code = finish(code);
    let p = Program::build(&code, Kind::Shader).unwrap();
    let error = opgpu_gcn_spirv::compile(&p, &mut a)
        .unwrap_err()
        .to_string();
    assert!(error.contains("PS system input (ANCILLARY)"), "{error}");
}

/// The render-target index extract of the LN ln30 layered passes
/// (`docs/research/s35-ps-ancillary.md`): `v_bfe_u32 v2, v2, 16, 11` reads only bits
/// [26:16] of ANCILLARY. A layered draw supplies them from the host `Layer` input;
/// outside a layered draw the input is refused by name. The flag keys the module.
#[test]
fn ancillary_render_target_index_reads_the_host_layer() {
    let pixel = |layered: bool| {
        let mut a = abi();
        a.launch = launch::pixel(a.shader.rsrc1, a.shader.rsrc2, 0x2020, 0x2020).unwrap();
        a.with_io(opgpu_drawstate::state::ShaderIo {
            vs_out_config: 0,
            pos_format: 4,
            ps_input_ena: 0x2020,
            ps_input_addr: 0x2020,
            ps_in_control: 1,
            baryc_cntl: 0,
            z_format: 0,
            col_format: 9,
            ps_input_cntl: [0; 32],
            primitive_id_en: 0,
        })
        .with_layer(layered)
    };
    // v_bfe_u32 v2, v2, 16, 11; v_cvt_f32_u32 v4, v2; v5..v7 constants.
    let mut code = vec![0xd290_0002, 0x022d_2102, 0x7e08_0d02];
    for r in 5..8 {
        code.extend(mov(r, 0));
    }
    let code = finish(code);
    let p = Program::build(&code, Kind::Shader).unwrap();
    let error = opgpu_gcn_spirv::compile(&p, &mut pixel(false))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("PS system input (ANCILLARY) outside a layered draw"),
        "{error}"
    );
    assert_ne!(
        pixel(false).compilation_key(),
        pixel(true).compilation_key()
    );
    let words = opgpu_gcn_spirv::compile(&p, &mut pixel(true)).unwrap();
    let path = std::env::temp_dir().join(format!(
        "s35-ps-ancillary-{}-{:016x}.spv",
        std::process::id(),
        fingerprint(&words)
    ));
    let bytes: Vec<_> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    std::fs::write(&path, bytes).unwrap();
    let val = std::process::Command::new("spirv-val")
        .args(["--target-env", "vulkan1.1"])
        .arg(&path)
        .output()
        .unwrap();
    let dis = std::process::Command::new("spirv-dis")
        .arg(&path)
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(
        val.status.success(),
        "{}",
        String::from_utf8_lossy(&val.stderr)
    );
    let text = String::from_utf8_lossy(&dis.stdout);
    assert!(text.contains("BuiltIn Layer"), "{text}");
    assert!(!text.contains("Capability Geometry"), "{text}");
    // A program the proof does not cover (a plain read) keeps the refusal, layered too.
    let mut plain = vec![0x7e08_0302]; // v_mov_b32 v4, v2
    for r in 5..8 {
        plain.extend(mov(r, 0));
    }
    let plain = Program::build(&finish(plain), Kind::Shader).unwrap();
    let error = opgpu_gcn_spirv::compile(&plain, &mut pixel(true))
        .unwrap_err()
        .to_string();
    assert!(error.ends_with("PS system input (ANCILLARY)"), "{error}");
}
