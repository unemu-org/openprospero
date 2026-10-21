// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Buffer format conversions against `gcn::interp` (port 8d), on the GPU:
//!
//! * loads: every 8-bit code (7 readable number formats) and every 16-bit code (8), through
//!   `tbuffer_load_format_x`, 250 loads per lane and run;
//! * stores: a dense sweep of f32 inputs (every exponent with both signs and several
//!   mantissas, ±0, ±inf, NaNs, denormals, the edges of each format) through
//!   `tbuffer_store_format_x` into every writable 8- and 16-bit format.
//!
//! The recompiler converts on integers (research note 8d, "Formats"), so the results must
//! be bit for bit the interpreter's, whatever the host's float division and denormal
//! handling do.

mod support;

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{Memory, Wave, LANES};
use opgpu_gcn_spirv::compile_with;
use support::state_abi::StateAbi;
use support::Regions;

/// VGPRs each lane loads or stores per run (v1..=v250).
const K: usize = 250;
const BASE: u64 = 0x1_0000;

/// `tbuffer_{load,store}_format_x v[vdata], v0, s[4:7], 0 format:[dfmt, nfmt] offen
/// offset:offset` (MTBUF, guide 13.6).
fn mtbuf(store: bool, dfmt: u32, nfmt: u32, vdata: u32, offset: u32) -> [u32; 2] {
    let op = if store { 4 } else { 0 };
    [
        0xe800_0000 | nfmt << 23 | dfmt << 19 | op << 16 | 1 << 12 | offset,
        0x80 << 24 | 1 << 16 | vdata << 8,
    ]
}

fn program(store: bool, dfmt: u32, nfmt: u32, bytes: u32, k: usize) -> Program {
    let mut code = Vec::new();
    for j in 0..k as u32 {
        code.extend(mtbuf(store, dfmt, nfmt, j + 1, j * bytes));
    }
    code.push(0xbf81_0000);
    let p = Program::build(&code, Kind::Shader).unwrap();
    assert_eq!(
        p.insts[0].1.name(),
        if store {
            "tbuffer_store_format_x"
        } else {
            "tbuffer_load_format_x"
        }
    );
    p
}

/// The buffer V# at s[4:7]: base [`BASE`], stride 0, `records` bytes, bound (32 uint).
fn wave(records: u32) -> Wave {
    let mut w = Wave {
        exec: u64::MAX,
        ..Wave::default()
    };
    w.sgpr[4] = BASE as u32;
    w.sgpr[5] = 0;
    w.sgpr[6] = records;
    w.sgpr[7] = 4 << 15 | 4 << 12;
    w
}

/// Run `p` on both sides from `w` and `mem`; compare state and memory.
fn agree(vk: &support::vk::Vk, p: &Program, w: &Wave, mem: &Regions, what: &str) {
    let mut abi = StateAbi::for_wave(w);
    let words = compile_with(p, &mut abi, &support::options()).unwrap();
    support::spirv_val(what, &words).unwrap();
    let mut m = mem.clone();
    let (wf, r) = support::run_interp_mem(w.clone(), &mut m, p, &Default::default(), 100_000);
    let o = r.unwrap();
    let run = support::run_mem(vk, &words, w, mem).unwrap();
    assert!(!run.boundary, "{what}: lanes overlap");
    support::compare(
        &run.out,
        &abi.spread,
        &wf,
        &o,
        opgpu_gcn_spirv::NanMode::Gcn,
    )
    .and_then(|()| support::compare_memory(&run.mem, &m))
    .unwrap_or_else(|e| panic!("{what}: {e}"));
}

