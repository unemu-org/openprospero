// SPDX-License-Identifier: BSD-2-Clause
//! Execute emitted buffer/vertex-fetch paths against the independent interpreter.
#[path = "support/spirv_cpu.rs"]
mod spirv_cpu;
mod support;
use opgpu_gcn::{
    cfg::{Kind, Program},
    interp::{Memory, Wave},
    opcodes,
};
use opgpu_gcn_spirv::{compile_with, rspirv::spirv::StorageClass, StateReg};
use spirv_cpu::{Cpu, Value};
use support::{
    state_abi::{slot, StateAbi, FAULTS, OUT_REC},
    Regions,
};

fn load(kind: u32, offset: u32) -> [u32; 2] {
    match kind {
        0 => {
            let op = opcodes::MUBUF
                .iter()
                .find(|(_, n)| *n == "buffer_load_dwordx4")
                .unwrap()
                .0 as u32;
            [0xe000_0000 | op << 18 | 1 << 13 | offset, 0x8001_0800]
        }
        1 => {
            let op = opcodes::MUBUF
                .iter()
                .find(|(_, n)| *n == "buffer_load_format_xyzw")
                .unwrap()
                .0 as u32;
            [0xe000_0000 | op << 18 | 1 << 13 | offset, 0x8001_0800]
        }
        // tbuffer_load_format_xyzw: RGBA8/16/32, with static conversion.
        _ => [
            0xe800_0000
                | 3 << 16
                | (match kind {
                    2 => 10,
                    3 => 12,
                    _ => 14,
                }) << 19
                | 1 << 13
                | offset,
            0x8001_0800,
        ],
    }
}
fn run(code: &[u32], wave: &Wave, mem: &Regions, hints: bool, lane: usize) -> Vec<u32> {
    run_reads(code, wave, mem, hints, lane, true).0
}
fn run_reads(
    code: &[u32],
    wave: &Wave,
    mem: &Regions,
    hints: bool,
    lane: usize,
    tables: bool,
) -> (Vec<u32>, Vec<u64>) {
    let p = Program::build(code, Kind::Shader).unwrap();
    let mut abi = StateAbi::for_wave(wave);
    abi.block_reads = hints;
    abi.fetch_tables = tables;
    let words = compile_with(&p, &mut abi, &support::options()).unwrap();
    support::spirv_val("buffer_ranges", &words).unwrap();
    let mut cpu = Cpu::new(&words);
    let (input, lds) = support::inputs(wave);
    cpu.binding(0, &input);
    cpu.binding(1, &lds);
    let output = cpu.binding(2, &vec![0; OUT_REC as usize * 64]);
    let image = support::MemImage::new(mem);
    let mut data = image.words.clone();
    image.fix()(0x1000_0000, &mut data);
    cpu.binding(3, &data);
    let heap = u64::from(data[2]) | u64::from(data[3]) << 32;
    cpu.memory.push((0x1000_0000, data));
    cpu.storage(StorageClass::Input, Value::Int(lane as u64));
    cpu.run();
    let output = (0..OUT_REC as usize)
        .map(|k| {
            cpu.variables[&output]
                .at(&[0, lane * OUT_REC as usize + k])
                .int() as u32
        })
        .collect();
    let reads = cpu
        .reads
        .into_iter()
        .filter(|a| (heap..heap + mem.0.len() as u64 * support::PAGE).contains(a))
        .collect();
    (output, reads)
}

