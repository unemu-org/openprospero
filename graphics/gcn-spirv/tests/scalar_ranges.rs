// SPDX-License-Identifier: BSD-2-Clause
//! Execute actual emitted ranges on the CPU and compare with gcn::interp.
//! Vulkan differentials continue to cover the same lowering independently.
#[path = "support/spirv_cpu.rs"]
mod spirv_cpu;
mod support;
use opgpu_gcn::{
    cfg::{Kind, Program},
    interp::{Memory, Wave},
    opcodes,
};
use opgpu_gcn_spirv::{abi::Fault, compile_with, StateReg};
use spirv_cpu::Cpu;
use support::{
    state_abi::{slot, StateAbi, FAULTS, OUT_REC},
    Regions,
};

fn load(n: u32, bounded: bool, dst: u32, off: u32) -> u32 {
    let name = format!(
        "s_{}load_dword{}",
        if bounded { "buffer_" } else { "" },
        if n == 1 {
            String::new()
        } else {
            format!("x{n}")
        }
    );
    let op = opcodes::SMRD
        .iter()
        .find(|(_, name_)| *name_ == name)
        .unwrap()
        .0 as u32;
    0xc000_0000 | op << 22 | dst << 15 | 2 << 9 | 1 << 8 | off
}
fn run(code: &[u32], wave: &Wave, mem: &Regions, block_reads: bool) -> (Cpu, Vec<u32>, StateAbi) {
    let p = Program::build(code, Kind::Shader).unwrap();
    let mut abi = StateAbi::for_wave(wave);
    abi.block_reads = block_reads;
    let words = compile_with(&p, &mut abi, &support::options()).unwrap();
    support::spirv_val("scalar_ranges", &words).unwrap();
    let mut cpu = Cpu::new(&words);
    let (input, lds) = support::inputs(wave);
    cpu.binding(0, &input);
    cpu.binding(1, &lds);
    let output = cpu.binding(2, &vec![0; OUT_REC as usize]);
    let image = support::MemImage::new(mem);
    let mut data = image.words.clone();
    image.fix()(0x1000_0000, &mut data);
    cpu.binding(3, &data);
    cpu.memory.push((0x1000_0000, data));
    cpu.run();
    let out = (0..OUT_REC as usize)
        .map(|k| cpu.variables[&output].at(&[0, k]).int() as u32)
        .collect();
    (cpu, out, abi)
}

#[test]
fn scalar_ranges_match_interpreter_for_bounds_holes_and_early_ends() {
    for n in [2, 4, 8, 16] {
        for bounded in [false, true] {
            for block_reads in [false, true] {
                // Full, partially clamped, entirely clamped, first/late hole,
                // cross-page contiguous mappings, and a descriptor loaded over
                // its own source registers. No cached proof survives an instruction.
                for (base, records, pages) in [
                    (0x10000, 256, 1),
                    (0x10000, 6, 1),
                    (0x10000, 0, 0),
                    (0x10000, 256, 0),
                    (0x13ffc, 256, 1),
                    (0x13ffc, 256, 2),
                ] {
                    let mut w = Wave {
                        exec: u64::MAX,
                        ..Wave::default()
                    };
                    w.sgpr[4] = base;
                    w.sgpr[6] = records;
                    for k in 8..24 {
                        w.sgpr[k] = 0x1234_0000 + k as u32;
                    }
                    let mut mem = Regions::default();
                    for page in 0..pages {
                        mem.map(0x10000 + page * support::PAGE, support::PAGE);
                    }
                    for offset in 0..pages * support::PAGE / 4 {
                        mem.write(
                            0x10000 + offset * 4,
                            &(0x3f00_0000 + offset as u32).to_le_bytes(),
                        )
                        .unwrap();
                    }
                    // The early end must prevent a later unmapped load from
                    // publishing a fault or consuming an unexecuted range.
                    let code = [
                        load(n, bounded, 8, 0),
                        0xbf81_0000,
                        load(n, bounded, 24, 240),
                        0xbf81_0000,
                    ];
                    let p = Program::build(&code, Kind::Shader).unwrap();
                    let (want, result) = support::run_interp(w.clone(), mem.clone(), &p);
                    let (_, out, _) = run(&code, &w, &mem, block_reads);
                    match result {
                        Ok(_) => {
                            assert_eq!(out[FAULTS as usize], 0);
                            for r in support::state_abi::all_regs() {
                                assert_eq!(out[slot(r) as usize], support::reg_value(&want, r, 0), "{r:?}: n={n} bounded={bounded} fast={block_reads} base={base:x} records={records}");
                            }
                        }
                        Err(e) => assert_eq!(
                            out[FAULTS as usize],
                            support::fault_bit(&e).unwrap(),
                            "{e:?}"
                        ),
                    }
                }
            }
        }
    }
}