#[test]
fn every_8_and_16_bit_code_loads_as_the_interpreter() {
    let vk = support::gpu();
    let mut runs = 0;
    for (dfmt, bits) in [(1u32, 8u32), (2, 16)] {
        let codes = 1u64 << bits;
        let bytes = bits / 8;
        let mut mem = Regions::default();
        let size = codes * u64::from(bytes) + (64 * K as u64) * u64::from(bytes);
        mem.map(BASE, size);
        for c in 0..codes {
            let b = (c as u32).to_le_bytes();
            mem.write(BASE + c * u64::from(bytes), &b[..bytes as usize])
                .unwrap();
        }
        let per_run = (64 * K) as u64;
        for nfmt in 0..8u32 {
            if bits == 8 && nfmt == 7 {
                continue; // float is not readable at 8 bits: a named error
            }
            let p = program(false, dfmt, nfmt, bytes, K);
            for run in 0..codes.div_ceil(per_run) {
                let mut w = wave(u32::MAX);
                for l in 0..LANES {
                    w.vgpr[0][l] = ((run * per_run + (l * K) as u64) * u64::from(bytes)) as u32;
                }
                agree(
                    &vk,
                    &p,
                    &w,
                    &mem,
                    &format!("load dfmt {dfmt} nfmt {nfmt} run {run}"),
                );
                runs += 1;
            }
        }
    }
    eprintln!("{runs} load runs: every 8-bit code in 7 formats, every 16-bit code in 8");
}

/// The f32 inputs of the store sweep: every exponent, both signs, several mantissas, and
/// the specials and format edges.
fn sweep() -> Vec<u32> {
    let mut v = Vec::new();
    for e in 0..=255u32 {
        for s in [0, 1] {
            for m in [0, 1, 0x40_0000, 0x7f_ffff, 0x12_3457, 0x55_5555] {
                v.push(s << 31 | e << 23 | m);
            }
        }
    }
    for f in [
        0.0f32,
        -0.0,
        1.0,
        -1.0,
        0.5,
        -0.5,
        1.0 / 255.0,
        0.5 / 255.0,
        1.5 / 255.0,
        254.5 / 255.0,
        1.0 / 127.0,
        0.5 / 127.0,
        1.0 / 65535.0,
        0.5 / 65535.0,
        32767.5,
        65504.0,
        65520.0,
        6.0e-8,
        6.1e-5,
        2.0,
        255.5,
        256.0,
        -128.5,
    ] {
        v.push(f.to_bits());
    }
    v.extend([
        0x7f80_0000,
        0xff80_0000,
        0x7fc0_0000,
        0x7f80_0001,
        0xffc0_1234,
        0x0000_0001,
    ]);
    v
}

#[test]
fn a_dense_f32_sweep_stores_as_the_interpreter() {
    let vk = support::gpu();
    let xs = sweep();
    let k = xs.len().div_ceil(64);
    assert!(k <= K);
    let mut runs = 0;
    for (dfmt, bits, nfmts) in [
        (1u32, 8u32, [0u32, 1, 4, 5].as_slice()),
        (2, 16, &[0, 1, 4, 5, 7]),
    ] {
        let bytes = bits / 8;
        for &nfmt in nfmts {
            let p = program(true, dfmt, nfmt, bytes, k);
            let mut w = wave(u32::MAX);
            for l in 0..LANES {
                w.vgpr[0][l] = (l * k) as u32 * bytes;
                for j in 0..k {
                    w.vgpr[j + 1][l] = xs.get(l * k + j).copied().unwrap_or(0);
                }
            }
            let mut mem = Regions::default();
            mem.map(BASE, (64 * k) as u64 * u64::from(bytes) + 16);
            agree(&vk, &p, &w, &mem, &format!("store dfmt {dfmt} nfmt {nfmt}"));
            runs += 1;
        }
    }
    eprintln!("{runs} store runs of {} f32 values each", xs.len());
}

