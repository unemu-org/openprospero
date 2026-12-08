// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The interpreter's memory instructions on hostile operands (port 8d: the interpreter is
//! the recompiler's oracle, so it must give a defined result, never a panic): the swizzle
//! path and the SMRD address wrap instead of overflowing, memory operands outside the
//! wave's allocation are named errors, and the test memory has the 16 KiB granularity of
//! the page table (`docs/research/port-gcn-spirv-8d.md`).

mod interp_support;

use std::collections::BTreeMap;

use interp_support::{Regions, Zeros};
use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{self, Env, InterpError, Memory, Wave};

fn run(code: &[u32], w: &mut Wave, mem: &mut dyn Memory) -> Result<(), InterpError> {
    let mut code = code.to_vec();
    code.push(0xbf81_0000); // s_endpgm
    let p = Program::build(&code, Kind::Shader).expect("builds");
    let subs = BTreeMap::new();
    let mut env = Env {
        code_va: 0x1000_0000,
        subroutines: &subs,
        memory: mem,
        images: None,
        max_instructions: 1000,
        memtime: 0,
    };
    interp::run(w, &p, &mut env).map(|_| ())
}

fn wave() -> Wave {
    Wave {
        exec: u64::MAX,
        ..Wave::default()
    }
}

fn why(r: Result<(), InterpError>) -> &'static str {
    match r {
        Err(InterpError::Unsupported { why, .. }) => why,
        r => panic!("{r:?}"),
    }
}

/// `buffer_load_dword v1, v0, s[4:7], 0 idxen` with a swizzled V# (stride 16383, index
/// stride 64, element size 16) and index 0xfffffff0: `imsb * stride` overflows 32 bits.
/// By hand (8.1.5.2, modulo 2^32): imsb = 0x3ffffff, ilsb = 48, so buffer_offset =
/// (0x3ffffff * 16383 * 64 + 48 * 16) mod 2^32 = 0xfff00340, and the address 0x1000 +
/// that = 0xfff01340 (review I5: the value there is loaded).
#[test]
fn swizzled_index_wraps() {
    let mut w = wave();
    w.sgpr[4] = 0x1000;
    w.sgpr[5] = 1 << 31 | 16383 << 16;
    w.sgpr[6] = u32::MAX;
    w.sgpr[7] = 4 << 15 | 4 << 12 | 3 << 19 | 3 << 21;
    for l in 0..64 {
        w.vgpr[0][l] = 0xffff_fff0;
    }
    let mut m = Regions::default();
    m.map(0xfff0_0000, 0x4000);
    m.write(0xfff0_1340, &0x1234_5678u32.to_le_bytes()).unwrap();
    run(&[0xe030_2000, 0x8001_0100], &mut w, &mut m).unwrap();
    assert_eq!(w.vgpr[1][0], 0x1234_5678);
}

/// Authored V# with every combination of the eight non-address bits, a real
/// high VA byte, and a nonzero stride. Both scalar and vector buffer paths
/// must load the mapped word rather than treating those bits as address.
#[test]
fn liverpool_buffer_base_ignores_padding_before_address_arithmetic() {
    const BASE: u64 = 0x2a_0001_0000;
    let mut m = Regions::default();
    m.map(BASE, 0x4000);
    m.write(BASE + 12, &0x1234_5678u32.to_le_bytes()).unwrap();
    for padding in 0..=255 {
        // LLVM gfx701: buffer_load_dword v1,v0,s[4:7],0 idxen;
        // tbuffer_load_format_x v1,v0,s[4:7],0 format:[32,uint] idxen;
        // s_buffer_load_dword s8,s[4:7],3.
        for (code, scalar) in [
            (&[0xe030_2000, 0x8001_0100][..], false),
            (&[0xea20_2000, 0x8001_0100][..], false),
            (&[0xc204_0503][..], true),
        ] {
            let mut w = wave();
            w.sgpr[4] = BASE as u32;
            w.sgpr[5] = (BASE >> 32) as u32 | padding << 8 | 4 << 16;
            w.sgpr[6] = 4;
            w.sgpr[7] = 4 << 15 | 4 << 12;
            w.vgpr[0].fill(3);
            run(code, &mut w, &mut m).unwrap();
            assert_eq!(
                if scalar { w.sgpr[8] } else { w.vgpr[1][0] },
                0x1234_5678,
                "padding={padding:#x}"
            );
        }
    }
}

