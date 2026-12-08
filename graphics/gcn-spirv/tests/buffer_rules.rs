// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Port 8d: the named errors, hostile addresses and descriptors, the model boundary R-M5
//! and memory under per-lane control flow (research note `port-gcn-spirv-8d.md`).
//! Programs assembled by llvm-mc (gfx701); the buffer V# is at s[4:7].

mod support;

use std::collections::BTreeMap;

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{Memory, Wave, LANES};
use opgpu_gcn_spirv::abi::Fault;
use opgpu_gcn_spirv::{compile_with, CompileError};
use support::state_abi::{StateAbi, FAULTS, OUT_REC};
use support::Regions;

const LD: &[u32] = &[0xe030_1000, 0x8001_0100, 0xbf81_0000]; // buffer_load_dword v1, v0 offen
const ST: &[u32] = &[0xe070_1000, 0x8001_0100, 0xbf81_0000]; // buffer_store_dword v1, v0 offen
const USHORT: &[u32] = &[0xe028_1000, 0x8001_0100, 0xbf81_0000]; // buffer_load_ushort
const SHORT_ST: &[u32] = &[0xe068_1000, 0x8001_0100, 0xbf81_0000]; // buffer_store_short
const SBUF4: &[u32] = &[0xc284_0500, 0xbf81_0000]; // s_buffer_load_dwordx4 s[8:11], s[4:7], 0
const SLOAD: &[u32] = &[0xc001_0100, 0xbf81_0000]; // s_load_dword s2, s[0:1], 0

fn refused(code: &[u32]) -> &'static str {
    let p = Program::build(code, Kind::Shader).unwrap();
    match compile_with(&p, &mut StateAbi::default(), &support::options()) {
        Err(CompileError::Unsupported { why, .. }) => why,
        Err(CompileError::Unimplemented { what, .. }) => what,
        r => panic!("{:?}", r.map(|w| w.len())),
    }
}

#[test]
fn named_errors() {
    let rm1 = "a load after a vector store in the same program (the lanes of a wave are not \
               ordered; port 8d, rule R-M1)";
    for (n, code, why) in [
        (
            "addr64",
            &[0xe030_8000u32, 0x8001_0100, 0xbf81_0000][..],
            "ADDR64 buffer addressing",
        ),
        (
            "lds",
            &[0xe031_1000, 0x8001_0100, 0xbf81_0000],
            "buffer load to LDS",
        ),
        ("tfe", &[0xe030_1000, 0x8081_0100, 0xbf81_0000], "TFE"),
        (
            "atomic",
            &[0xe0c8_1000, 0x8001_0100, 0xbf81_0000],
            "buffer atomics (not in port 8d, rule R-M4)",
        ),
        (
            "s_memtime",
            &[0xc781_0000, 0xbf81_0000],
            "s_memtime (the host ABI has no clock)",
        ),
        (
            "R-M1 vector",
            &[
                0xe070_1000,
                0x8001_0100,
                0xe030_1000,
                0x8001_0200,
                0xbf81_0000,
            ],
            rm1,
        ),
        (
            "R-M1 scalar",
            &[0xe070_1000, 0x8001_0100, 0xc201_0500, 0xbf81_0000],
            rm1,
        ),
        (
            "R-M1 loop",
            &[
                0xbe89_0380,
                0xe030_1000,
                0x8001_0200,
                0xe070_1000,
                0x8001_0200,
                0x8009_8109,
                0xbf0a_8209,
                0xbf85_fff9,
                0xbf81_0000,
            ],
            rm1,
        ),
        (
            "packed dfmt",
            &[0xe830_1000, 0x8001_0100, 0xbf81_0000],
            "packed or invalid data format",
        ),
        (
            "uscaled store",
            &[0xe90c_1000, 0x8001_0100, 0xbf81_0000],
            "number format not writable",
        ),
        (
            "float 8-bit load",
            &[0xeb88_1000, 0x8001_0100, 0xbf81_0000],
            "number format not readable",
        ),
        (
            "x4 to VCC",
            &[0xc0b5_0100, 0xbf81_0000],
            "SMRD wide load to a special register",
        ),
    ] {
        assert_eq!(refused(code), why, "{n}");
    }
}

#[test]
fn repeated_dword_loads_share_complete_guarded_component_operation() {
    use opgpu_gcn_spirv::rspirv::{
        dr::{load_words, Operand},
        spirv::Op,
    };
    let code: Vec<_> = LD[..2]
        .iter()
        .copied()
        .cycle()
        .take(6)
        .chain([0xbf81_0000])
        .collect();
    let p = Program::build(&code, Kind::Shader).unwrap();
    let words = compile_with(&p, &mut StateAbi::default(), &support::options()).unwrap();
    support::spirv_val("shared_buffer_components", &words).unwrap();
    let module = load_words(&words).unwrap();
    let names: Vec<_> = module
        .debug_names
        .iter()
        .filter_map(|i| match i.operands.as_slice() {
            [Operand::IdRef(id), Operand::LiteralString(name)]
                if name.starts_with("buffer_components_") =>
            {
                Some(*id)
            }
            _ => None,
        })
        .collect();
    assert_eq!(names.len(), 1);
    let calls = module
        .functions
        .iter()
        .flat_map(|f| &f.blocks)
        .flat_map(|b| &b.instructions)
        .filter(|i| {
            i.class.opcode == Op::FunctionCall
                && i.operands.first() == Some(&Operand::IdRef(names[0]))
        })
        .count();
    assert_eq!(calls, 1, "the fetch table must have one fallback call site");
    let table_headers = module
        .debug_names
        .iter()
        .filter(|i| {
            matches!(i.operands.as_slice(),
        [_, Operand::LiteralString(name)] if name == "buffer_fetch_table")
        })
        .count();
    assert_eq!(
        table_headers, 1,
        "three reads must share one fetch-table loop"
    );
}

/// The V# at s[4:7]: `base`, stride 0, `records` bytes, 32-bit uint.
fn wave(base: u64, records: u32, exec: u64) -> Wave {
    let mut w = Wave {
        exec,
        ..Wave::default()
    };
    w.sgpr[4] = base as u32;
    w.sgpr[5] = (base >> 32) as u32 & 0xffff;
    w.sgpr[6] = records;
    w.sgpr[7] = 4 << 15 | 4 << 12;
    for l in 0..LANES {
        w.vgpr[0][l] = 4 * l as u32;
        w.vgpr[1][l] = 0x100 + l as u32;
    }
    w
}