/// Review 8d round 2, T5: the conversions run for every format and are discarded for the
/// others (review A3), so no division may be by a value that is not provably at least 1.
/// For a 32-bit load and a load whose format is decided at run time (and may be invalid),
/// every `OpUDiv`, `OpUMod`, `OpSDiv`, `OpSMod` and `OpSRem` in the module has a divisor
/// built only from: a constant >= 1; `UMax(x, c)` with a constant c >= 1; `UMin` or a
/// `Select` of two such values; `UConvert` of one; `c << (x & k)` with constants c >= 1
/// and `c << k` within the width.
#[test]
fn every_divisor_is_at_least_one() {
    use std::collections::BTreeMap;

    use opgpu_gcn_spirv::rspirv::dr::{Instruction, Operand as O};
    use opgpu_gcn_spirv::rspirv::spirv::Op;
    const U_MIN: u32 = 38;
    const U_MAX: u32 = 41;
    // buffer_load_dword v1, v0, s[4:7], 0 offen; buffer_load_format_x v1, v0, s[4:7], 0
    // offen
    for code in [
        [0xe030_1000u32, 0x8001_0100, 0xbf81_0000],
        [0xe000_1000, 0x8001_0100, 0xbf81_0000],
    ] {
        let p = Program::build(&code, Kind::Shader).unwrap();
        let words =
            compile_with(&p, &mut StateAbi::for_wave(&wave(64)), &support::options()).unwrap();
        let m = opgpu_gcn_spirv::rspirv::dr::load_words(&words).unwrap();
        let mut def: BTreeMap<u32, Instruction> = BTreeMap::new();
        for i in m.types_global_values.iter().chain(
            m.functions
                .iter()
                .flat_map(|f| f.blocks.iter().flat_map(|b| &b.instructions)),
        ) {
            if let Some(r) = i.result_id {
                def.insert(r, i.clone());
            }
        }
        let konst = |id: u32| -> Option<u64> {
            let i = def.get(&id)?;
            match (i.class.opcode, &i.operands[..]) {
                (Op::Constant, [O::LiteralBit32(v)]) => Some(u64::from(*v)),
                (Op::Constant, [O::LiteralBit64(v)]) => Some(*v),
                _ => None,
            }
        };
        fn id(o: &O) -> u32 {
            match o {
                O::IdRef(x) => *x,
                o => panic!("{o:?}"),
            }
        }
        fn at_least_one(
            x: u32,
            def: &BTreeMap<u32, Instruction>,
            konst: &dyn Fn(u32) -> Option<u64>,
        ) -> bool {
            if let Some(v) = konst(x) {
                return v >= 1;
            }
            let Some(i) = def.get(&x) else { return false };
            let ops = &i.operands;
            match i.class.opcode {
                Op::ExtInst => {
                    let O::LiteralExtInstInteger(k) = ops[1] else {
                        return false;
                    };
                    let (a, b) = (id(&ops[2]), id(&ops[3]));
                    match k {
                        U_MAX => {
                            konst(a).is_some_and(|v| v >= 1) || konst(b).is_some_and(|v| v >= 1)
                        }
                        U_MIN => at_least_one(a, def, konst) && at_least_one(b, def, konst),
                        _ => false,
                    }
                }
                Op::Select => {
                    at_least_one(id(&ops[1]), def, konst) && at_least_one(id(&ops[2]), def, konst)
                }
                Op::UConvert => at_least_one(id(&ops[0]), def, konst),
                Op::ShiftLeftLogical => {
                    let Some(c) = konst(id(&ops[0])) else {
                        return false;
                    };
                    let Some(sh) = def.get(&id(&ops[1])) else {
                        return false;
                    };
                    if sh.class.opcode != Op::BitwiseAnd {
                        return false;
                    }
                    let k = konst(id(&sh.operands[1])).or_else(|| konst(id(&sh.operands[0])));
                    k.is_some_and(|k| c >= 1 && k < 32 && (c << k) < 1 << 32)
                }
                _ => false,
            }
        }
        let mut n = 0;
        for i in def.values() {
            if matches!(
                i.class.opcode,
                Op::UDiv | Op::UMod | Op::SDiv | Op::SMod | Op::SRem
            ) {
                let d = id(&i.operands[1]);
                assert!(
                    at_least_one(d, &def, &konst),
                    "{code:08x?}: divisor of {i:?} not provably >= 1: {:?}",
                    def.get(&d)
                );
                n += 1;
            }
        }
        assert!(n >= 4, "{code:08x?}: {n} divisions");
        eprintln!("{code:08x?}: {n} divisions, every divisor >= 1");
    }
}