#[test]
fn liverpool_buffer_range_and_unmapped_addresses_remain_errors() {
    let mut m = Regions::default();
    // A final address past 2^40 must not wrap into this mapped low page.
    m.map(0, 0x4000);
    m.write(0, &0x1234_5678u32.to_le_bytes()).unwrap();
    let mut w = wave();
    w.sgpr[4] = 0xffff_fffc;
    w.sgpr[5] = 0xff | 0xa5 << 8 | 4 << 16;
    w.sgpr[6] = 2;
    w.sgpr[7] = 4 << 15 | 4 << 12;
    w.vgpr[0].fill(1);
    assert_eq!(
        run(&[0xe030_2000, 0x8001_0100], &mut w, &mut m),
        Err(InterpError::Memory {
            offset: 0,
            va: 1 << 40,
            len: 4
        })
    );
    // Genuine descriptor OOB returns zero without attempting the unmapped read.
    w.sgpr[6] = 1;
    run(&[0xe030_2000, 0x8001_0100], &mut w, &mut m).unwrap();
    assert_eq!(w.vgpr[1][0], 0);
    // In-range descriptor but unmapped VA remains a Memory fault.
    w.sgpr[4] = 0x1_0000;
    w.sgpr[5] = 0xa5 << 8 | 4 << 16;
    w.sgpr[6] = 2;
    assert_eq!(
        run(&[0xe030_2000, 0x8001_0100], &mut w, &mut m),
        Err(InterpError::Memory {
            offset: 0,
            va: 0x1_0004,
            len: 4
        })
    );
    // Plain s_load pointers have no V# padding: do not mask them as a side
    // effect of fixing descriptor decode or the translation layer.
    m.map(0x2a_0001_0000, 0x4000);
    w.sgpr[0] = 0x1_0000;
    w.sgpr[1] = 0xa52a;
    assert_eq!(
        run(&[0xc001_0100], &mut w, &mut m),
        Err(InterpError::Memory {
            offset: 0,
            va: 0xa52a_0001_0000,
            len: 4
        })
    );
}

/// `s_load_dword s2, s[0:1], 0x3` from base 0x2000 loads the word at 0x200c (review I5);
/// from base `u64::MAX` the sum overflows 64 bits: a memory error (review A6, ASSUMED: the
/// guide gives no wrap), not a read of the wrapped address.
#[test]
fn smrd_address_wraps() {
    let mut m = Regions::default();
    m.map(0, 0x4000);
    m.write(0x200c, &0xcafe_f00du32.to_le_bytes()).unwrap();
    let mut w = wave();
    w.sgpr[0] = 0x2000;
    run(&[0xc001_0103], &mut w, &mut m).unwrap();
    assert_eq!(w.sgpr[2], 0xcafe_f00d);
    let mut w = wave();
    w.sgpr[0] = u32::MAX;
    w.sgpr[1] = u32::MAX;
    assert!(matches!(
        run(&[0xc001_0103], &mut w, &mut Zeros),
        Err(InterpError::Memory { .. })
    ));
}

/// Memory operands outside the allocation: SBASE `s[126:127]`, SRSRC `s[124:127]`, an
/// SDST past it, and VDATA past the VGPR allocation.
#[test]
fn memory_operands_outside_the_allocation() {
    let sgpr = "SGPR outside the wave's allocation";
    assert_eq!(why(run(&[0xc001_7f03], &mut wave(), &mut Zeros)), sgpr);
    assert_eq!(
        why(run(&[0xe030_2000, 0x801f_0100], &mut wave(), &mut Zeros)),
        sgpr
    );
    let mut w = wave();
    w.sgprs = 2;
    assert_eq!(why(run(&[0xc001_0103], &mut w, &mut Zeros)), sgpr);
    let mut w = wave();
    w.vgprs = 4;
    w.sgpr[7] = 4 << 15 | 4 << 12;
    w.sgpr[6] = 64;
    assert_eq!(
        why(run(&[0xe038_1000, 0x8001_0200], &mut w, &mut Zeros)),
        "VGPR outside the wave's allocation"
    );
}

/// The test memory maps whole 16 KiB pages: a region of 16 bytes makes its page readable,
/// the next page faults.
#[test]
fn test_memory_has_page_granularity() {
    let mut m = Regions::default();
    m.map(0x2000, 16);
    let mut b = [0u8; 4];
    m.read(0x3ffc, &mut b).unwrap();
    assert!(m.read(0x4000, &mut b).is_err());
    m.write(0x0, &[1]).unwrap();
}