/// A run on both sides: the module's run, the interpreter's result, its final wave and
/// memory, and the module's spread registers.
struct Both {
    run: support::MemRun,
    r: Result<opgpu_gcn::interp::Outcome, opgpu_gcn::interp::InterpError>,
    wf: Wave,
    m: Regions,
    spread: Vec<(opgpu_gcn_spirv::StateReg, opgpu_gcn_spirv::Spread)>,
}

/// Run `code` on both sides.
fn both(vk: &support::vk::Vk, code: &[u32], w: &Wave, mem: &Regions, ro: &[u64]) -> Both {
    let p = Program::build(code, Kind::Shader).unwrap();
    let mut abi = StateAbi::for_wave(w);
    let words = compile_with(&p, &mut abi, &support::options()).unwrap();
    support::spirv_val("buffer_rules", &words).unwrap();
    let mut m = mem.clone();
    let (wf, r) = support::run_interp_mem(w.clone(), &mut m, &p, &BTreeMap::new(), 1000);
    let run = support::run_mem_ro(vk, &words, w, mem, ro).unwrap();
    Both {
        run,
        r,
        wf,
        m,
        spread: abi.spread,
    }
}

fn agree(vk: &support::vk::Vk, code: &[u32], w: &Wave, mem: &Regions) {
    let Both {
        run,
        r,
        wf,
        m,
        spread,
    } = both(vk, code, w, mem, &[]);
    assert!(!run.boundary);
    match r {
        Ok(o) => support::compare(&run.out, &spread, &wf, &o, support::nan_mode())
            .and_then(|()| support::compare_memory(&run.mem, &m))
            .unwrap(),
        Err(e) => {
            let p = Program::build(code, Kind::Shader).unwrap();
            support::check_faults(&run.out, &p, w, mem)
                .unwrap_or_else(|f| panic!("interpreter {e:?}: {f}"));
        }
    }
}

fn faults(run: &support::MemRun) -> Vec<u32> {
    (0..LANES)
        .map(|l| run.out[l * OUT_REC as usize + FAULTS as usize])
        .collect()
}

#[test]
#[ignore = "requires headless Vulkan; Liverpool padding in user and dynamically loaded V#, scalar/vector/typed paths and final VA overflow"]
fn setup_liverpool_buffer_bases_gpu_match_known_addresses() {
    let vk = support::gpu();
    const BASE: u64 = 0x2a_0001_0000;
    const DESC: u64 = 0x3_0000;
    let mut mem = Regions::default();
    mem.map(0, support::PAGE);
    mem.map(BASE, support::PAGE);
    mem.map(DESC, support::PAGE);
    for offset in (0..256u32).step_by(4) {
        mem.write(
            BASE + u64::from(offset),
            &(0x1234_0000 | offset).to_le_bytes(),
        )
        .unwrap();
    }
    for padding in [0, 1, 0x70, 0xa5, 0xff] {
        for (code, scalar) in [
            (LD, false),
            (&[0xea20_1000, 0x8001_0100, 0xbf81_0000][..], false),
            (SBUF4, true),
        ] {
            for dynamic in [false, true] {
                let mut w = wave(BASE, 256, u64::MAX);
                w.sgpr[5] |= padding << 8;
                w.sgpr[0] = DESC as u32;
                w.sgpr[1] = 0;
                for k in 0..4 {
                    mem.write(DESC + k * 4, &w.sgpr[4 + k as usize].to_le_bytes())
                        .unwrap();
                }
                let code = if dynamic {
                    // s_load_dwordx4 s[4:7],s[0:1],0; wait; buffer access.
                    [vec![0xc082_0100, 0xbf8c_007f], code.to_vec()].concat()
                } else {
                    code.to_vec()
                };
                let b = both(&vk, &code, &w, &mem, &[]);
                assert!(!b.run.boundary);
                assert!(
                    b.r.is_ok(),
                    "padding={padding:#x} dynamic={dynamic}: {:?}",
                    b.r
                );
                assert!(faults(&b.run).iter().all(|&f| f == 0));
                support::compare(
                    &b.run.out,
                    &b.spread,
                    &b.wf,
                    &b.r.unwrap(),
                    support::nan_mode(),
                )
                .unwrap();
                assert_eq!(
                    if scalar {
                        b.wf.sgpr[8]
                    } else {
                        b.wf.vgpr[1][0]
                    },
                    0x1234_0000
                );
            }
        }
    }
    // Base decoding is not final-address folding: this access crosses 2^40.
    let mut w = wave((1 << 40) - 4, 256, u64::MAX);
    w.vgpr[0].fill(4);
    let b = both(&vk, LD, &w, &mem, &[]);
    assert!(matches!(b.r, Err(opgpu_gcn::interp::InterpError::Memory { va, .. }) if va == 1 << 40));
    assert!(faults(&b.run).iter().all(|&f| f == Fault::Memory.bit()));
}