#[test]
fn buffer_ranges_match_bounds_swizzles_holes_alignment_and_inactive_lanes() {
    for kind in 0..5 {
        for (base, records, stride, index, swizzle, mapped) in [
            (0x10000, 256, 0, 0, false, 1),
            (0x10001, 256, 0, 0, false, 1),
            (0x10003, 256, 0, 0, false, 1),
            (0x10000, 6, 0, 0, false, 1),
            (0x10000, 0, 0, 0, false, 0),
            (0x10000, 256, 0, 0, false, 0),
            (0x13ffc, 256, 0, 0, false, 1),
            (0x13ffc, 256, 0, 0, false, 2),
            (0x10000, 16, 16, 3, false, 1),
            (0x10000, 16, 16, 16, false, 1),
            (0x10000, 16, 16, 3, true, 1),
            (0x10000, 16, 0x3fff, u32::MAX, false, 1),
        ] {
            let mut w = Wave {
                exec: u64::MAX,
                ..Wave::default()
            };
            w.sgpr[4] = base;
            w.sgpr[5] = stride << 16 | u32::from(swizzle) << 31;
            w.sgpr[6] = records;
            w.sgpr[7] = 4 | 5 << 3 | 6 << 6 | 7 << 9 | 10 << 15;
            for lane in 0..64 {
                w.vgpr[0][lane] = if stride != 0 {
                    index.saturating_add(lane as u32)
                } else {
                    index
                };
            }
            for r in 8..12 {
                w.vgpr[r] = [0x1234_5678; 64];
            }
            let mut mem = Regions::default();
            for page in 0..mapped {
                mem.map(0x10000 + page * support::PAGE, support::PAGE);
            }
            for word in 0..mapped * support::PAGE / 4 {
                mem.write(
                    0x10000 + word * 4,
                    &(0x807f_00ffu32.wrapping_add(word as u32 * 331)).to_le_bytes(),
                )
                .unwrap();
            }
            let mut code = load(kind, 0).to_vec();
            code.push(0xbf81_0000);
            let p = Program::build(&code, Kind::Shader).unwrap();
            let (want, result) = support::run_interp(w.clone(), mem.clone(), &p);
            for hints in [false, true] {
                for lane in [0, 63] {
                    let out = run(&code, &w, &mem, hints, lane);
                    match &result {
                        Ok(_) => {
                            assert_eq!(out[FAULTS as usize], 0);
                            for r in 8..12 {
                                assert_eq!(out[slot(StateReg::Vgpr(r)) as usize], want.vgpr[r as usize][lane], "kind={kind} base={base:x} records={records} stride={stride} index={index} hints={hints}");
                            }
                        }
                        Err(e) => assert_eq!(out[FAULTS as usize], support::fault_bit(e).unwrap()),
                    }
                }
            }
            w.exec = 0;
            for hints in [false, true] {
                let out = run(&code, &w, &mem, hints, 0);
                assert_eq!(out[FAULTS as usize], 0);
                for r in 8..12 {
                    assert_eq!(out[slot(StateReg::Vgpr(r)) as usize], 0x1234_5678);
                }
            }
        }
    }
}

#[test]
fn vector_fast_path_preserves_component_stride_bounds() {
    check_component_stride_bounds(false, false);
}

#[test]
fn compact_fetch_tables_preserve_component_stride_bounds() {
    for mixed in [false, true] {
        check_component_stride_bounds(true, mixed);
    }
}

