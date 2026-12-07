// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The float cases of spike S21 (`docs/research/s21-metal-float.md`) as GCN instructions:
//! denormals under the MODE values of the policy (chapter 09), signed zeros, NaN payloads,
//! round-to-nearest-even ties, fused and unfused multiply-add, half-precision
//! conversions, CLAMP with and without DX10_CLAMP.
//!
//! Each case states the GCN result (`gcn::interp`'s, which the case checks first) and,
//! where it differs, the result with the host's NaNs ([`NanMode::Host`], the named
//! deviation). The recompiled module must give exactly that in every lane. S21 measured
//! the host itself giving the other answer in most of these cases (denormals flushed,
//! canonical NaN, `0 * -1 = +0`): this is the test that the lowering does not inherit it.

mod support;

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{Wave, LANES};
use opgpu_gcn_spirv::{compile_with, NanMode, Options, StateReg};
use support::state_abi::{slot, StateAbi, OUT_REC};
use support::Regions;

const ADD: [u32; 2] = [0xd206_000a, 0x0002_0300]; // v_add_f32_e64 v10, v0, v1
const SUB: [u32; 2] = [0xd208_000a, 0x0002_0300]; // v_sub_f32_e64 v10, v0, v1
const MUL: [u32; 2] = [0xd210_000a, 0x0002_0300]; // v_mul_f32_e64 v10, v0, v1
const MUL_CLAMP: [u32; 2] = [0xd210_080a, 0x0002_0300]; // ... clamp
const FMA: [u32; 2] = [0xd296_000a, 0x040a_0300]; // v_fma_f32 v10, v0, v1, v2
const MAD: [u32; 2] = [0xd282_000a, 0x040a_0300]; // v_mad_f32 v10, v0, v1, v2
const MIN: [u32; 2] = [0xd21e_000a, 0x0002_0300]; // v_min_f32_e64 v10, v0, v1
const MAX: [u32; 2] = [0xd220_000a, 0x0002_0300]; // v_max_f32_e64 v10, v0, v1
const SQRT: [u32; 2] = [0xd366_000a, 0x0000_0100]; // v_sqrt_f32_e64 v10, v0
const RCP: [u32; 2] = [0xd354_000a, 0x0000_0100]; // v_rcp_f32_e64 v10, v0
const F16: [u32; 2] = [0xd314_000a, 0x0000_0100]; // v_cvt_f16_f32_e64 v10, v0
const F32: [u32; 2] = [0xd316_000a, 0x0000_0100]; // v_cvt_f32_f16_e64 v10, v0
const CEIL: [u32; 2] = [0xd344_000a, 0x0000_0100]; // v_ceil_f32_e64 v10, v0
const TRUNC: [u32; 2] = [0xd342_000a, 0x0000_0100]; // v_trunc_f32_e64 v10, v0
const RNDNE: [u32; 2] = [0xd346_000a, 0x0000_0100]; // v_rndne_f32_e64 v10, v0
const FLOOR: [u32; 2] = [0xd348_000a, 0x0000_0100]; // v_floor_f32_e64 v10, v0
const FRACT: [u32; 2] = [0xd340_000a, 0x0000_0100]; // v_fract_f32_e64 v10, v0
const SIN: [u32; 2] = [0xd36a_000a, 0x0000_0100]; // v_sin_f32_e64 v10, v0
const COS: [u32; 2] = [0xd36c_000a, 0x0000_0100]; // v_cos_f32_e64 v10, v0
const DIV_FMAS: [u32; 2] = [0xd2de_000a, 0x040a_0300]; // v_div_fmas_f32 v10, v0, v1, v2

/// The games' MODE (S21: every capture write but 64): f32 denormals flushed.
const GAME: u32 = 0xc0;
/// f32 denormals kept on input and output.
const KEEP: u32 = 0x30;