#[test]
fn hostile_addresses_and_descriptors() {
    let vk = support::gpu();
    let mut mem = Regions::default();
    mem.map(0x1_0000, 2 * support::PAGE);
    for a in (0x1_0000..0x1_0000 + 2 * support::PAGE).step_by(4) {
        mem.write(a, &((a as u32) ^ 0x5a5a_0000).to_le_bytes())
            .unwrap();
    }
    let half = 0x0000_ffff_0000_ffff;
    // In range, mapped: agrees; past num_records: zeros without an access.
    agree(&vk, LD, &wave(0x1_0000, 1 << 20, half), &mem);
    agree(&vk, LD, &wave(0x1_0000, 100, half), &mem);
    // Liverpool ignores V# bits 47:40. This descriptor decodes to unmapped VA 0;
    // it must still fault. Final address overflow is checked separately below.
    agree(&vk, LD, &wave(0x0100_0000_0000, 1 << 20, half), &mem);
    agree(&vk, LD, &wave(0x8_0000, 1 << 20, half), &mem);
    // A 16-bit value across words and across the two mapped pages, then into an unmapped
    // one; the same for a store.
    let w = wave(0x1_0000, 1 << 20, half);
    let mut w_ld = w.clone();
    for l in 0..LANES {
        w_ld.vgpr[0][l] = [0x3fff, 0x7fff, 0x103, 0x2][l % 4];
    }
    agree(&vk, USHORT, &w_ld, &mem);
    // Lane 0 across the pages, the others across a word each (disjoint bytes).
    let mut w_st = w.clone();
    for l in 0..LANES {
        w_st.vgpr[0][l] = if l == 0 { 0x3fff } else { 0x103 + 4 * l as u32 };
    }
    agree(&vk, SHORT_ST, &w_st, &mem);
    // s_buffer_load_dwordx4 with only two dwords in range: the other two SGPRs return
    // zero; s_load of an unmapped address: every invocation faults.
    agree(&vk, SBUF4, &wave(0x1_0000, 8, u64::MAX), &mem);
    let mut w = wave(0x1_0000, 8, half);
    w.sgpr[0] = 0x9_0000;
    agree(&vk, SLOAD, &w, &mem);
    // A V# whose TYPE is not a buffer, and a packed format at run time: per lane in EXEC.
    let mut w = wave(0x1_0000, 1 << 20, half);
    w.sgpr[7] |= 1 << 30;
    agree(&vk, LD, &w, &mem);
    let fmt_ld: &[u32] = &[0xe000_1000, 0x8001_0100, 0xbf81_0000]; // buffer_load_format_x
    let fmt_st: &[u32] = &[0xe010_1000, 0x8001_0100, 0xbf81_0000]; // buffer_store_format_x
    for (dfmt, nfmt) in [(6u32, 0u32), (15, 0), (1, 7), (2, 2)] {
        let mut w = wave(0x1_0000, 1 << 20, half);
        w.sgpr[7] = dfmt << 15 | nfmt << 12 | 4 | 5 << 3 | 6 << 6 | 7 << 9;
        agree(&vk, fmt_ld, &w, &mem);
        agree(&vk, fmt_st, &w, &mem);
    }
    // An unbound V# (all zeros): zeros, nothing stored.
    let mut w = wave(0, 0, half);
    w.sgpr[7] = 0;
    agree(&vk, LD, &w, &mem);
    agree(&vk, ST, &w, &mem);
    // A store to a page the table maps read-only: Fault::Memory in the lanes in EXEC (the
    // interpreter's test memory has no permissions: checked here directly).
    let run = both(&vk, ST, &wave(0x1_0000, 1 << 20, half), &mem, &[0x1_0000]).run;
    for (l, f) in faults(&run).into_iter().enumerate() {
        let want = if half >> l & 1 == 1 {
            Fault::Memory.bit()
        } else {
            0
        };
        assert_eq!(f, want, "lane {l}");
    }
}

/// R-M5: two lanes writing one byte are reported as the model boundary, not compared.
#[test]
fn two_lanes_writing_one_byte_is_the_model_boundary() {
    let vk = support::gpu();
    let mut mem = Regions::default();
    mem.map(0x1_0000, support::PAGE);
    let mut w = wave(0x1_0000, 1 << 20, u64::MAX);
    let run = both(&vk, ST, &w, &mem, &[]).run;
    assert!(!run.boundary, "disjoint lanes");
    for l in 0..LANES {
        w.vgpr[0][l] = 4 * (l as u32 / 2);
    }
    let run = both(&vk, ST, &w, &mem, &[]).run;
    assert!(run.boundary, "lanes 2k and 2k+1 write one dword");
    // Different bytes of one word are no boundary.
    for l in 0..LANES {
        w.vgpr[0][l] = 2 * l as u32;
    }
    let run = both(&vk, SHORT_ST, &w, &mem, &[]).run;
    assert!(!run.boundary, "16-bit stores to the halves of words");
    agree(&vk, SHORT_ST, &w, &mem);
}

/// Memory under per-lane control flow (port 8c, INV): a store in an EXEC arm happens in the
/// lanes in EXEC only; a scalar load in the arm is tagged, and VALU reading it after the
/// arm is a named error.
#[test]
fn memory_under_per_lane_control_flow() {
    let vk = support::gpu();
    let mut mem = Regions::default();
    mem.map(0x1_0000, support::PAGE);
    let mut w = wave(0x1_0000, 1 << 20, u64::MAX);
    for l in 0..LANES {
        w.vgpr[2][l] = (l as f32).to_bits();
        w.vgpr[3][l] = 20.0f32.to_bits();
    }
    agree(
        &vk,
        &[
            0x7c02_0702,
            0xbe90_246a,
            0xbf88_0002,
            0xe070_1000,
            0x8001_0100,
            0x88fe_107e,
            0xbf81_0000,
        ],
        &w,
        &mem,
    );
    assert_eq!(
        refused(&[
            0x7c02_0702,
            0xbe90_246a,
            0xbf88_0001,
            0xc201_0500,
            0x88fe_107e,
            0x7e0a_0202,
            0xbf81_0000
        ]),
        "a scalar value written under per-lane control flow is read by a vector instruction \
         outside that region (H-pas, not proven)"
    );
}

// Review round 1 of port 8d (research note, "Coordinator review, round 1").

/// A delay of `n` VALU pairs in an EXEC arm of lanes 0-31 (`v_mul_f32 v5, v5, v5;
/// v_add_f32 v5, 1.0, v5`): the host runs those lanes' invocations later than lanes 32-63.
fn with_delay(prefix: &[u32], n: usize, suffix: &[u32]) -> Vec<u32> {
    let mut v = prefix.to_vec();
    for _ in 0..n {
        v.extend([0x100a_0b05, 0x060a_0af2]);
    }
    v.extend(suffix);
    v
}

/// A1: `v2 = 4 * lane ^ 0x80`; an EXEC arm of lanes 0-31 with 200 pairs of delay; then
/// `buffer_load_dword v3, v2` and `buffer_store_dword v1, v0` (each lane its own word):
/// lane l reads the word lane l ^ 32 writes.
fn war_vector() -> Vec<u32> {
    with_delay(
        &[
            0x3a04_00ff,
            0x80,
            0x7d88_00ff,
            0x80,
            0xbe8a_246a,
            0xbf88_0190,
        ],
        200,
        &[
            0x88fe_0a7e,
            0xe030_1000,
            0x8001_0302,
            0xbf8c_0f70,
            0xe070_1000,
            0x8001_0100,
            0xbf81_0000,
        ],
    )
}

