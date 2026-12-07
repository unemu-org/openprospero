// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Native policy, exact legacy lowering and complete word parity with main c18b2163.
#[path = "support/float_mode_fixture.rs"]
mod fixture;
#[path = "support/spirv_cpu.rs"]
mod spirv_cpu;
mod support;

use opgpu_gcn::{
    cfg::{Kind, Program},
    interp::{Wave, LANES},
    opcodes,
};
use opgpu_gcn_spirv::rspirv::{
    dr::load_words,
    spirv::{Op, StorageClass},
};
use opgpu_gcn_spirv::{compile_with, FloatMode, Options, StateReg};
use spirv_cpu::{Cpu, Value};
use support::state_abi::{slot, StateAbi, OUT_REC};

fn compile(code: &[u32], mode: u32, float_mode: FloatMode) -> Vec<u32> {
    compile_with(
        &Program::build(code, Kind::Shader).unwrap(),
        &mut StateAbi::for_wave(&Wave {
            mode,
            ..Wave::default()
        }),
        &Options {
            float_mode,
            ..Options::default()
        },
    )
    .unwrap()
}

fn compile_cpu(code: &[u32], mode: u32, float_mode: FloatMode) -> Vec<u32> {
    let mut abi = StateAbi::for_wave(&Wave {
        mode,
        ..Wave::default()
    });
    abi.output_regs = Some(vec![StateReg::Vgpr(10)]);
    compile_with(
        &Program::build(code, Kind::Shader).unwrap(),
        &mut abi,
        &Options {
            float_mode,
            ..Options::default()
        },
    )
    .unwrap()
}

#[test]
fn exact_matches_unmodified_main_word_for_word() {
    // Captured with unmodified main c18b2163da9ad7aaa842bcf02a60f51d6aea1f83,
    // Options::default and the identical authored fixture and StateAbi. These
    // binaries are authored SPIR-V, never console code. No ID/metadata stripping.
    let golden: [&[u8]; 8] = [
        include_bytes!("fixtures/float_mode_main/000.spv"),
        include_bytes!("fixtures/float_mode_main/010.spv"),
        include_bytes!("fixtures/float_mode_main/020.spv"),
        include_bytes!("fixtures/float_mode_main/030.spv"),
        include_bytes!("fixtures/float_mode_main/100.spv"),
        include_bytes!("fixtures/float_mode_main/110.spv"),
        include_bytes!("fixtures/float_mode_main/120.spv"),
        include_bytes!("fixtures/float_mode_main/130.spv"),
    ];
    for (mode, bytes) in fixture::MODES.into_iter().zip(golden) {
        let expected: Vec<_> = bytes
            .chunks_exact(4)
            .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
            .collect();
        let words = compile(&fixture::shader(mode), mode, FloatMode::Exact);
        support::spirv_val("float_mode_exact", &words).unwrap();
        assert_eq!(words.len(), expected.len(), "MODE={mode:03x}");
        assert_eq!(
            words.iter().zip(&expected).position(|(a, b)| a != b),
            None,
            "MODE={mode:03x}"
        );
    }
}

#[test]
fn legacy_float_operations_emit_identical_words_in_both_policies() {
    for mode in fixture::MODES.into_iter().chain([0xc0, 0x1c0]) {
        let mut code = Vec::new();
        let mut classes = 0;
        for &(op, name) in opcodes::VOP3 {
            if !name.ends_with("_legacy_f32") {
                continue;
            }
            // Main refuses legacy special functions with retained denormals.
            if op >= 384 && mode & 0x30 != 0 {
                continue;
            }
            for variant in 0..7 {
                code.extend(fixture::vop(name, 10, [256, 257, 258], variant));
            }
            classes += 1;
        }
        assert_eq!(classes, if mode & 0x30 == 0 { 9 } else { 5 });
        // Also cover the short encodings, including MAC's implicit accumulator.
        for &(op, name) in opcodes::VOP2 {
            if name.ends_with("_legacy_f32") {
                code.push((op as u32) << 25 | 10 << 17 | 1 << 9 | 256);
            }
        }
        if mode & 0x30 == 0 {
            for &(op, name) in opcodes::VOP1 {
                if name.ends_with("_legacy_f32") {
                    code.push(0x7e00_0000 | 10 << 17 | (op as u32) << 9 | 256);
                }
            }
        }
        code.push(0xbf81_0000);
        let exact = compile(&code, mode, FloatMode::Exact);
        let fast = compile(&code, mode, FloatMode::Fast);
        support::spirv_val("legacy_exact", &exact).unwrap();
        support::spirv_val("legacy_fast", &fast).unwrap();
        assert_eq!(exact, fast, "MODE={mode:03x}");
    }
}