struct Case {
    name: &'static str,
    code: [u32; 2],
    ops: [u32; 3],
    mode: u32,
    gcn: u32,
    /// With the host's NaNs, when it differs.
    host: Option<u32>,
}

const fn c(name: &'static str, code: [u32; 2], ops: [u32; 3], mode: u32, gcn: u32) -> Case {
    Case {
        name,
        code,
        ops,
        mode,
        gcn,
        host: None,
    }
}

const fn n(
    name: &'static str,
    code: [u32; 2],
    ops: [u32; 3],
    mode: u32,
    gcn: u32,
    host: u32,
) -> Case {
    Case {
        name,
        code,
        ops,
        mode,
        gcn,
        host: Some(host),
    }
}

const ONE: u32 = 0x3f80_0000;

const CASES: &[Case] = &[
    c("add denorm+denorm, flushed", ADD, [1, 1, 0], GAME, 0),
    c("add denorm+denorm, kept", ADD, [1, 1, 0], KEEP, 2),
    c(
        "add underflow, flushed to the result's sign",
        ADD,
        [0x8080_0001, 0x0080_0000, 0],
        GAME,
        0x8000_0000,
    ),
    c(
        "add underflow, kept",
        ADD,
        [0x8080_0001, 0x0080_0000, 0],
        KEEP,
        0x8000_0001,
    ),
    c(
        "add denormal inputs kept, output flushed (0x10)",
        ADD,
        [0x0040_0000, 0x0040_0000, 0],
        0x10,
        0x0080_0000,
    ),
    c(
        "add denormal inputs flushed (0x20)",
        ADD,
        [0x0040_0000, 0x0040_0000, 0],
        0x20,
        0,
    ),
    c(
        "add denormal output kept (0x20)",
        ADD,
        [0x0080_0001, 0x8080_0000, 0],
        0x20,
        1,
    ),
    c(
        "-0 + -0",
        ADD,
        [0x8000_0000, 0x8000_0000, 0],
        GAME,
        0x8000_0000,
    ),
    c("+0 + -0", ADD, [0, 0x8000_0000, 0], GAME, 0),
    c("1 - 1", SUB, [ONE, ONE, 0], GAME, 0),
    c(
        "1 + 2^-24: tie to even",
        ADD,
        [ONE, 0x3380_0000, 0],
        GAME,
        ONE,
    ),
    c(
        "1 + 3*2^-25: above the tie",
        ADD,
        [ONE, 0x33c0_0000, 0],
        GAME,
        0x3f80_0001,
    ),
    c(
        "(1+2^-23) + 2^-24: tie to even upwards",
        ADD,
        [0x3f80_0001, 0x3380_0000, 0],
        GAME,
        0x3f80_0002,
    ),
    n(
        "NaN payload, first operand, quieted",
        ADD,
        [0x7fa0_0001, ONE, 0],
        GAME,
        0x7fe0_0001,
        0x7fc0_0000,
    ),
    n(
        "NaN payload, second operand",
        ADD,
        [ONE, 0xffc1_2345, 0],
        GAME,
        0xffc1_2345,
        0x7fc0_0000,
    ),
    n(
        "inf - inf: the default NaN",
        ADD,
        [0x7f80_0000, 0xff80_0000, 0],
        GAME,
        0xffc0_0000,
        0x7fc0_0000,
    ),
    c("0 * -1", MUL, [0, 0xbf80_0000, 0], GAME, 0x8000_0000),
    c(
        "2^-100 * 2^-30, flushed",
        MUL,
        [0x0d80_0000, 0x3080_0000, 0],
        GAME,
        0,
    ),
    c(
        "2^-100 * 2^-30, kept",
        MUL,
        [0x0d80_0000, 0x3080_0000, 0],
        KEEP,
        0x0008_0000,
    ),
    c(
        "-2^-100 * 2^-30, flushed to -0",
        MUL,
        [0x8d80_0000, 0x3080_0000, 0],
        GAME,
        0x8000_0000,
    ),
    c("denorm * 1, flushed", MUL, [5, ONE, 0], GAME, 0),
    c("denorm * 1, kept", MUL, [5, ONE, 0], KEEP, 5),
    n(
        "0 * inf: the default NaN",
        MUL,
        [0, 0x7f80_0000, 0],
        GAME,
        0xffc0_0000,
        0x7fc0_0000,
    ),
    n(
        "NaN payload through a multiply",
        MUL,
        [0x7fc1_2345, 0x4000_0000, 0],
        GAME,
        0x7fc1_2345,
        0x7fc0_0000,
    ),
    c(
        "fma is fused: (1+2^-13)(1-2^-13) - 1",
        FMA,
        [0x3f80_0400, 0x3f7f_f800, 0xbf80_0000],
        GAME,
        0xb280_0000,
    ),
    c(
        "mad rounds twice: (1+2^-13)(1-2^-13) - 1",
        MAD,
        [0x3f80_0400, 0x3f7f_f800, 0xbf80_0000],
        GAME,
        0,
    ),
    c("min(NaN, 1)", MIN, [0x7fc0_0001, ONE, 0], GAME, ONE),
    c("min(-0, +0): the second", MIN, [0x8000_0000, 0, 0], GAME, 0),
    c(
        "min(+0, -0): the second",
        MIN,
        [0, 0x8000_0000, 0],
        GAME,
        0x8000_0000,
    ),
    c(
        "max(-0, +0): the first (>=)",
        MAX,
        [0x8000_0000, 0, 0],
        GAME,
        0x8000_0000,
    ),
    n(
        "sqrt(-1): the default NaN",
        SQRT,
        [0xbf80_0000, 0, 0],
        GAME,
        0xffc0_0000,
        0x7fc0_0000,
    ),
    c("sqrt(-0)", SQRT, [0x8000_0000, 0, 0], GAME, 0x8000_0000),
    c("rcp(-0)", RCP, [0x8000_0000, 0, 0], GAME, 0xff80_0000),
    c(
        "f32 2^-24 to an f16 denormal",
        F16,
        [0x3380_0000, 0, 0],
        GAME,
        1,
    ),
    c(
        "f32 NaN to f16 keeps the top payload",
        F16,
        [0x7fc0_2000, 0, 0],
        GAME,
        0x7e01,
    ),
    c("f16 denormal to f32", F32, [1, 0, 0], GAME, 0x3380_0000),
    n(
        "f16 signalling NaN to f32, quieted",
        F32,
        [0x7c01, 0, 0],
        GAME,
        0x7fc0_2000,
        0x7f80_2000,
    ),
    c(
        "CLAMP of NaN with DX10_CLAMP: 0",
        MUL_CLAMP,
        [0x7fc1_2345, ONE, 0],
        0x1c0,
        0,
    ),
    n(
        "CLAMP of NaN without DX10_CLAMP: NaN",
        MUL_CLAMP,
        [0x7fc1_2345, ONE, 0],
        GAME,
        0x7fc1_2345,
        0x7fc0_0000,
    ),
    c("CLAMP of -0", MUL_CLAMP, [0x8000_0000, ONE, 0], GAME, 0),
    // Signs of zero results (coordinator's review of 8b): IEEE rounding functions keep the
    // sign of the operand, fma follows the IEEE zero-sign rule.
    c(
        "ceil(-0.5) = -0",
        CEIL,
        [0xbf00_0000, 0, 0],
        GAME,
        0x8000_0000,
    ),
    c(
        "trunc(-0.5) = -0",
        TRUNC,
        [0xbf00_0000, 0, 0],
        GAME,
        0x8000_0000,
    ),
    c(
        "rndne(-0.4) = -0",
        RNDNE,
        [0xbecc_cccd, 0, 0],
        GAME,
        0x8000_0000,
    ),
    c(
        "floor(-0) = -0",
        FLOOR,
        [0x8000_0000, 0, 0],
        GAME,
        0x8000_0000,
    ),
    c(
        "ceil(-0) = -0",
        CEIL,
        [0x8000_0000, 0, 0],
        GAME,
        0x8000_0000,
    ),
    c("fract(-0) = +0", FRACT, [0x8000_0000, 0, 0], GAME, 0),
    c("fract(-1) = +0", FRACT, [0xbf80_0000, 0, 0], GAME, 0),
    c("sin(-0) = -0", SIN, [0x8000_0000, 0, 0], GAME, 0x8000_0000),
    c("sin(+0) = +0", SIN, [0, 0, 0], GAME, 0),
    c(
        "sin(-1 turn) = -0",
        SIN,
        [0xbf80_0000, 0, 0],
        GAME,
        0x8000_0000,
    ),
    c("sin(+2 turns) = +0", SIN, [0x4000_0000, 0, 0], GAME, 0),
    c("cos(-1 turn) = 1", COS, [0xbf80_0000, 0, 0], GAME, ONE),
    // Out of the domain [-256, 256]: "float 0" (12-107) and "float 1" (12-77).
    c("sin(-300): float 0", SIN, [0xc396_0000, 0, 0], GAME, 0),
    c("sin(300): float 0", SIN, [0x4396_0000, 0, 0], GAME, 0),
    c("sin(-inf): float 0", SIN, [0xff80_0000, 0, 0], GAME, 0),
    c("cos(-300): float 1", COS, [0xc396_0000, 0, 0], GAME, ONE),
    c(
        "fma: -0 product + -0 = -0",
        FMA,
        [0, 0xbf80_0000, 0x8000_0000],
        GAME,
        0x8000_0000,
    ),
    c(
        "fma: +0 product + -0 = +0",
        FMA,
        [0x8000_0000, 0xbf80_0000, 0x8000_0000],
        GAME,
        0,
    ),
    c(
        "fma: 1 * -1 + 1 = +0",
        FMA,
        [ONE, 0xbf80_0000, ONE],
        GAME,
        0,
    ),
    c(
        "fma: -2^-140 underflow, flushed to -0",
        FMA,
        [0x1c80_0000, 0x9c80_0000, 0],
        GAME,
        0x8000_0000,
    ),
    // Residuals far below the normal range (coordinator's round 3): the sign comes from an
    // exact comparison of |a*b| and |c|.
    c(
        "fma: (1+2^-23) * -(1+2^-23)2^-126 + (1+2^-22)2^-126 = -2^-172: -0",
        FMA,
        [0x3f80_0001, 0x8080_0001, 0x0080_0002],
        GAME,
        0x8000_0000,
    ),
    c(
        "fma: (1+2^-23) * (1+2^-23)2^-126 - (1+3*2^-23)2^-126 < 0: -0",
        FMA,
        [0x3f80_0001, 0x0080_0001, 0x8080_0003],
        GAME,
        0x8000_0000,
    ),
    c(
        "fma: (1+2^-23) * -(1+2^-23)2^-126 + (1+3*2^-23)2^-126 > 0: +0",
        FMA,
        [0x3f80_0001, 0x8080_0001, 0x0080_0003],
        GAME,
        0,
    ),
    c(
        "fma: 2^-63 * -2^-63 + 2^-126 cancels: +0",
        FMA,
        [0x2000_0000, 0xa000_0000, 0x0080_0000],
        GAME,
        0,
    ),
    c(
        "div_fmas: -2^-172 residual: -0",
        DIV_FMAS,
        [0x3f80_0001, 0x8080_0001, 0x0080_0002],
        GAME,
        0x8000_0000,
    ),
    c(
        "div_fmas: -2^-140 underflow, flushed to -0",
        DIV_FMAS,
        [0x1c80_0000, 0x9c80_0000, 0],
        GAME,
        0x8000_0000,
    ),
    c(
        "div_fmas: -0 product + -0 = -0",
        DIV_FMAS,
        [0, 0xbf80_0000, 0x8000_0000],
        GAME,
        0x8000_0000,
    ),
];