/// A1: the same arm, then `s_buffer_load_dword s12, s[4:7], 40; v_mov_b32 v4, s12;
/// buffer_store_dword v1, v0`: every invocation loads the word lane 40 stores.
fn war_scalar() -> Vec<u32> {
    with_delay(
        &[0x7d88_00ff, 0x80, 0xbe8a_246a, 0xbf88_0190],
        200,
        &[
            0x88fe_0a7e,
            0xc206_0528,
            0xbf8c_007f,
            0x7e08_020c,
            0xe070_1000,
            0x8001_0100,
            0xbf81_0000,
        ],
    )
}

fn base_mem() -> Regions {
    let mut mem = Regions::default();
    mem.map(0x1_0000, 2 * support::PAGE);
    for a in (0x1_0000..0x1_0000 + 2 * support::PAGE).step_by(4) {
        mem.write(a, &((a as u32) ^ 0x5a5a_0000).to_le_bytes())
            .unwrap();
    }
    mem
}

/// A1 (a): a vector load of a byte another lane stores later is the model boundary R-M6;
/// (b) the scalar load keeps the wave's value in every invocation (a barrier after it,
/// compute with one wave per workgroup).
#[test]
fn store_after_load_across_lanes() {
    let vk = support::gpu();
    let mem = base_mem();
    let w = wave(0x1_0000, 1 << 20, u64::MAX);
    let run = both(&vk, &war_vector(), &w, &mem, &[]).run;
    assert!(
        run.boundary,
        "R-M6: lane l ^ 32 stores the word lane l loaded"
    );
    agree(&vk, &war_scalar(), &w, &mem);
}

/// A2: a store in a uniform loop (a retry of the translation) and in a per-lane loop run.
#[test]
fn stores_in_loops_run() {
    let vk = support::gpu();
    let mut mem = Regions::default();
    mem.map(0x1_0000, support::PAGE);
    let mut w = wave(0x1_0000, 1 << 20, u64::MAX);
    // s9 = 0; L: buffer_store_dword v1, v0; v0 += 0x100; s9 += 1; s_cmp_lt_u32 s9, 3;
    // s_cbranch_scc1 L
    agree(
        &vk,
        &[
            0xbe89_0380,
            0xe070_1000,
            0x8001_0100,
            0x4a00_00ff,
            0x100,
            0x8009_8109,
            0xbf0a_8309,
            0xbf85_fff9,
            0xbf81_0000,
        ],
        &w,
        &mem,
    );
    // The same with each lane leaving after v7 = lane % 4 + 1 iterations (v_cmpx).
    for l in 0..LANES {
        w.vgpr[6][l] = 0;
        w.vgpr[7][l] = (l % 4) as u32 + 1;
    }
    agree(
        &vk,
        &[
            0xbe90_047e,
            0xe070_1000,
            0x8001_0100,
            0x4a00_00ff,
            0x100,
            0x4a0c_0c81,
            0x7da2_0f06,
            0xbf89_fff9,
            0xbefe_0410,
            0xbf81_0000,
        ],
        &w,
        &mem,
    );
}

/// A4: a 16-bit store at the last byte of a page whose next page is unmapped or read-only
/// changes no byte (the interpreter writes all or nothing) and faults.
#[test]
fn a_store_across_pages_is_all_or_nothing() {
    let vk = support::gpu();
    let st16 = &[0xe068_1000, 0x8001_0100, 0xbf81_0000]; // buffer_store_short v1, v0
    let mut w = wave(0x1_0000, 1 << 20, 1);
    w.vgpr[0][0] = 0x3fff;
    w.vgpr[1][0] = 0xabcd;
    for (pages, ro) in [(1u64, &[][..]), (2, &[0x1_4000u64][..])] {
        let mut mem = Regions::default();
        mem.map(0x1_0000, pages * support::PAGE);
        let run = both(&vk, st16, &w, &mem, ro).run;
        assert_eq!(faults(&run)[0], Fault::Memory.bit(), "pages {pages}");
        support::compare_memory(&run.mem, &mem).unwrap();
    }
}

/// A5: level-1 entries with bits in their low 3 bits: the walk masks them.
#[test]
fn level_1_entries_are_masked() {
    let vk = support::gpu();
    let mem = base_mem();
    let w = wave(0x1_0000, 1 << 20, u64::MAX);
    let p = Program::build(LD, Kind::Shader).unwrap();
    let mut abi = StateAbi::for_wave(&w);
    let words = compile_with(&p, &mut abi, &support::options()).unwrap();
    let mut m = mem.clone();
    let (wf, r) = support::run_interp_mem(w.clone(), &mut m, &p, &BTreeMap::new(), 100);
    let run = support::run_mem_with(&vk, &words, &w, &mem, &[], 5).unwrap();
    support::compare(&run.out, &abi.spread, &wf, &r.unwrap(), support::nan_mode()).unwrap();
}

/// A6: `s_load_dword s2, s[0:1], 0x8000` (dword offset: + 0x20000) from base
/// 0xffffffff_ffff0000 wraps past 2^64 to 0x10000: a memory fault on both sides, not a
/// read of page 0x10000.
#[test]
fn smrd_address_overflow_faults() {
    let vk = support::gpu();
    let mem = base_mem();
    let mut w = wave(0x1_0000, 1 << 20, u64::MAX);
    w.sgpr[0] = 0xffff_0000;
    w.sgpr[1] = 0xffff_ffff;
    let code = &[0xc001_00ff, 0x8000, 0xbf81_0000];
    let b = both(&vk, code, &w, &mem, &[]);
    assert!(
        matches!(b.r, Err(opgpu_gcn::interp::InterpError::Memory { .. })),
        "interpreter: {:?}",
        b.r
    );
    assert!(faults(&b.run).iter().all(|&f| f == Fault::Memory.bit()));
}