fn run_cpu(words: &[u32], wave: &Wave, lanes: usize, flush_float_results: bool) -> Vec<u32> {
    let mut cpu = Cpu::new(words);
    cpu.flush_float_results = flush_float_results;
    let (input, lds) = support::inputs(wave);
    cpu.binding(0, &input);
    cpu.binding(1, &lds);
    let output = cpu.binding(2, &vec![0; OUT_REC as usize * LANES]);
    (0..lanes)
        .map(|lane| {
            cpu.storage(StorageClass::Input, Value::Int(lane as u64));
            cpu.run();
            cpu.variables[&output]
                .at(&[
                    0,
                    lane * OUT_REC as usize + slot(StateReg::Vgpr(10)) as usize,
                ])
                .int() as u32
        })
        .collect()
}

#[test]
fn legacy_zero_products_match_the_gcn_reference_in_both_policies() {
    // Includes both operand orders, both zero signs, signed infinity, signalling
    // and quiet NaNs, signed finite operands, and MODE-flushed denormals.
    let mut triples = Vec::new();
    for zero in [0, 0x8000_0000] {
        for other in [
            0,
            0x8000_0000,
            0x7f80_0000,
            0xff80_0000,
            0x7fa1_2345,
            0xffc2_3456,
            0xbf80_0000,
        ] {
            for c in [0, 0x8000_0000, 0x3f80_0000, 0xbf80_0000] {
                triples.push([zero, other, c]);
                triples.push([other, zero, c]);
            }
        }
    }
    triples.extend([
        [1, 0x7f80_0000, 0x3f80_0000],
        [0x8000_0001, 0x7fc1_2345, 0xbf80_0000],
    ]);
    for name in ["v_mul_legacy_f32", "v_mad_legacy_f32", "v_mac_legacy_f32"] {
        for mode in fixture::MODES {
            // Subnormal cases only assert a zero-product when MODE flushes input.
            let count = if mode & 0x30 == 0 || mode & 0x30 == 0x20 {
                triples.len()
            } else {
                triples.len() - 2
            };
            for variant in 0..7 {
                let mut code = fixture::vop(name, 10, [256, 257, 258], variant).to_vec();
                code.push(0xbf81_0000);
                let p = Program::build(&code, Kind::Shader).unwrap();
                let variants = [FloatMode::Exact, FloatMode::Fast].map(|float_mode| {
                    let words = compile_cpu(&code, mode, float_mode);
                    support::spirv_val("legacy_zero", &words).unwrap();
                    (float_mode, words)
                });
                for batch in triples[..count].chunks(LANES) {
                    let mut wave = Wave {
                        mode,
                        exec: u64::MAX,
                        ..Wave::default()
                    };
                    for (lane, &[a, b, c]) in batch.iter().enumerate() {
                        wave.vgpr[0][lane] = a;
                        wave.vgpr[1][lane] = b;
                        wave.vgpr[2][lane] = c;
                        wave.vgpr[10][lane] = c;
                    }
                    let (expected, result) =
                        support::run_interp(wave.clone(), support::Regions::default(), &p);
                    result.unwrap();
                    for (float_mode, words) in &variants {
                        for (lane, got) in run_cpu(words, &wave, batch.len(), false)
                            .into_iter()
                            .enumerate()
                        {
                            assert_eq!(got, expected.vgpr[10][lane], "{float_mode:?} {name} mode={mode:x} modifier={variant} operands={:x?}",batch[lane]);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn legacy_mad_mac_keep_tiny_products_on_ftz_hosts() {
    // MODE 0xc0 flushes inputs/outputs, but legacy MAD/MAC retain the tiny
    // intermediate product: min-normal * 0.5 + min-normal = 1.5 * min-normal.
    let mode = 0xc0;
    let mut wave = Wave {
        mode,
        exec: 1,
        ..Wave::default()
    };
    wave.vgpr[0][0] = 0x0080_0000;
    wave.vgpr[1][0] = 0x3f00_0000;
    wave.vgpr[2][0] = 0x0080_0000;
    wave.vgpr[10][0] = 0x0080_0000;
    for name in ["v_mad_legacy_f32", "v_mac_legacy_f32"] {
        let mut code = fixture::vop(name, 10, [256, 257, 258], 0).to_vec();
        code.push(0xbf81_0000);
        let p = Program::build(&code, Kind::Shader).unwrap();
        let (expected, result) = support::run_interp(wave.clone(), support::Regions::default(), &p);
        result.unwrap();
        assert_eq!(expected.vgpr[10][0], 0x00c0_0000, "{name}");
        for float_mode in [FloatMode::Exact, FloatMode::Fast] {
            let words = compile_cpu(&code, mode, float_mode);
            support::spirv_val("legacy_tiny_product", &words).unwrap();
            for ftz in [false, true] {
                assert_eq!(
                    run_cpu(&words, &wave, 1, ftz),
                    [0x00c0_0000],
                    "{name} {float_mode:?} FTZ={ftz}"
                );
            }
        }
    }
}

#[test]
fn fast_ieee_admits_mad_literal_aliases_like_normalized_mad() {
    for mode in fixture::MODES.into_iter().chain([0xc0, 0x1c0]) {
        let mode = mode | 0x200;
        for (name, sources, expected) in [
            ("v_madmk_f32", [256, 258, 257], 4.0f32),
            ("v_madak_f32", [256, 257, 258], 6.5f32),
        ] {
            let op = opcodes::VOP2.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
            let code = [op << 25 | 10 << 17 | 1 << 9 | 256, 0x3f00_0000, 0xbf81_0000];
            let mut normalized = fixture::vop("v_mad_f32", 10, sources, 0).to_vec();
            normalized.push(0xbf81_0000);
            let mut wave = Wave {
                mode,
                exec: 1,
                ..Wave::default()
            };
            wave.vgpr[0][0] = 2.0f32.to_bits();
            wave.vgpr[1][0] = 3.0f32.to_bits();
            wave.vgpr[2][0] = 0.5f32.to_bits();
            for input in [&code[..], &normalized] {
                let fast = compile_cpu(input, mode, FloatMode::Fast);
                support::spirv_val("fast_ieee_mad_alias", &fast).unwrap();
                assert_eq!(
                    run_cpu(&fast, &wave, 1, false),
                    vec![expected.to_bits()],
                    "{name} MODE={mode:x}"
                );
                let err = compile_with(
                    &Program::build(input, Kind::Shader).unwrap(),
                    &mut StateAbi::for_wave(&wave),
                    &Options::default(),
                )
                .unwrap_err();
                assert!(err.to_string().contains("MODE.IEEE"), "{err}");
            }
        }
    }
}

#[test]
fn fast_uses_native_arithmetic_and_validates_in_every_mode() {
    for mode in fixture::MODES {
        // Legacy operations intentionally retain the software IEEE repairs.
        let mut code = Vec::new();
        for name in [
            "v_add_f32",
            "v_sub_f32",
            "v_subrev_f32",
            "v_mul_f32",
            "v_mad_f32",
            "v_mac_f32",
            "v_fma_f32",
            "v_min_f32",
            "v_max_f32",
        ] {
            if name == "v_fma_f32" && mode & 0x30 != 0 {
                continue;
            }
            for variant in 0..7 {
                code.extend(fixture::vop(name, 10, [256, 257, 258], variant));
            }
        }
        code.push(0xbf81_0000);
        let fast = compile_cpu(&code, mode, FloatMode::Fast);
        support::spirv_val("float_mode_fast", &fast).unwrap();
        let exact = compile_cpu(&code, mode, FloatMode::Exact);
        assert!(
            fast.len() * 4 < exact.len() * 3,
            "MODE={mode:x}: fast={} exact={}",
            fast.len(),
            exact.len()
        );
        let m = load_words(&fast).unwrap();
        let ops: Vec<_> = m.all_inst_iter().map(|i| i.class.opcode).collect();
        assert!(ops.contains(&Op::FAdd) && ops.contains(&Op::FMul) && ops.contains(&Op::ExtInst));
        assert!(!ops.contains(&Op::UMulExtended)); // no software IEEE multiplier
    }
}

#[test]
fn integer_bit_operations_and_conversions_emit_identical_words_in_both_policies() {
    let mut checked = 0;
    for case in support::cases() {
        let Some(p) = support::program(&case) else {
            continue;
        };
        if !p.insts.iter().all(|(_, i)| {
            let n = i.name();
            !n.contains("f32") || n.starts_with("v_cvt")
        }) {
            continue;
        }
        let (wave, _) = support::setup(&case);
        let mut abi = StateAbi::for_wave(&wave);
        let Ok(exact) = compile_with(&p, &mut abi, &Options::default()) else {
            continue;
        };
        let fast = compile_with(
            &p,
            &mut StateAbi::for_wave(&wave),
            &Options {
                float_mode: FloatMode::Fast,
                ..Options::default()
            },
        )
        .unwrap();
        assert_eq!(exact, fast, "{}", case.name);
        checked += 1;
    }
    assert!(checked > 100, "only {checked} cases");
}

#[test]
fn fast_modifiers_and_minmax_nan_choice_match_the_reference() {
    let finite = [
        [0x3f00_0000, 0x3e80_0000, 0x3f00_0000],
        [0xbf00_0000, 0x3e80_0000, 0x3e80_0000],
        [0x4000_0000, 0x4080_0000, 0xbf80_0000],
        [0, 0x8000_0000, 0x8000_0000],
    ];
    let nan_pairs = [
        [0x7fa1_2345, 0x3f00_0000, 0],
        [0x3f00_0000, 0xffa2_3456, 0],
        [0x7fc1_2345, 0x3f00_0000, 0],
        [0x3f00_0000, 0xffc2_3456, 0],
        [0x7fc1_2345, 0xffc2_3456, 0],
        [0x7fa1_2345, 0xffa2_3456, 0],
        [0x7fc1_2345, 0xffa2_3456, 0],
        [0x7fa1_2345, 0xffc2_3456, 0],
        [0x8000_0000, 0, 0],
        [0, 0x8000_0000, 0],
        [0x7f80_0000, 0xff80_0000, 0],
    ];
    for name in [
        "v_add_f32",
        "v_sub_f32",
        "v_subrev_f32",
        "v_mul_f32",
        "v_mad_f32",
        "v_mac_f32",
        "v_fma_f32",
        "v_min_f32",
        "v_max_f32",
        "v_min_legacy_f32",
        "v_max_legacy_f32",
    ] {
        let minmax = name.contains("min") || name.contains("max");
        let mut triples = finite.to_vec();
        if minmax {
            triples.extend(nan_pairs);
        }
        for mode in [0xc0, 0x1c0, 0x2c0, 0x3c0] {
            // Legacy operations retain main's IEEE-mode refusal.
            if name.ends_with("_legacy_f32") && mode & 0x200 != 0 {
                continue;
            }
            for variant in 0..7 {
                let mut code = fixture::vop(name, 10, [256, 257, 258], variant).to_vec();
                code.push(0xbf81_0000);
                let p = Program::build(&code, Kind::Shader).unwrap();
                let mut wave = Wave {
                    mode,
                    exec: u64::MAX,
                    ..Wave::default()
                };
                for (lane, &[a, b, c]) in triples.iter().enumerate() {
                    wave.vgpr[0][lane] = a;
                    wave.vgpr[1][lane] = b;
                    wave.vgpr[2][lane] = c;
                    wave.vgpr[10][lane] = c;
                }
                let (expected, result) =
                    support::run_interp(wave.clone(), support::Regions::default(), &p);
                result.unwrap();
                let words = compile_cpu(&code, mode, FloatMode::Fast);
                support::spirv_val("fast_modifiers", &words).unwrap();
                for (lane, got) in run_cpu(&words, &wave, triples.len(), false)
                    .into_iter()
                    .enumerate()
                {
                    assert_eq!(
                        got, expected.vgpr[10][lane],
                        "{name} MODE={mode:x} modifier={variant} inputs={:x?}",
                        triples[lane]
                    );
                }
            }
        }
    }
}