#[test]
fn float_instruction_helpers_validate_all_s21_modes_without_gpu() {
    for case in CASES {
        let code = [case.code[0], case.code[1], 0xbf81_0000];
        let p = Program::build(&code, Kind::Shader).unwrap();
        let mut wave = Wave {
            exec: u64::MAX,
            mode: case.mode,
            ..Wave::default()
        };
        for (k, &value) in case.ops.iter().enumerate() {
            wave.vgpr[k] = [value; LANES];
        }
        let (expected, result) = support::run_interp(wave.clone(), Regions::default(), &p);
        result.unwrap();
        assert_eq!(expected.vgpr[10][0], case.gcn, "{}", case.name);
        for nan in [NanMode::Gcn, NanMode::Host] {
            let words = compile_with(
                &p,
                &mut StateAbi::for_wave(&wave),
                &Options {
                    nan,
                    ..Options::default()
                },
            )
            .unwrap();
            support::spirv_val("shared_float_modes", &words).unwrap();
        }
    }
}

#[test]
fn s21_float_cases() {
    let vk = support::gpu();
    let mut bad = Vec::new();
    for case in CASES {
        let code = [case.code[0], case.code[1], 0xbf81_0000];
        let p = Program::build(&code, Kind::Shader).unwrap();
        let mut w = Wave {
            exec: u64::MAX,
            mode: case.mode,
            ..Wave::default()
        };
        for (k, v) in case.ops.iter().enumerate() {
            w.vgpr[k] = [*v; LANES];
        }
        let w0 = w.clone();
        let (wf, r) = support::run_interp(w, Regions::default(), &p);
        if let Err(e) = r {
            bad.push(format!("{}: interpreter {e:?}", case.name));
            continue;
        }
        if wf.vgpr[10][0] != case.gcn {
            bad.push(format!(
                "{}: interpreter {:#x}, case says {:#x}",
                case.name, wf.vgpr[10][0], case.gcn
            ));
        }
        for nan in [NanMode::Gcn, NanMode::Host] {
            let want = match nan {
                NanMode::Gcn => case.gcn,
                NanMode::Host => case.host.unwrap_or(case.gcn),
            };
            let mut abi = StateAbi::for_wave(&w0);
            let words = match compile_with(
                &p,
                &mut abi,
                &Options {
                    nan,
                    ..Options::default()
                },
            ) {
                Ok(w) => w,
                Err(e) => {
                    bad.push(format!("{} ({nan:?}): refused: {e}", case.name));
                    continue;
                }
            };
            support::spirv_val("float_case", &words).unwrap();
            let (inp, lds) = support::inputs(&w0);
            let out = vk
                .run(&words, &[&inp, &lds], OUT_REC as usize * 64)
                .unwrap();
            for l in 0..LANES {
                let got = out[l * OUT_REC as usize + slot(StateReg::Vgpr(10)) as usize];
                if got != want {
                    bad.push(format!(
                        "{} ({nan:?}): lane {l} {got:#x}, want {want:#x}",
                        case.name
                    ));
                    break;
                }
            }
        }
    }
    for b in &bad {
        eprintln!("  {b}");
    }
    eprintln!("{} float cases, NaN modes Gcn and Host", CASES.len());
    assert!(bad.is_empty(), "{} mismatches", bad.len());
}