/// A buffer instruction with no lane in EXEC does nothing, also with a V# the interpreter
/// would refuse (TYPE not a buffer): the error belongs to the lanes that run it (the
/// recompiler reports it per lane in EXEC, port 8d).
#[test]
fn buffer_instruction_without_lanes_does_nothing() {
    let mut w = Wave::default();
    w.sgpr[7] = 1 << 30; // TYPE = 1
    run(&[0xe030_2000, 0x8001_0100], &mut w, &mut Zeros).unwrap();
    let mut w = wave();
    w.sgpr[7] = 1 << 30;
    assert_eq!(
        why(run(&[0xe030_2000, 0x8001_0100], &mut w, &mut Zeros)),
        "resource TYPE is not a buffer"
    );
}

/// Review I1: MIMG resource and sampler SGPRs past the file: `image_load v[1:4], v0,
/// s[124:131]` and `image_sample v[1:4], v0, s[8:15], s[124:127]`.
#[test]
fn mimg_operands_outside_the_allocation() {
    let sgpr = "SGPR outside the wave's allocation";
    assert_eq!(
        why(run(&[0xf000_0f00, 0x001f_0100], &mut wave(), &mut Zeros)),
        sgpr
    );
    assert_eq!(
        why(run(&[0xf080_0f00, 0x03e2_0100], &mut wave(), &mut Zeros)),
        sgpr
    );
    let mut w = wave();
    w.vgprs = 3;
    assert_eq!(
        why(run(&[0xf000_0f00, 0x0002_0100], &mut w, &mut Zeros)),
        "VGPR outside the wave's allocation"
    );
}

/// Review I2: DS operands outside the VGPR allocation (`ds_read_b32 v5, v0`,
/// `ds_write_b32 v0, v9` with 4 VGPRs).
#[test]
fn ds_operands_outside_the_allocation() {
    for code in [[0xd8d8_0000u32, 0x0500_0000], [0xd834_0000, 0x0000_0900]] {
        let mut w = wave();
        w.vgprs = 4;
        w.lds = vec![0; 1024];
        w.m0 = u32::MAX;
        assert_eq!(
            why(run(&code, &mut w, &mut Zeros)),
            "VGPR outside the wave's allocation"
        );
    }
}

/// Review I3: `buffer_load_dwordx2 v[2:3], v0, s[4:7], 0 offen` with v0 = 0xfffffffc: the
/// second dword's offset wraps (as the address arithmetic, modulo 2^32). Review round 2,
/// T1: the first dword (offset 0xfffffffc, past num_records = 0xffffffff) is not loaded,
/// the second (offset 0) is the word at the V# base.
#[test]
fn dword_offsets_wrap() {
    let mut w = wave();
    w.sgpr[4] = 0x1_0000;
    w.sgpr[6] = u32::MAX;
    w.sgpr[7] = 4 << 15 | 4 << 12;
    for l in 0..64 {
        w.vgpr[0][l] = 0xffff_fffc;
        w.vgpr[2][l] = 0x5555_5555;
    }
    let mut m = Regions::default();
    m.map(0x1_0000, 0x4000);
    m.map(0x1_0000 + 0xffff_c000, 0x4000);
    m.write(0x1_0000, &0x0bad_cafeu32.to_le_bytes()).unwrap();
    m.write(0x1_0000 + 0xffff_fffc, &0x1111_2222u32.to_le_bytes())
        .unwrap();
    run(&[0xe034_1000, 0x8001_0200], &mut w, &mut m).unwrap();
    for l in 0..64 {
        assert_eq!((w.vgpr[2][l], w.vgpr[3][l]), (0, 0x0bad_cafe), "lane {l}");
    }
}

/// Review I4: SOFFSET outside the allocation is a named error also with EXEC = 0
/// (`buffer_load_dword v1, v0, s[4:7], s50 offen`, 40 SGPRs).
#[test]
fn soffset_outside_the_allocation_with_no_lane() {
    let mut w = Wave {
        sgprs: 40,
        ..Wave::default()
    };
    assert_eq!(
        why(run(&[0xe030_1000, 0x3201_0100], &mut w, &mut Zeros)),
        "SGPR outside the wave's allocation"
    );
}

// Review round 2 of port 8d (research note, "Coordinator review, round 2").