/// Rule R-M7: a scalar load in a program with a vector store needs the barrier over the
/// wave: refused in a stage without one (vertex, pixel), after an instruction that may stop
/// some lanes, and under per-lane control flow.
#[test]
fn scalar_load_before_a_store_rules() {
    let p = Program::build(&war_scalar(), Kind::Shader).unwrap();
    let mut abi = StateAbi::default();
    abi.wave_barrier = false;
    match compile_with(&p, &mut abi, &support::options()) {
        Err(CompileError::Unsupported { why, .. }) => assert_eq!(
            why,
            "no barrier over the wave in this stage (a scalar load before a vector store, \
             port 8d rule R-M7)"
        ),
        r => panic!("{:?}", r.map(|w| w.len())),
    }
    // buffer_load_dword v3, v2; s_buffer_load_dword s12, s[4:7], 40;
    // buffer_store_dword v1, v0
    assert_eq!(
        refused(&[
            0xe030_1000,
            0x8001_0302,
            0xc206_0528,
            0xe070_1000,
            0x8001_0100,
            0xbf81_0000
        ]),
        "a scalar load after an instruction that may stop some lanes, in a program with a \
         vector store (the barrier would not be met by every invocation; port 8d, rule R-M7)"
    );
    // In an EXEC arm, then the store.
    assert_eq!(
        refused(&[
            0x7c02_0702,
            0xbe90_246a,
            0xbf88_0001,
            0xc206_0528,
            0x88fe_107e,
            0xe070_1000,
            0x8001_0100,
            0xbf81_0000
        ]),
        "a scalar load under per-lane control flow in a program with a vector store (port \
         8d, rule R-M7)"
    );
}

// Review round 2 of port 8d (research note, "Coordinator review, round 2").

/// `s_mov_b32 s42, 0; L1: s_cmp_eq_u32 s21, 1; s_cbranch_scc1 U2; v_add_i32 v4, vcc, 1, v4;
/// U2: <x>; s_add_u32 s42, s42, 1; s_cmp_lt_u32 s42, 2; s_cbranch_scc1 L1; s_endpgm`: `x`
/// stands in the loop's latch block (the GCN continue block).
fn latch(x: &[u32]) -> Vec<u32> {
    let mut v = vec![0xbeaa_0380, 0xbf06_8115, 0xbf85_0001, 0x4a08_0881];
    v.extend(x);
    let back = -(6 + x.len() as i32) as i16 as u16;
    v.extend([
        0x802a_812a,
        0xbf0a_822a,
        0xbf85_0000 | u32::from(back),
        0xbf81_0000,
    ]);
    v
}

/// B1: a fault-capable instruction in a loop's latch block: before the fix its fault
/// return sat in the SPIR-V continue construct and spirv-val refused the module
/// (`both` validates it); now every case validates and agrees.
#[test]
fn fault_capable_instructions_in_a_latch() {
    let vk = support::gpu();
    let mem = base_mem();
    let mut w = wave(0x1_0000, 1 << 20, u64::MAX);
    w.sgpr[0] = 0x1_0000;
    for l in 0..LANES {
        w.vgpr[6][l] = 4 * l as u32;
        w.vgpr[5][l] = 1.5f32.to_bits();
    }
    let cases: [(&str, &[u32]); 6] = [
        ("s_buffer_load_dword", &[0xc206_0527, 0xbf8c_007f]),
        ("s_load_dword", &[0xc006_0500, 0xbf8c_007f]),
        (
            "buffer_load_dword",
            &[0xe030_1000, 0x8001_0306, 0xbf8c_0f70],
        ),
        ("buffer_store_dword", &[0xe070_1000, 0x8001_0400]),
        ("v_div_scale_f32", &[0xd2da_6a08, 0x0416_0b05]),
        ("v_div_fmas_f32", &[0xd2de_0008, 0x0416_0b05]),
    ];
    for (n, x) in cases {
        for s21 in [0, 1] {
            eprintln!("{n} in a latch, s21 = {s21}");
            w.sgpr[21] = s21;
            agree(&vk, &latch(x), &w, &mem);
        }
    }
    // A one-block loop: `L1: v_div_scale_f32 v8, vcc, v5, v5, v5; s_add_u32 s42, s42, 1;
    // s_cmp_lt_u32 s42, 2; s_cbranch_scc1 L1`.
    let one = [
        0xbeaa_0380,
        0xd2da_6a08,
        0x0416_0b05,
        0x802a_812a,
        0xbf0a_822a,
        0xbf85_fffb,
        0xbf81_0000,
    ];
    agree(&vk, &one, &w, &mem);
}

/// B2: `s_barrier` under the conditions of rule R-M7: refused in an EXEC arm, after an
/// instruction that may stop some lanes (`v_div_scale_f32`, `v_div_fmas_f32`), and in a
/// stage without a barrier; translated at level 0 (before the fix it was translated in
/// every case).
#[test]
fn s_barrier_rules() {
    const BAR: u32 = 0xbf8a_0000;
    assert_eq!(
        refused(&[
            0x7c02_0702,
            0xbe90_246a,
            0xbf88_0001,
            BAR,
            0x88fe_107e,
            0xbf81_0000
        ]),
        "s_barrier under per-lane control flow (the host barrier would not be met by every \
         invocation; port 8d, rule R-M7)"
    );
    for div in [[0xd2da_6a08, 0x0416_0b05], [0xd2de_0008, 0x0416_0b05]] {
        assert_eq!(
            refused(&[div[0], div[1], BAR, 0xbf81_0000]),
            "s_barrier after an instruction that may stop some lanes (the host barrier would \
             not be met by every invocation; port 8d, rule R-M7)"
        );
    }
    let p = Program::build(&[BAR, 0xbf81_0000], Kind::Shader).unwrap();
    let mut abi = StateAbi::default();
    abi.wave_barrier = false;
    match compile_with(&p, &mut abi, &support::options()) {
        Err(CompileError::Unsupported { why, .. }) => {
            assert_eq!(
                why,
                "s_barrier in a stage without a barrier (vertex, pixel)"
            )
        }
        r => panic!("{:?}", r.map(|w| w.len())),
    }
    let vk = support::gpu();
    agree(
        &vk,
        &[0x7e04_0280, BAR, 0x7e04_0281, 0xbf81_0000],
        &wave(0x1_0000, 1 << 20, u64::MAX),
        &base_mem(),
    );
}