#[test]
fn descriptor_rewrite_and_register_offsets_get_fresh_range_proofs() {
    let mut w = Wave {
        exec: u64::MAX,
        ..Wave::default()
    };
    w.sgpr[4] = 0x10000;
    w.sgpr[6] = 64;
    let mut mem = Regions::default();
    mem.map(0x10000, support::PAGE);
    mem.write(0x10000, &0x20000u32.to_le_bytes()).unwrap();
    mem.write(0x10008, &64u32.to_le_bytes()).unwrap();
    // First load replaces V#. Next range must use its new unmapped base.
    let code = [load(4, true, 4, 0), load(4, true, 8, 0), 0xbf81_0000];
    for hints in [false, true] {
        let (_, out, _) = run(&code, &w, &mem, hints);
        assert_eq!(out[FAULTS as usize], Fault::Memory.bit());
    }
    // SGPR byte offset is captured afresh for each instruction too.
    w.sgpr[0] = 4;
    let code = [load(4, true, 8, 0) & !0x1ff, 0xbf81_0000];
    let p = Program::build(&code, Kind::Shader).unwrap();
    let (want, result) = support::run_interp(w.clone(), mem.clone(), &p);
    result.unwrap();
    let (_, out, _) = run(&code, &w, &mem, true);
    for k in 8..12 {
        assert_eq!(out[slot(StateReg::Sgpr(k)) as usize], want.sgpr[k as usize]);
    }
}

#[test]
fn scalar_range_near_u64_wrap_faults_before_reading_the_wrapped_word() {
    let mut w = Wave {
        exec: u64::MAX,
        ..Wave::default()
    };
    w.sgpr[4] = 0xffff_fffc;
    w.sgpr[5] = u32::MAX;
    let code = [load(2, false, 8, 0), 0xbf81_0000];
    let p = Program::build(&code, Kind::Shader).unwrap();
    let (_, want) = support::run_interp(w.clone(), Regions::default(), &p);
    assert_eq!(
        support::fault_bit(&want.unwrap_err()),
        Some(Fault::Memory.bit())
    );
    for hints in [false, true] {
        let (_, out, _) = run(&code, &w, &Regions::default(), hints);
        assert_eq!(out[FAULTS as usize], Fault::Memory.bit());
    }
}

#[test]
#[ignore = "requires Vulkan with shaderInt64 and buffer device addresses; scalar range fast/slow differential"]
fn scalar_range_fast_and_slow_paths_agree_on_gpu() {
    let vk = support::gpu();
    for n in [2, 4, 8, 16] {
        for (base, records, mapped) in [
            (0x10000, 256, true),
            (0x10000, 6, true),
            (0x10000, 256, false),
            (0x13ffc, 256, true),
        ] {
            let mut w = Wave {
                exec: u64::MAX,
                ..Wave::default()
            };
            w.sgpr[4] = base;
            w.sgpr[6] = records;
            for k in 8..24 {
                w.sgpr[k] = 0x1234_0000 + k as u32;
            }
            let mut mem = Regions::default();
            if mapped {
                mem.map(0x10000, support::PAGE);
            }
            let code = [load(n, true, 8, 0), 0xbf81_0000];
            let p = Program::build(&code, Kind::Shader).unwrap();
            let (want, result) = support::run_interp(w.clone(), mem.clone(), &p);
            for block_reads in [false, true] {
                let mut abi = StateAbi::for_wave(&w);
                abi.block_reads = block_reads;
                let words = compile_with(&p, &mut abi, &support::options()).unwrap();
                support::spirv_val("scalar_range_gpu", &words).unwrap();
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