/// Both NaN modes in one binary: a module built with the host's NaNs gives a different
/// NaN payload, which the strict comparison must reject and the deviation's accept; the
/// module built with the GCN rule passes the strict one.
#[test]
fn strict_mode_rejects_a_nan_payload_difference() {
    let vk = support::gpu();
    let code = [ADD[0], ADD[1], 0xbf81_0000];
    let p = Program::build(&code, Kind::Shader).unwrap();
    let mut w = Wave {
        exec: u64::MAX,
        mode: GAME,
        ..Wave::default()
    };
    w.vgpr[0] = [0x7fa0_0001; LANES];
    w.vgpr[1] = [ONE; LANES];
    let (wf, r) = support::run_interp(w.clone(), Regions::default(), &p);
    let o = r.unwrap();
    let run = |nan| {
        let mut abi = StateAbi::for_wave(&w);
        let words = compile_with(
            &p,
            &mut abi,
            &Options {
                nan,
                ..Options::default()
            },
        )
        .unwrap();
        let (inp, lds) = support::inputs(&w);
        let out = vk
            .run(&words, &[&inp, &lds], OUT_REC as usize * 64)
            .unwrap();
        (out, abi.spread)
    };
    let (host, sp) = run(NanMode::Host);
    assert!(support::compare(&host, &sp, &wf, &o, NanMode::Gcn).is_err());
    assert!(support::compare(&host, &sp, &wf, &o, NanMode::Host).is_ok());
    let (gcn, sp) = run(NanMode::Gcn);
    assert!(support::compare(&gcn, &sp, &wf, &o, NanMode::Gcn).is_ok());
}