/// T3: rule R-M7 refuses a scalar load after `v_div_scale_f32` and after `v_div_fmas_f32`
/// (each may stop some lanes) in a program with a vector store.
#[test]
fn scalar_load_after_a_division_step_is_refused() {
    for div in [[0xd2da_6a08u32, 0x0416_0b05], [0xd2de_0008, 0x0416_0b05]] {
        assert_eq!(
            refused(&[
                div[0],
                div[1],
                0xc206_0528,
                0xe070_1000,
                0x8001_0100,
                0xbf81_0000
            ]),
            "a scalar load after an instruction that may stop some lanes, in a program with a \
             vector store (the barrier would not be met by every invocation; port 8d, rule \
             R-M7)"
        );
    }
}

/// B5: `s_buffer_load_dwordx2 vcc` / `exec`, `s_buffer_load_dword vcc_hi, s[4:7], 1` and
/// `s_buffer_load_dword m0` with num_records 4 and 0: dwords out of range return
/// zero without memory accesses, whatever SDST is, on both sides.
#[test]
fn scalar_buffer_loads_zero_out_of_range_dwords() {
    let vk = support::gpu();
    let mem = base_mem();
    for records in [0, 4, 8] {
        let mut w = wave(0x1_0000, records, u64::MAX);
        w.vcc = 0xcccc_cccc_dddd_dddd;
        w.m0 = 0xaaaa_aaaa;
        for code in [
            &[0xc275_0500, 0xbf81_0000][..],
            &[0xc27f_0500, 0xbf81_0000],
            &[0xc235_8501, 0xbf81_0000],
            &[0xc23e_0500, 0xbf81_0000],
        ] {
            eprintln!("records {records}: {code:08x?}");
            agree(&vk, code, &w, &mem);
        }
    }
}

/// T2 (Q4/Q5): a V# with base, records and every other field nonzero but data format 0
/// (INVALID) is unbound: `buffer_load_dword` and `tbuffer_load_format_x` (format 32 uint)
/// return 0, `buffer_store_dword` and `tbuffer_store_format_x` store nothing, on both sides.
#[test]
fn data_format_zero_is_unbound() {
    let vk = support::gpu();
    let mem = base_mem();
    let mut w = wave(0x1_0000, 1 << 20, u64::MAX);
    w.sgpr[5] |= 4 << 16;
    w.sgpr[7] = 4 << 12 | 4 | 5 << 3 | 6 << 6 | 7 << 9 | 1 << 19 | 1 << 21;
    for l in 0..LANES {
        w.vgpr[1][l] = 0x7777_0000 + l as u32;
    }
    let loads: [&[u32]; 2] = [
        &[0xe030_1000, 0x8001_0100, 0xbf81_0000],
        &[0xea20_1000, 0x8001_0100, 0xbf81_0000],
    ];
    for code in loads {
        let b = both(&vk, code, &w, &mem, &[]);
        let o = b.r.as_ref().expect("the interpreter loads zeros");
        let _ = o;
        for l in 0..LANES {
            assert_eq!(b.wf.vgpr[1][l], 0, "interpreter, lane {l}");
        }
        agree(&vk, code, &w, &mem);
    }
    let stores: [&[u32]; 2] = [
        &[0xe070_1000, 0x8001_0100, 0xbf81_0000],
        &[0xea24_1000, 0x8001_0100, 0xbf81_0000],
    ];
    for code in stores {
        let b = both(&vk, code, &w, &mem, &[]);
        support::compare_memory(&b.run.mem, &mem).unwrap();
        support::compare_memory(&b.m, &mem).unwrap();
        agree(&vk, code, &w, &mem);
    }
}

/// Memory whose pages `ro` refuse writes (all bytes or none), for the interpreter's side of
/// a store to a read-only page.
struct ReadOnly<'a> {
    m: &'a mut Regions,
    ro: &'a [u64],
}

impl Memory for ReadOnly<'_> {
    fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), opgpu_gcn::interp::MemFault> {
        self.m.read(va, out)
    }
    fn write(&mut self, va: u64, data: &[u8]) -> Result<(), opgpu_gcn::interp::MemFault> {
        let page = |a: u64| a & !(support::PAGE - 1);
        let last = va.wrapping_add(data.len().max(1) as u64 - 1);
        if self.ro.contains(&page(va)) || self.ro.contains(&page(last)) {
            return Err(opgpu_gcn::interp::MemFault);
        }
        self.m.write(va, data)
    }
}

/// T4: the interpreter's side of `a_store_across_pages_is_all_or_nothing`: a memory error
/// with no byte written, as the module.
#[test]
fn a_store_across_pages_agrees_with_the_interpreter() {
    let vk = support::gpu();
    let st16 = &[0xe068_1000, 0x8001_0100, 0xbf81_0000];
    let mut w = wave(0x1_0000, 1 << 20, 1);
    w.vgpr[0][0] = 0x3fff;
    w.vgpr[1][0] = 0xabcd;
    let p = Program::build(st16, Kind::Shader).unwrap();
    for (pages, ro) in [(1u64, &[][..]), (2, &[0x1_4000u64][..])] {
        let mut mem = Regions::default();
        mem.map(0x1_0000, pages * support::PAGE);
        let run = both(&vk, st16, &w, &mem, ro).run;
        let mut m = mem.clone();
        let mut view = ReadOnly { m: &mut m, ro };
        let subs = BTreeMap::new();
        let mut env = opgpu_gcn::interp::Env {
            code_va: 0x1000_0000,
            subroutines: &subs,
            memory: &mut view,
            images: None,
            max_instructions: 100,
            memtime: 0,
        };
        let mut wi = w.clone();
        let r = opgpu_gcn::interp::run(&mut wi, &p, &mut env);
        assert!(
            matches!(r, Err(opgpu_gcn::interp::InterpError::Memory { .. })),
            "pages {pages}: {r:?}"
        );
        support::compare_memory(&run.mem, &m).unwrap();
        support::check_faults(&run.out, &p, &w, &mem).ok();
        assert_eq!(faults(&run)[0], Fault::Memory.bit(), "pages {pages}");
    }
}