fn check_component_stride_bounds(tables: bool, mixed: bool) {
    // Both fetch starts fit in stride 20, and their 36-byte covering proof is
    // mapped, but only the first component of the second raw fetch is in range.
    // Formatted fetches deliberately check the instruction's starting offset.
    for kind in [0, 1, 4] {
        for stride in [20, 29, 32] {
            // ADD_TID also enables the per-component offset bound without IDXEN.
            for (indexed, add_tid, lane) in [(true, false, 0), (false, true, 1), (false, false, 0)]
            {
                let mut w = Wave {
                    exec: u64::MAX,
                    ..Wave::default()
                };
                for (slot, stride) in [(4, stride), (12, stride + 4)] {
                    w.sgpr[slot] = 0x10000 + (slot as u32 - 4) * 32;
                    w.sgpr[slot + 1] = stride << 16;
                    w.sgpr[slot + 2] = 4;
                    w.sgpr[slot + 3] =
                        4 | 5 << 3 | 6 << 6 | 7 << 9 | 14 << 15 | u32::from(add_tid) << 23;
                }
                let mut code = Vec::new();
                let mut destinations = Vec::new();
                for offset in [0, 16] {
                    for slot in if mixed { &[4u32, 12][..] } else { &[4u32][..] } {
                        let dest = 8 + destinations.len() as u32 * 4;
                        let mut fetch = load(kind, offset);
                        if !indexed {
                            fetch[0] &= !(1 << 13);
                        }
                        fetch[1] = fetch[1] & !0x001f_ff00 | (slot / 4) << 16 | dest << 8;
                        code.extend(fetch);
                        destinations.push(dest);
                    }
                }
                code.push(0xbf81_0000);
                let mut mem = Regions::default();
                mem.map(0x10000, support::PAGE);
                for k in 0..support::PAGE / 4 {
                    mem.write(0x10000 + k * 4, &(0x1234_0000u32 + k as u32).to_le_bytes())
                        .unwrap();
                }
                let p = Program::build(&code, Kind::Shader).unwrap();
                let (want, result) = support::run_interp(w.clone(), mem.clone(), &p);
                result.unwrap();
                let mut fallback_reads = None;
                for hints in [false, true] {
                    let (out, reads) = run_reads(&code, &w, &mem, hints, lane, tables);
                    assert_eq!(out[FAULTS as usize], 0);
                    for dest in &destinations {
                        for r in *dest..*dest + 4 {
                            assert_eq!(
                                out[slot(StateReg::Vgpr(r as u8)) as usize],
                                want.vgpr[r as usize][lane],
                                "kind={kind} stride={stride} indexed={indexed} add_tid={add_tid} tables={tables} mixed={mixed} hints={hints} r={r}"
                            );
                        }
                    }
                    if let Some(expected) = &fallback_reads {
                        assert_eq!(&reads, expected, "out-of-range components must not be read");
                    } else {
                        fallback_reads = Some(reads);
                    }
                }
            }
        }
    }
}

#[test]
fn descriptor_base_and_lane_address_changes_get_fresh_proofs() {
    let mut w = Wave {
        exec: u64::MAX,
        ..Wave::default()
    };
    w.sgpr[4] = 0x10000;
    w.sgpr[6] = 256;
    w.sgpr[7] = 4 << 15 | 4 << 12;
    let mut mem = Regions::default();
    mem.map(0x10000, support::PAGE);
    for k in 0..4 {
        mem.write(0x10000 + k * 4, &(0x3f00_0000u32 + k as u32).to_le_bytes())
            .unwrap();
    }
    for change_base in [false, true] {
        let mut code = load(0, 0).to_vec();
        if change_base {
            code.extend([0xbe84_03ff, 0x20000]); // s_mov_b32 s4, unmapped base
        } else {
            code.extend([0x7e00_02ff, 0x10000]); // v_mov_b32 v0, OOB index
            code.extend([0xbe85_03ff, 16 << 16]); // stride=16
        }
        code.extend(load(0, 0));
        code.push(0xbf81_0000);
        let p = Program::build(&code, Kind::Shader).unwrap();
        let (want, result) = support::run_interp(w.clone(), mem.clone(), &p);
        for hints in [false, true] {
            let out = run(&code, &w, &mem, hints, 0);
            match &result {
                Ok(_) => {
                    for r in 8..12 {
                        assert_eq!(
                            out[slot(StateReg::Vgpr(r)) as usize],
                            want.vgpr[r as usize][0]
                        );
                    }
                }
                Err(e) => assert_eq!(out[FAULTS as usize], support::fault_bit(e).unwrap()),
            }
        }
    }
}