/// `v_fma_f32` near cancellation, below and around the normal range, in the games' MODE:
/// `c` is `-(a*b)` rounded, nudged by a few ULP, so the exact residual is tiny and of
/// either sign or zero. Every lane must give the interpreter's bits (it computes the
/// fused result exactly on the CPU, then flushes).
#[test]
fn fma_near_cancellation() {
    let vk = support::gpu();
    let code = [FMA[0], FMA[1], 0xbf81_0000];
    let p = Program::build(&code, Kind::Shader).unwrap();
    let mut x = 0x0f3a_9c41_2026_1018u64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let mut bad = Vec::new();
    let (mut neg0, mut pos0) = (0, 0);
    for _ in 0..32 {
        let mut w = Wave {
            exec: u64::MAX,
            mode: GAME,
            ..Wave::default()
        };
        for l in 0..LANES {
            let r = next();
            // |a*b| between 2^-126 and 2^-110, a and b of any sizes that give it
            let ea = 60 + (r % 60) as u32;
            let eb = (127 + 127 - 126 + (r >> 8) as u32 % 16)
                .saturating_sub(ea)
                .max(1);
            let a = (r as u32 & 0x8000_0000) | ea << 23 | (r >> 16) as u32 & 0x7f_ffff;
            let b =
                ((r >> 1) as u32 & 0x8000_0000) | eb.min(254) << 23 | (r >> 40) as u32 & 0x7f_ffff;
            let prod = f32::from_bits(a) * f32::from_bits(b);
            let c = (-prod).to_bits() as i64 + ((r >> 60) as i64 - 8);
            w.vgpr[0][l] = a;
            w.vgpr[1][l] = b;
            w.vgpr[2][l] = if (c as u32) & 0x7f80_0000 == 0 {
                0
            } else {
                c as u32
            };
        }
        let (wf, r) = support::run_interp(w.clone(), Regions::default(), &p);
        r.unwrap();
        let mut abi = StateAbi::for_wave(&w);
        let words = compile_with(&p, &mut abi, &Options::default()).unwrap();
        let (inp, lds) = support::inputs(&w);
        let out = vk
            .run(&words, &[&inp, &lds], OUT_REC as usize * 64)
            .unwrap();
        for l in 0..LANES {
            let got = out[l * OUT_REC as usize + slot(StateReg::Vgpr(10)) as usize];
            match wf.vgpr[10][l] {
                0x8000_0000 => neg0 += 1,
                0 => pos0 += 1,
                _ => {}
            }
            if got != wf.vgpr[10][l] {
                bad.push(format!(
                    "{:#x} * {:#x} + {:#x}: {got:#x}, interpreter {:#x}",
                    w.vgpr[0][l], w.vgpr[1][l], w.vgpr[2][l], wf.vgpr[10][l]
                ));
            }
        }
    }
    for b in bad.iter().take(20) {
        eprintln!("  {b}");
    }
    eprintln!(
        "fma near cancellation: {neg0} lanes -0, {pos0} lanes +0 of {}",
        32 * LANES
    );
    assert!(bad.is_empty(), "{} mismatches", bad.len());
    assert!(
        neg0 > 100 && pos0 > 100,
        "too few tiny results: {neg0}, {pos0}"
    );
}