/// B4: the test ABI's owner map (R-M5, R-M6) is updated by read-modify-writes with
/// acquire-release semantics on buffer memory at device scope: every atomic on a
/// `StorageBuffer` pointer in a module with a load and a store says so (relaxed before the
/// fix: the store-buffering pattern could miss a clash on both sides; not observed on
/// MoltenVK, so the check is of the module).
#[test]
fn owner_map_atomics_are_acquire_release() {
    use opgpu_gcn_spirv::rspirv::dr::Operand as O;
    use opgpu_gcn_spirv::rspirv::spirv::{MemorySemantics, Op, StorageClass};
    // buffer_load_dword v3, v2; buffer_store_dword v1, v0
    let code = [
        0xe030_1000,
        0x8001_0302,
        0xe070_1000,
        0x8001_0100,
        0xbf81_0000,
    ];
    let p = Program::build(&code, Kind::Shader).unwrap();
    let w = wave(0x1_0000, 1 << 20, u64::MAX);
    let words = compile_with(&p, &mut StateAbi::for_wave(&w), &support::options()).unwrap();
    let m = opgpu_gcn_spirv::rspirv::dr::load_words(&words).unwrap();
    let mut ptr_class = BTreeMap::new();
    let mut consts = BTreeMap::new();
    for i in &m.types_global_values {
        match (i.class.opcode, &i.operands[..]) {
            (Op::TypePointer, [O::StorageClass(sc), ..]) => {
                ptr_class.insert(i.result_id.unwrap(), *sc);
            }
            (Op::Constant, [O::LiteralBit32(v)]) => {
                consts.insert(i.result_id.unwrap(), *v);
            }
            _ => {}
        }
    }
    // The owner map is the MEM buffer, binding 3 (state_abi.rs).
    let mem_var = m
        .annotations
        .iter()
        .find(|a| {
            a.class.opcode == Op::Decorate
                && matches!(
                    a.operands[1..],
                    [
                        O::Decoration(opgpu_gcn_spirv::rspirv::spirv::Decoration::Binding),
                        O::LiteralBit32(3)
                    ]
                )
        })
        .map(|a| match a.operands[0] {
            O::IdRef(x) => x,
            _ => unreachable!(),
        })
        .expect("the MEM buffer");
    let mut base = BTreeMap::new();
    let mut ty = BTreeMap::new();
    let mut atomics = Vec::new();
    for f in &m.functions {
        for b in &f.blocks {
            for i in &b.instructions {
                if let (Some(r), Some(t)) = (i.result_id, i.result_type) {
                    ty.insert(r, t);
                }
                if let (Op::AccessChain, Some(r), Some(O::IdRef(b))) =
                    (i.class.opcode, i.result_id, i.operands.first())
                {
                    base.insert(r, *b);
                }
                if matches!(
                    i.class.opcode,
                    Op::AtomicExchange | Op::AtomicOr | Op::AtomicAnd | Op::AtomicIAdd
                ) {
                    atomics.push(i.clone());
                }
            }
        }
    }
    let want = (MemorySemantics::ACQUIRE_RELEASE | MemorySemantics::UNIFORM_MEMORY).bits();
    let mut n = 0;
    for a in atomics {
        let (O::IdRef(ptr), O::IdMemorySemantics(sem)) = (&a.operands[0], &a.operands[2]) else {
            panic!("{a:?}");
        };
        if ptr_class.get(&ty[ptr]) != Some(&StorageClass::StorageBuffer)
            || base.get(ptr) != Some(&mem_var)
        {
            continue;
        }
        assert_eq!(consts[sem], want, "{a:?}");
        n += 1;
    }
    assert!(n >= 6, "{n} owner-map atomics");
}

/// Review round 2, note: an SMRD reading an SGPR written in an EXEC arm (`s_mov_b32 s0, 0`
/// in the arm, `s_load_dword s2, s[0:1], 0` after it) names the scalar memory instruction,
/// not a vector one.
#[test]
fn smrd_reading_a_diverged_value_names_itself() {
    assert_eq!(
        refused(&[
            0x7c02_0702,
            0xbe90_246a,
            0xbf88_0001,
            0xbe80_0380,
            0x88fe_107e,
            0xc001_0100,
            0xbf81_0000
        ]),
        "a scalar value written under per-lane control flow is read by a scalar memory \
         instruction outside that region (H-pas, not proven)"
    );
}

// Review round 3 of port 8d (research note, "Coordinator review, round 3").

/// C1: a scalar load in an EXEC arm runs only in that arm's invocations, so its fault stops
/// only them: a later `s_barrier` at level 0 is refused (`s_load_dword` and
/// `s_buffer_load_dword` in the arm; before the fix both were translated).
#[test]
fn scalar_load_in_an_arm_may_stop_some_lanes() {
    for load in [0xc006_1100u32, 0xc206_1500] {
        assert_eq!(
            refused(&[
                0x7e08_0280,
                0x7d88_00ff,
                0x80,
                0xbe8a_246a,
                0xbf88_0003,
                load,
                0xbf8c_007f,
                0x7e08_020c,
                0x88fe_0a7e,
                0xbf8a_0000,
                0x4a08_0881,
                0xbf81_0000
            ]),
            "s_barrier after an instruction that may stop some lanes (the host barrier would \
             not be met by every invocation; port 8d, rule R-M7)"
        );
    }
}

/// C4: `s_load_dwordx2 vcc, s[14:15], 0` and `s_load_dword vcc_lo` after `v_cmp_gt_u32 vcc,
/// 0x80, v0` (VCC a per-lane mask): no range check, so the old value is not read (before the
/// fix: refused as W2), and the loaded value is the wave's.
#[test]
fn scalar_load_into_vcc_after_a_compare() {
    let vk = support::gpu();
    let mem = base_mem();
    let mut w = wave(0x1_0000, 1 << 20, u64::MAX);
    w.sgpr[14] = 0x1_0000;
    agree(
        &vk,
        &[
            0x7d88_00ff,
            0x80,
            0xc075_0f00,
            0xbf8c_007f,
            0xd200_0004,
            0x01a9_0280,
            0xbf81_0000,
        ],
        &w,
        &mem,
    );
    agree(
        &vk,
        &[0x7d88_00ff, 0x80, 0xc035_0f00, 0xbf8c_007f, 0xbf81_0000],
        &w,
        &mem,
    );
}