#[test]
fn normalized_buffer_components_keep_exact_quotient_bits() {
    // Every format, plus zero/sign/extreme/rounding samples at both widths.
    // Repeated fetches exercise operand reuse without retaining stale memory.
    for (dfmt, step) in [(10, 4), (12, 8)] {
        for nf in 0..8 {
            if dfmt == 10 && nf == 7 {
                continue;
            }
            for raw in [0u32, 1, 0x7f80_ff01, 0xffff_ffff, 0x8000_7fff, 0x3c00_bc00] {
                let mut w = Wave {
                    exec: u64::MAX,
                    ..Wave::default()
                };
                w.sgpr[4] = 0x10000;
                w.sgpr[6] = 256;
                w.sgpr[7] = 4 | 5 << 3 | 6 << 6 | 7 << 9 | nf << 12 | dfmt << 15;
                let mut mem = Regions::default();
                mem.map(0x10000, support::PAGE);
                for k in 0..8 {
                    mem.write(0x10000 + k * 4, &raw.to_le_bytes()).unwrap();
                }
                let mut code = load(1, 0).to_vec();
                code.extend(load(if dfmt == 10 { 2 } else { 3 }, step));
                code[3] = (code[3] & !0xff00) | 12 << 8;
                // Encode the same static NF in the MTBUF fetch as the dynamic V#.
                code[2] |= nf << 23;
                code.push(0xbf81_0000);
                let p = Program::build(&code, Kind::Shader).unwrap();
                let (want, result) = support::run_interp(w.clone(), mem.clone(), &p);
                result.unwrap();
                for hints in [false, true] {
                    let out = run(&code, &w, &mem, hints, 0);
                    assert_eq!(out[FAULTS as usize], 0);
                    for r in 8..16 {
                        assert_eq!(
                            out[slot(StateReg::Vgpr(r)) as usize],
                            want.vgpr[r as usize][0],
                            "dfmt={dfmt} nf={nf} raw={raw:08x}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn first_conversion_fault_precedes_a_later_unmapped_component() {
    let mut w = Wave {
        exec: u64::MAX,
        ..Wave::default()
    };
    w.sgpr[4] = 0x13fff;
    w.sgpr[6] = 256;
    // RGBA8 FLOAT is invalid for conversion, but its data format is admitted.
    w.sgpr[7] = 4 | 5 << 3 | 6 << 6 | 7 << 9 | 7 << 12 | 10 << 15;
    let mut mem = Regions::default();
    mem.map(0x10000, support::PAGE);
    let mut code = load(1, 0).to_vec();
    code.push(0xbf81_0000);
    let p = Program::build(&code, Kind::Shader).unwrap();
    let (_, result) = support::run_interp(w.clone(), mem.clone(), &p);
    let fault = support::fault_bit(&result.unwrap_err()).unwrap();
    assert_eq!(fault, opgpu_gcn_spirv::abi::Fault::Format.bit());
    for hints in [false, true] {
        assert_eq!(run(&code, &w, &mem, hints, 0)[FAULTS as usize], fault);
    }
}

#[test]
#[ignore = "requires Vulkan with shaderInt64 and buffer device addresses"]
fn buffer_range_fast_and_fallback_paths_agree_on_gpu() {
    let vk = support::gpu();
    for kind in 0..5 {
        for (base, records) in [(0x10000, 256), (0x10003, 256), (0x13ffc, 256), (0x10000, 6)] {
            let mut w = Wave {
                exec: u64::MAX,
                ..Wave::default()
            };
            w.sgpr[4] = base;
            w.sgpr[6] = records;
            w.sgpr[7] = 4 | 5 << 3 | 6 << 6 | 7 << 9 | 10 << 15;
            let mut mem = Regions::default();
            mem.map(0x10000, support::PAGE);
            let mut code = load(kind, 0).to_vec();
            code.push(0xbf81_0000);
            let p = Program::build(&code, Kind::Shader).unwrap();
            let (want, result) = support::run_interp(w.clone(), mem.clone(), &p);
            for hints in [false, true] {
                let mut abi = StateAbi::for_wave(&w);
                abi.block_reads = hints;
                let words = compile_with(&p, &mut abi, &support::options()).unwrap();
                let got = support::run_mem(&vk, &words, &w, &mem).unwrap();
                match &result {
                    Ok(outcome) => support::compare(
                        &got.out,
                        &abi.spread,
                        &want,
                        outcome,
                        support::options().nan,
                    )
                    .unwrap(),
                    Err(_) => {
                        support::check_faults(&got.out, &p, &w, &mem).unwrap();
                    }
                }
            }
        }
    }
}

#[test]
fn wrapped_offsets_clamp_first_word_and_read_later_in_range_words_in_order() {
    let mut w = Wave {
        exec: u64::MAX,
        ..Wave::default()
    };
    w.sgpr[4] = 0x10000;
    w.sgpr[6] = 256;
    w.sgpr[7] = 4 << 15 | 4 << 12;
    w.vgpr[1] = [u32::MAX - 3; 64];
    let mut mem = Regions::default();
    mem.map(0x10000, support::PAGE);
    for k in 0..4 {
        mem.write(0x10000 + k * 4, &(0x1234_0000u32 + k as u32).to_le_bytes())
            .unwrap();
    }
    let mut fetch = load(0, 0);
    fetch[0] |= 1 << 12; // offen: v0 index, v1 offset
    let code = [fetch[0], fetch[1], 0xbf81_0000];
    let p = Program::build(&code, Kind::Shader).unwrap();
    let (want, result) = support::run_interp(w.clone(), mem.clone(), &p);
    result.unwrap();
    assert_eq!(want.vgpr[8][0], 0);
    assert_eq!(want.vgpr[9][0], 0x1234_0000);
    for hints in [false, true] {
        let out = run(&code, &w, &mem, hints, 0);
        assert_eq!(out[FAULTS as usize], 0);
        for r in 8..12 {
            assert_eq!(
                out[slot(StateReg::Vgpr(r)) as usize],
                want.vgpr[r as usize][0]
            );
        }
    }
}

#[test]
fn narrow_component_witnesses_select_exact_bytes_in_both_words() {
    // Seed a store by lane 1, then execute lane 0's actual emitted RG8/RG16
    // load. A touched byte must report R-M6; untouched bytes must not report it.
    use support::state_abi::FAULT_BOUNDARY;
    for (dfmt, offset, touched) in [(3u32, 1u32, 1..3), (5, 3, 3..7), (3, 0, 0..2)] {
        for byte in 0..8 {
            let mut w = Wave {
                exec: u64::MAX,
                ..Wave::default()
            };
            w.sgpr[4] = 0x10000;
            w.sgpr[6] = 256;
            w.sgpr[7] = 4 << 15;
            let code = [
                0xe800_0000 | 4 << 23 | dfmt << 19 | 1 << 16 | offset,
                0x8001_0800,
                0xbf81_0000,
            ];
            let p = Program::build(&code, Kind::Shader).unwrap();
            let mut abi = StateAbi::for_wave(&w);
            let words = compile_with(&p, &mut abi, &support::options()).unwrap();
            support::spirv_val("narrow_witness", &words).unwrap();
            let mut cpu = Cpu::new(&words);
            let (input, lds) = support::inputs(&w);
            cpu.binding(0, &input);
            cpu.binding(1, &lds);
            let output = cpu.binding(2, &vec![0; OUT_REC as usize * 64]);
            let mut mem = Regions::default();
            mem.map(0x10000, support::PAGE);
            let image = support::MemImage::new(&mem);
            let mut data = image.words.clone();
            image.fix()(0x1000_0000, &mut data);
            let owner = data[4] as usize;
            data[owner + byte * 3] = 2; // lane 1 wrote this byte
            cpu.binding(3, &data);
            cpu.memory.push((0x1000_0000, data));
            cpu.storage(StorageClass::Input, Value::Int(0));
            cpu.run();
            let fault = cpu.variables[&output].at(&[0, FAULTS as usize]).int() as u32;
            assert_eq!(
                fault,
                if touched.contains(&byte) {
                    FAULT_BOUNDARY
                } else {
                    0
                },
                "dfmt={dfmt} offset={offset} byte={byte}"
            );
        }
    }
}

#[test]
fn fetch_tables_and_dominating_proofs_match_the_interpreter() {
    for kind in 0..5 {
        for (base, records, stride, index, swizzle, pages) in [
            (0x10000, 256, 0, 0, false, 1),
            (0x10003, 256, 0, 0, false, 1),
            (0x10000, 22, 0, 0, false, 1),
            (0x10000, 0, 0, 0, false, 0),
            (0x13fe8, 256, 0, 0, false, 1),
            (0x13fe8, 256, 0, 0, false, 2),
            (0x10000, 4, 64, 0, false, 1),
            (0x10000, 4, 64, 4, false, 1),
            (0x10000, 4, 64, 0, true, 1),
            (0x10000, 16, 0x3fff, u32::MAX, false, 1),
        ] {
            for path in 0..3 {
                let mut w = Wave {
                    exec: u64::MAX,
                    ..Wave::default()
                };
                w.sgpr[4] = base;
                w.sgpr[5] = stride << 16 | u32::from(swizzle) << 31;
                w.sgpr[6] = records;
                w.sgpr[7] = 4 | 5 << 3 | 6 << 6 | 7 << 9 | 10 << 15;
                w.sgpr[20] = path;
                w.vgpr[0] = [index; 64];
                let mut mem = Regions::default();
                for page in 0..pages {
                    mem.map(0x10000 + page * support::PAGE, support::PAGE);
                }
                for k in 0..pages * support::PAGE / 4 {
                    mem.write(
                        0x10000 + k * 4,
                        &(0x807f00ffu32.wrapping_add(k as u32 * 331)).to_le_bytes(),
                    )
                    .unwrap();
                }
                let mut code = Vec::new();
                for offset in [0, 16, 32, 48] {
                    code.extend(load(kind, offset));
                }
                // A proof above dominates both arms and their merge. Different
                // branch outcomes also expose accidental speculative faults.
                code.extend([0xbf06_8014, 0xbf85_0003]);
                code.extend(load(kind, 64));
                code.push(0xbf82_0002);
                code.extend(load(kind, 80));
                code.extend(load(kind, 96));
                // Rewrite an input after a dominating proof; later reads must
                // get a fresh proof rather than use the earlier address.
                if path == 2 {
                    code.extend([0xbe84_03ff, 0x20000]);
                }
                code.extend(load(kind, 112));
                code.push(0xbf81_0000);
                let p = Program::build(&code, Kind::Shader).unwrap();
                let (want, result) = support::run_interp(w.clone(), mem.clone(), &p);
                for hints in [false, true] {
                    for inactive in [false, true] {
                        let mut input = w.clone();
                        if inactive {
                            input.exec = 0;
                        }
                        let out = run(&code, &input, &mem, hints, 0);
                        if inactive {
                            assert_eq!(out[FAULTS as usize], 0);
                        } else if let Err(e) = &result {
                            assert_eq!(out[FAULTS as usize], support::fault_bit(e).unwrap());
                        } else {
                            assert_eq!(out[FAULTS as usize], 0);
                            for r in 0..=255 {
                                assert_eq!(
                                    out[slot(StateReg::Vgpr(r)) as usize],
                                    want.vgpr[r as usize][0]
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn mixed_descriptor_tables_preserve_values_faults_and_leaf_read_order() {
    for kind in [0, 1, 2, 3, 4] {
        for (hole, index_change, max_offset) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let mut w = Wave {
                exec: u64::MAX,
                ..Wave::default()
            };
            for slot in [4usize, 12, 16] {
                w.sgpr[slot] = 0x10000 + (slot as u32 - 4) * 16;
                w.sgpr[slot + 2] = if max_offset { 8192 } else { 1024 };
                w.sgpr[slot + 3] = 4 | 5 << 3 | 6 << 6 | 7 << 9 | 10 << 15;
            }
            if hole {
                w.sgpr[12] = 0x20000;
            }
            let mut code = Vec::new();
            for (k, slot) in [4u32, 12, 4, 16, 12, 4].into_iter().enumerate() {
                // The largest encoded offset must not alias the packed
                // descriptor index, even on a split read across a page.
                let offset = if max_offset && k == 0 {
                    4095
                } else {
                    k as u32 * 16
                };
                let mut fetch = load(kind, offset);
                fetch[1] = fetch[1] & !0x001f_0000 | (slot / 4) << 16;
                code.extend(fetch);
                let xor = opcodes::VOP2
                    .iter()
                    .find(|(_, n)| *n == "v_xor_b32")
                    .unwrap()
                    .0 as u32;
                code.push(xor << 25 | 20 << 17 | 20 << 9 | 264); // v20 ^= v8
                code.extend([0xbf8c_0000, 0xbf80_0000]); // waitcnt, nop
            }
            // End the group by changing its VGPR address. Never retain the old
            // descriptor-range proof after an address-register write.
            if index_change {
                code.extend([0x7e00_02ff, 0x10000]);
            }
            code.extend(load(kind, 128));
            code.push(0xbf81_0000);
            let mut mem = Regions::default();
            let bytes = support::PAGE * if max_offset { 2 } else { 1 };
            mem.map(0x10000, bytes);
            for k in 0..bytes / 4 {
                mem.write(
                    0x10000 + k * 4,
                    &(0x807f00ffu32.wrapping_add(k as u32 * 331)).to_le_bytes(),
                )
                .unwrap();
            }
            for hints in [false, true] {
                let (want, reads) = run_reads(&code, &w, &mem, hints, 0, false);
                let (got, actual) = run_reads(&code, &w, &mem, hints, 0, true);
                assert_eq!(got[FAULTS as usize], want[FAULTS as usize]);
                assert_eq!(actual, reads, "kind={kind} hole={hole} hints={hints}");
                if got[FAULTS as usize] == 0 {
                    assert_eq!(got, want);
                }
            }
        }
    }
}

#[test]
fn fetch_proofs_are_rebuilt_each_guest_loop_iteration() {
    for base in [0x10000, 0x13fc0] {
        let mut w = Wave {
            exec: u64::MAX,
            ..Wave::default()
        };
        w.sgpr[4] = base;
        w.sgpr[6] = 256;
        w.sgpr[7] = 4 << 15;
        let mut code = load(0, 0).to_vec();
        code.extend(load(0, 16));
        code.extend([
            0x8004_9004,
            0x8014_8114,
            0xbf0a_8314,
            0xbf85_fff8,
            0xbf81_0000,
        ]);
        let mut mem = Regions::default();
        mem.map(0x10000, support::PAGE);
        for k in 0..support::PAGE / 4 {
            mem.write(0x10000 + k * 4, &(k as u32 * 331).to_le_bytes())
                .unwrap();
        }
        let p = Program::build(&code, Kind::Shader).unwrap();
        let (want, result) = support::run_interp(w.clone(), mem.clone(), &p);
        for hints in [false, true] {
            let out = run(&code, &w, &mem, hints, 0);
            if let Err(e) = &result {
                assert_eq!(out[FAULTS as usize], support::fault_bit(e).unwrap());
            } else {
                assert_eq!(out[FAULTS as usize], 0);
                assert_eq!(out[slot(StateReg::Sgpr(4)) as usize], want.sgpr[4]);
                for r in 8..12 {
                    assert_eq!(
                        out[slot(StateReg::Vgpr(r)) as usize],
                        want.vgpr[r as usize][0]
                    );
                }
            }
        }
    }
}

#[test]
fn skipped_fetch_proofs_do_not_escape_the_vskip_arm() {
    let mut w = Wave {
        exec: u64::MAX,
        mode: 1 << 28,
        ..Wave::default()
    };
    w.sgpr[4] = 0x10000;
    w.sgpr[6] = 256;
    w.sgpr[7] = 4 << 15;
    w.vgpr[8] = [0x1234; 64];
    let mut code = load(0, 0).to_vec();
    code.extend(load(0, 16));
    code.push(0xbf81_0000);
    // Both fetches are skipped, including on an entirely missing MAP.
    for hints in [false, true] {
        let out = run(&code, &w, &Regions::default(), hints, 0);
        assert_eq!(out[FAULTS as usize], 0);
        assert_eq!(out[slot(StateReg::Vgpr(8)) as usize], 0x1234);
    }
}

#[test]
fn runtime_address_tables_snapshot_independent_families_and_stop_on_dependencies() {
    for mixed in [false, true] {
        for change in 0..3 {
            for hole in [false, true] {
                let mut w = Wave {
                    exec: u64::MAX,
                    ..Wave::default()
                };
                for slot in [4usize, 12] {
                    w.sgpr[slot] = 0x10000;
                    w.sgpr[slot + 1] = 20 << 16;
                    w.sgpr[slot + 2] = 8;
                    w.sgpr[slot + 3] = 4 | 5 << 3 | 6 << 6 | 7 << 9 | 14 << 15;
                }
                if hole {
                    w.sgpr[12] = 0x20000;
                }
                for k in 0..4 {
                    w.vgpr[k * 2].fill(k as u32);
                    // Per-component stride clamp, plus different register identities.
                    w.vgpr[k * 2 + 1].fill(if k == 1 { 16 } else { 0 });
                    w.sgpr[20 + k] = k as u32 * 4;
                }
                let mut code = Vec::new();
                for k in 0..4 {
                    if change == 1 && k == 1 {
                        code.push(0x7e04_0200 | 21); // v_mov_b32 v2, s21: new address
                    }
                    let mut fetch = load(4, 0); // typed RGBA32
                    fetch[0] |= 1 << 12; // IDXEN + OFFEN
                    let address = if change == 2 && k == 1 { 32 } else { k * 2 };
                    let slot = if mixed && k % 2 == 1 { 12 } else { 4 };
                    fetch[1] = (20 + k) << 24 | (slot / 4) << 16 | (32 + k * 4) << 8 | address;
                    code.extend(fetch);
                }
                code.push(0xbf81_0000);
                let mut mem = Regions::default();
                mem.map(0x10000, support::PAGE);
                for k in 0..128 {
                    mem.write(0x10000 + k * 4, &(k as u32 * 331).to_le_bytes())
                        .unwrap();
                }
                for hints in [false, true] {
                    let (want, reads) = run_reads(&code, &w, &mem, hints, 0, false);
                    let (got, actual) = run_reads(&code, &w, &mem, hints, 0, true);
                    assert_eq!(got[FAULTS as usize], want[FAULTS as usize]);
                    assert_eq!(
                        actual, reads,
                        "mixed={mixed} change={change} hole={hole} hints={hints}"
                    );
                    if got[FAULTS as usize] == 0 {
                        assert_eq!(got, want);
                    }
                }
                let p = Program::build(&code, Kind::Shader).unwrap();
                let (want, result) = support::run_interp(w.clone(), mem.clone(), &p);
                if result.is_ok() {
                    let (got, _) = run_reads(&code, &w, &mem, true, 0, true);
                    for r in 32..48 {
                        assert_eq!(
                            got[slot(StateReg::Vgpr(r)) as usize],
                            want.vgpr[r as usize][0]
                        );
                    }
                }
            }
        }
    }
}