/// The integer sign rule of `fma_flushed` (`src/valu/fp.rs`), modelled on the CPU and
/// checked on many near-cancelling triples against the exact sign: `a*b` is exact in
/// f64 (48 significant bits) and rounding the sum keeps its sign and zero. On the M5 Pro
/// the host's fused result already has these signs (MEASURED, `fma_near_cancellation`),
/// so this is what checks the rule itself.
#[test]
fn fma_sign_rule_is_exact() {
    fn unpack(x: u32) -> (i32, u64) {
        (
            (x >> 23 & 0xff) as i32,
            u64::from(x & 0x7f_ffff | 0x80_0000),
        )
    }
    // The rule for non-zero normal a, b, c of opposite product/c signs: (|ab| > |c|, eq).
    fn product_vs(a: u32, b: u32, c: u32) -> (bool, bool) {
        let ((ea, ma), (eb, mb), (ec, mc)) = (unpack(a), unpack(b), unpack(c));
        let d = ec + 150 - ea - eb;
        if d <= 22 {
            return (true, false);
        }
        if d >= 25 {
            return (false, false);
        }
        let (p, q) = (ma * mb, mc << d);
        (p > q, p == q)
    }
    let mut x = 0x5eed_f0a1_2026_1018u64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let (mut n, mut zeros) = (0, 0);
    for _ in 0..2_000_000 {
        let r = next();
        // The product's exponent field near the bottom of the normal range (1 to 24).
        let e = 1 + (r % 24) as i32;
        let ea = 1 + ((r >> 8) % 200) as i32;
        let eb = e + 127 - ea;
        if !(1..=254).contains(&eb) {
            continue;
        }
        let (ea, eb) = (ea as u32, eb as u32);
        // A quarter of the operands have short significands, so that the product is an
        // f32 and c can cancel it exactly.
        let m = if (r >> 52) & 3 == 0 {
            0x7f_0000
        } else {
            0x7f_ffff
        };
        let a = ea << 23 | (r >> 16) as u32 & m;
        let b = 0x8000_0000 | eb << 23 | (r >> 40) as u32 & m;
        let prod = f64::from(f32::from_bits(a)) * f64::from(f32::from_bits(b));
        let c0 = (-(prod as f32)).to_bits();
        let c = (c0 as i64 + (r >> 59) as i64 - 16) as u32;
        if c & 0x7f80_0000 == 0 || c & 0x7f80_0000 == 0x7f80_0000 || prod == 0.0 {
            continue;
        }
        let exact = prod + f64::from(f32::from_bits(c));
        if exact.abs() >= f64::from(f32::MIN_POSITIVE) {
            continue; // not a tiny result: the rule is not used
        }
        n += 1;
        // product negative (b < 0), c positive or negative
        let ps = 0x8000_0000u32;
        let cs = c & 0x8000_0000;
        let rule = if ps == cs {
            cs
        } else {
            let (gt, eq) = product_vs(a, b, c);
            if eq {
                0
            } else if gt {
                ps
            } else {
                cs
            }
        };
        let want = if exact == 0.0 {
            zeros += 1;
            0
        } else if exact < 0.0 {
            0x8000_0000
        } else {
            0
        };
        assert_eq!(rule, want, "{a:#x} * {b:#x} + {c:#x} = {exact:e}");
    }
    eprintln!("fma sign rule: {n} tiny results checked, {zeros} exact cancellations");
    assert!(n > 10_000 && zeros > 100, "{n} {zeros}");
}