/// C2: `v_div_scale_f32` faults in the lanes of an EXEC arm (lanes 0-31); the lanes outside
/// it then run a loop that never ends (`L: s_add_u32 s20, s20, 1; s_cmp_eq_u32 s21, 1;
/// s_cbranch_scc0 L` with s21 = 0). The interpreter stops the wave at the fault. Before the
/// fix the module's lanes 32-63 looped until the GPU timeout (reviewer, MEASURED; not run
/// here on the unfixed code, by the rule on hangs). Now they stop at the loop's next
/// iteration with `Fault::Wave`.
#[test]
fn a_fault_stops_the_wave_within_one_iteration() {
    let vk = support::gpu();
    let mem = base_mem();
    let mut w = wave(0x1_0000, 1 << 20, u64::MAX);
    for l in 0..LANES {
        w.vgpr[5][l] = 0x7f00_0000;
    }
    let code = [
        0x7d88_00ff,
        0x80,
        0xbe8a_246a,
        0xbf88_0002,
        0xd2da_6a08,
        0x0416_0b05,
        0x88fe_0a7e,
        0x8014_8114,
        0xbf06_8115,
        0xbf84_fffd,
        0xbf81_0000,
    ];
    let p = Program::build(&code, Kind::Shader).unwrap();
    let mut w0 = w.clone();
    w0.exec = 0;
    let (_, r) = support::run_interp_mem(w0, &mut mem.clone(), &p, &BTreeMap::new(), 10_000);
    assert!(
        matches!(r, Err(opgpu_gcn::interp::InterpError::StepLimit)),
        "lanes outside the arm loop for ever in the interpreter: {r:?}"
    );
    assert!(!support::lanes_end(&p, &w, &mem, &BTreeMap::new()));
    let b = both(&vk, &code, &w, &mem, &[]);
    assert!(b.r.is_err());
    let f = faults(&b.run);
    for (l, x) in f.iter().enumerate() {
        let want = if l < 32 { Fault::DivScale } else { Fault::Wave };
        assert_eq!(*x, want.bit(), "lane {l}");
    }
}

// Review round 4 of port 8d (research note, "Coordinator review, round 4").

/// M2 (reviewer's h1): `buffer_load_dword v1, v0, s[4:7], 0 offen` of an unmapped page with
/// EXEC = lane 0. The program has no scalar load, so a Memory fault outside EXEC is a vector
/// fault of an inactive lane: rejected when every lane reports Memory, and when lane 0 (in
/// EXEC) reports Wave and lane 1 (outside) Memory (no lane in EXEC reports its own error).
/// Before the fix both were accepted.
#[test]
fn a_vector_fault_outside_exec_is_rejected() {
    let p = Program::build(LD, Kind::Shader).unwrap();
    let mem = Regions::default();
    let w = wave(0x8_0000, 1 << 20, 1);
    let out = |f: &dyn Fn(usize) -> u32| {
        let mut out = vec![0u32; OUT_REC as usize * LANES];
        for l in 0..LANES {
            out[l * OUT_REC as usize + FAULTS as usize] = f(l);
        }
        out
    };
    let m = Fault::Memory.bit();
    let all = out(&|_| m);
    let r = support::check_faults(&all, &p, &w, &mem);
    assert!(r.is_err(), "every lane Memory: {r:?}");
    let swapped = out(&|l| match l {
        0 => Fault::Wave.bit(),
        1 => m,
        _ => 0,
    });
    let r = support::check_faults(&swapped, &p, &w, &mem);
    assert!(r.is_err(), "lane 0 Wave, lane 1 Memory: {r:?}");
    // The right report is accepted.
    let right = out(&|l| if l == 0 { m } else { 0 });
    assert_eq!(support::check_faults(&right, &p, &w, &mem), Ok(1));
}

/// M1 (reviewer's h2): `v_interp_mov_f32 v1, p0, attr0.x` with M0 = 0x1000 and 4096 bytes
/// of LDS (the parameters are outside the allocation), then a per-lane loop `v6 += 1` while
/// `v6 < v7`, v7 = 200000. Before the fix the fault neither stopped the invocation nor
/// marked the wave: lane 0 ran all 200000 iterations (MEASURED) and the check accepted it.
/// Now every lane stops at the fault with `Fault::Interp`; the bound is moderate so that a
/// regression ends quickly instead of hanging the GPU.
#[test]
fn an_interpolation_fault_stops_the_invocation() {
    let vk = support::gpu();
    let n = 200_000u32;
    let mut w = Wave {
        exec: u64::MAX,
        m0: 0x1000,
        ..Wave::default()
    };
    w.lds = vec![0; 4096];
    for l in 0..LANES {
        w.vgpr[6][l] = 0;
        w.vgpr[7][l] = n;
    }
    let mov = 0b11_0010u32 << 26 | 1 << 18 | 2 << 16 | 2;
    let code = [
        mov,
        0xbe90_047e,
        0x4a0c_0c81,
        0x7da2_0f06,
        0xbf89_fffd,
        0xbefe_0410,
        0xbf81_0000,
    ];
    let p = Program::build(&code, Kind::Shader).unwrap();
    let (_, r) = support::run_interp(w.clone(), Regions::default(), &p);
    assert!(r.is_err(), "{r:?}");
    let mut abi = StateAbi::for_wave(&w);
    let words = compile_with(&p, &mut abi, &support::options()).unwrap();
    support::spirv_val("interp_fault", &words).unwrap();
    let (inp, lds) = support::inputs(&w);
    let out = vk
        .run(&words, &[&inp, &lds], OUT_REC as usize * LANES)
        .unwrap();
    let v6 = support::state_abi::slot(opgpu_gcn_spirv::StateReg::Vgpr(6)) as usize;
    for l in 0..LANES {
        let rec = l * OUT_REC as usize;
        assert_eq!(out[rec + FAULTS as usize], Fault::Interp.bit(), "lane {l}");
        assert!(
            out[rec + v6] < n / 2,
            "lane {l} ran {} iterations",
            out[rec + v6]
        );
    }
    assert_eq!(
        support::check_faults(&out, &p, &w, &Regions::default()),
        Ok(LANES)
    );
}