/// I1: `v_interp_mov_f32 v1, <selector 98>, attr3.y` (words c8060d62) with 8 VGPRs and the
/// VGPR file cut to them: the selector is refused before any lane, and VSRC is never read
/// as a VGPR (before the fix: a panic, index 98 of 8).
#[test]
fn interp_mov_selector_is_checked_before_vsrc_is_read() {
    let mut w = wave();
    w.vgprs = 8;
    w.vgpr.truncate(8);
    w.lds = vec![0; 65536];
    assert_eq!(
        why(run(&[0xc806_0d62], &mut w, &mut Zeros)),
        "v_interp_mov selector 3"
    );
}

/// I1: `v_movrelsd_b32 v1, v2` with an empty VGPR file: an out-of-range source reads VGPR0,
/// which does not exist (before the fix: a panic).
#[test]
fn vmovrel_with_no_vgprs_is_an_error() {
    let mut w = wave();
    w.vgpr.clear();
    assert_eq!(
        why(run(&[0x7e02_8902], &mut w, &mut Zeros)),
        "VGPR outside the wave's allocation"
    );
}

/// I2: `ds_max_rtn_f64 v[7:8], v0, v[2:3]` with 8 VGPRs: the f64 destination pair ends past
/// the allocation (before the fix: counted as one VGPR, and the opcode was reached).
#[test]
fn ds_f64_operands_are_two_vgprs() {
    let mut w = wave();
    w.vgprs = 8;
    w.lds = vec![0; 1024];
    w.m0 = u32::MAX;
    assert_eq!(
        why(run(&[0xd9cc_0000, 0x0700_0200], &mut w, &mut Zeros)),
        "VGPR outside the wave's allocation"
    );
}

/// B5: `s_buffer_load_dword m0`, `s_buffer_load_dword vcc_hi, s[4:7], 1`, and
/// `s_buffer_load_dwordx2 vcc` / `exec` with num_records 4: out-of-range
/// dwords return zero without accessing memory, whatever SDST is.
#[test]
fn scalar_buffer_loads_to_special_registers_are_range_checked() {
    let mut m = Regions::default();
    m.map(0x1_0000, 0x4000);
    m.write(0x1_0000, &0x1111_1111u32.to_le_bytes()).unwrap();
    m.write(0x1_0004, &0x2222_2222u32.to_le_bytes()).unwrap();
    let mut w = wave();
    w.sgpr[4] = 0x1_0000;
    w.sgpr[6] = 4;
    w.sgpr[7] = 4 << 15 | 4 << 12;
    w.m0 = 0xaaaa_aaaa;
    w.vcc = 0xcccc_cccc_dddd_dddd;
    // num_records 4: dword 0 in range, dword 1 not.
    let mut a = w.clone();
    run(&[0xc275_0500], &mut a, &mut m).unwrap();
    assert_eq!(a.vcc, 0x1111_1111);
    let mut a = w.clone();
    run(&[0xc27f_0500], &mut a, &mut m).unwrap();
    assert_eq!(a.exec, 0x1111_1111);
    let mut a = w.clone();
    run(&[0xc235_8501], &mut a, &mut m).unwrap();
    assert_eq!(a.vcc, 0xdddd_dddd);
    // num_records 0: nothing is loaded.
    let mut a = w.clone();
    a.sgpr[6] = 0;
    run(&[0xc23e_0500], &mut a, &mut m).unwrap();
    assert_eq!(a.m0, 0);
    a.sgpr[6] = 4;
    run(&[0xc23e_0500], &mut a, &mut m).unwrap();
    assert_eq!(a.m0, 0x1111_1111);
}

#[test]
fn every_scalar_buffer_width_zero_fills_without_reading_clamped_memory() {
    struct OneWord;
    impl Memory for OneWord {
        fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), interp::MemFault> {
            assert_eq!((va, out.len()), (0x10000, 4), "OOB must not access memory");
            out.copy_from_slice(&0x12345678u32.to_le_bytes());
            Ok(())
        }
        fn write(&mut self, _: u64, _: &[u8]) -> Result<(), interp::MemFault> {
            panic!("load must not write memory")
        }
    }
    for (opcode, width) in [(8, 1), (9, 2), (10, 4), (11, 8), (12, 16)] {
        for records in [0, 4] {
            let mut w = wave();
            w.sgpr[0] = 0x10000;
            w.sgpr[2] = records;
            w.sgpr[16..16 + width].fill(0xdeadbeef);
            run(
                &[0xc0000100 | opcode << 22 | 16 << 15],
                &mut w,
                &mut OneWord,
            )
            .unwrap();
            for k in 0..width {
                assert_eq!(
                    w.sgpr[16 + k],
                    if k == 0 && records != 0 {
                        0x12345678
                    } else {
                        0
                    }
                );
            }
        }
    }
}