#[path = "support/spirv_cpu.rs"]
mod spirv_cpu;

/// The emitted instructions run on the CPU as well as in the optional Vulkan
/// tests. In particular legacy zero multiplication must never select MAD's
/// shorter non-legacy helper, and kept denormals must keep the software path.
#[test]
fn mad_mac_fma_and_legacy_edge_bits_without_gpu() {
    use opgpu_gcn::opcodes;
    use opgpu_gcn_spirv::rspirv::spirv::StorageClass;
    use spirv_cpu::{Cpu, Value};
    let triples = [
        [0x8000_0000, ONE, 0x8000_0000],
        [0, 0xbf80_0000, 0x8000_0000],
        [1, 0x7f7f_ffff, 0x8000_0001],
        [0x8080_0000, 0x3f00_0000, 1],
        [0x0080_0001, 0x3f7f_ffff, 0x8080_0000],
        [0x7f80_0000, 0, ONE],
        [0, 0xff80_0000, 0x8000_0000],
        [0, 0x7fa1_2345, ONE],
        [0x7fa1_2345, 0x7fc2_3456, 0xffa3_4567],
        [ONE, 0x7fa2_3456, 0x7fc3_4567],
        [ONE, ONE, 0xffa3_4567],
        [0x7f7f_ffff, 0x4000_0000, 0xff80_0000],
        [0x3f80_0400, 0x3f7f_f800, 0xbf80_0000], // two roundings vs FMA
    ];
    for name in [
        "v_mad_f32",
        "v_mac_f32",
        "v_mad_legacy_f32",
        "v_mac_legacy_f32",
        "v_fma_f32",
    ] {
        let op = opcodes::VOP3.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
        let code = [
            0xd000_000a | op << 17,
            256 | 257 << 9 | 258 << 18,
            0xbf81_0000,
        ];
        let p = Program::build(&code, Kind::Shader).unwrap();
        for mode in [0xc0, 0x10, 0x20, 0x30] {
            let mut wave = Wave {
                exec: u64::MAX,
                mode,
                ..Wave::default()
            };
            for lane in 0..LANES {
                let [a, b, c] = triples[lane % triples.len()];
                wave.vgpr[0][lane] = a;
                wave.vgpr[1][lane] = b;
                wave.vgpr[2][lane] = c;
                wave.vgpr[10][lane] = c; // MAC's accumulator
            }
            // FMA with retained denormals is explicitly outside the admitted profile.
            if name == "v_fma_f32" && mode != 0xc0 {
                continue;
            }
            let (expected, result) = support::run_interp(wave.clone(), Regions::default(), &p);
            result.unwrap();
            let words =
                compile_with(&p, &mut StateAbi::for_wave(&wave), &Options::default()).unwrap();
            support::spirv_val("mad_edge_cpu", &words).unwrap();
            let mut cpu = Cpu::new(&words);
            let (input, lds) = support::inputs(&wave);
            cpu.binding(0, &input);
            cpu.binding(1, &lds);
            let output = cpu.binding(2, &vec![0; OUT_REC as usize * LANES]);
            for lane in 0..triples.len() {
                cpu.storage(StorageClass::Input, Value::Int(lane as u64));
                cpu.run();
                let got = cpu.variables[&output]
                    .at(&[
                        0,
                        lane * OUT_REC as usize + slot(StateReg::Vgpr(10)) as usize,
                    ])
                    .int() as u32;
                assert_eq!(
                    got, expected.vgpr[10][lane],
                    "{name} MODE={mode:x} operands={:x?}",
                    triples[lane]
                );
            }
        }
    }
}
