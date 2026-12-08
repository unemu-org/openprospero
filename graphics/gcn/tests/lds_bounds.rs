// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! CI ISA 3.6.1, 9.4, 10.3 and table 12.7: bounds apply to one value, or
//! independently to each of two addressed values. Literal opcodes and answers below
//! deliberately do not use the interpreter's form/width/atomic classification.
//! Non-multiple write limits are undefined by 3.6.1; whole-value discard is our
//! deterministic policy for them, tested alongside the ISA-defined cases.

mod interp_support;

use std::collections::BTreeMap;

use interp_support::Zeros;
use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{self, Env, InterpError, Wave};
use opgpu_gcn::Format;

const DATA0: [u32; 4] = [11, 22, 33, 44];
const DATA1: [u32; 2] = [77, 88];
const OLD0: [u32; 4] = [0x807f_80f1, 0xdead_beef, 0x1122_3344, 0x5566_7788];
const OLD1: [u32; 2] = [0xabcd_ef98, 0x7654_3210];

fn run(op: u16, offsets: [u8; 2], gds: bool, w: &mut Wave) -> Result<(), InterpError> {
    // DS encoding (CI 12.7): ADDR=v0, DATA0=v[4:7], DATA1=v[8:9], VDST=v[12:15].
    let code = [
        0xd800_0000
            | u32::from(op) << 18
            | u32::from(gds) << 17
            | u32::from(offsets[0])
            | u32::from(offsets[1]) << 8,
        0x0c08_0400,
        0xbf81_0000,
    ];
    let p = Program::build(&code, Kind::Shader).unwrap();
    let subs = BTreeMap::new();
    interp::run(
        w,
        &p,
        &mut Env {
            code_va: 0,
            subroutines: &subs,
            memory: &mut Zeros,
            images: None,
            max_instructions: 10,
            memtime: 0,
        },
    )
    .map(|_| ())
}

fn wave(m0: u32, allocation: usize, base: u32) -> Wave {
    let mut w = Wave {
        exec: 1,
        m0,
        lds: vec![0xa5; allocation],
        ..Wave::default()
    };
    for r in &mut w.vgpr {
        r.fill(99);
    }
    w.vgpr[0][0] = base;
    for (r, value) in DATA0.into_iter().enumerate() {
        w.vgpr[4 + r][0] = value;
    }
    for (r, value) in DATA1.into_iter().enumerate() {
        w.vgpr[8 + r][0] = value;
    }
    w
}

// Test setup can seed a physically truncated value. Expected writes only call this
// with a complete value; no expected result is inferred from M0 or the allocation.
fn seed(lds: &mut [u8], at: usize, words: &[u32], bytes: usize) {
    for (k, byte) in words
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .take(bytes)
        .enumerate()
    {
        if let Some(dst) = lds.get_mut(at + k) {
            *dst = byte;
        }
    }
}

#[test]
fn review2_wide_writes_discard_the_in_range_prefix() {
    for op in [222, 223] {
        let mut w = wave(8, 512, 0);
        let before = w.lds.clone();
        run(op, [0, 0], false, &mut w).unwrap();
        assert_eq!(w.lds, before, "{}", Format::Ds.name(op).unwrap());
    }
}

#[derive(Clone, Copy)]
enum Action {
    Read(&'static [u32]),
    Write,
    // Known new memory value with old=7, DATA0=11, DATA1=77; whether old is returned.
    Atomic(u32, bool),
    Exchange,
}

#[derive(Clone, Copy)]
struct Form {
    op: u16,
    bytes: usize,
    // Zero for a single value; otherwise the distance between adjacent offset units.
    stride: usize,
    action: Action,
}

use Action::{Atomic, Exchange, Read, Write};

// Every admitted memory opcode, independently transcribed from CI table 12.7.
// Tuples: (opcode, value bytes, offset stride (0=single), known answer/action).
const FORMS: &[(u16, usize, usize, Action)] = &[
    (0, 4, 0, Atomic(18, false)),
    (1, 4, 0, Atomic(0xffff_fffc, false)),
    (2, 4, 0, Atomic(4, false)),
    (3, 4, 0, Atomic(8, false)),
    (4, 4, 0, Atomic(6, false)),
    (5, 4, 0, Atomic(7, false)),
    (6, 4, 0, Atomic(11, false)),
    (7, 4, 0, Atomic(7, false)),
    (8, 4, 0, Atomic(11, false)),
    (9, 4, 0, Atomic(3, false)),
    (10, 4, 0, Atomic(15, false)),
    (11, 4, 0, Atomic(12, false)),
    (12, 4, 0, Atomic(77, false)),
    (13, 4, 0, Write),
    (14, 4, 4, Write),
    (15, 4, 256, Write),
    (16, 4, 0, Atomic(7, false)), // CMPST miss; hit and zero-compare tested below.
    (30, 1, 0, Write),
    (31, 2, 0, Write),
    (32, 4, 0, Atomic(18, true)),
    (33, 4, 0, Atomic(0xffff_fffc, true)),
    (34, 4, 0, Atomic(4, true)),
    (35, 4, 0, Atomic(8, true)),
    (36, 4, 0, Atomic(6, true)),
    (37, 4, 0, Atomic(7, true)),
    (38, 4, 0, Atomic(11, true)),
    (39, 4, 0, Atomic(7, true)),
    (40, 4, 0, Atomic(11, true)),
    (41, 4, 0, Atomic(3, true)),
    (42, 4, 0, Atomic(15, true)),
    (43, 4, 0, Atomic(12, true)),
    (44, 4, 0, Atomic(77, true)),
    (45, 4, 0, Atomic(11, true)),
    (46, 4, 4, Exchange),
    (47, 4, 256, Exchange),
    (48, 4, 0, Atomic(7, true)),
    (52, 4, 0, Atomic(84, true)),
    (54, 4, 0, Read(&[0x807f_80f1])),
    (55, 4, 4, Read(&[])),
    (56, 4, 256, Read(&[])),
    (57, 1, 0, Read(&[0xffff_fff1])),
    (58, 1, 0, Read(&[0xf1])),
    (59, 2, 0, Read(&[0xffff_80f1])),
    (60, 2, 0, Read(&[0x80f1])),
    (77, 8, 0, Write),
    (78, 8, 8, Write),
    (79, 8, 512, Write),
    (118, 8, 0, Read(&[0x807f_80f1, 0xdead_beef])),
    (119, 8, 8, Read(&[])),
    (120, 8, 512, Read(&[])),
    (222, 12, 0, Write),
    (223, 16, 0, Write),
    (254, 12, 0, Read(&[0x807f_80f1, 0xdead_beef, 0x1122_3344])),
    (255, 16, 0, Read(&OLD0)),
];

fn forms() -> impl Iterator<Item = Form> {
    FORMS.iter().map(|&(op, bytes, stride, action)| Form {
        op,
        bytes,
        stride,
        action,
    })
}

// Check every byte of LDS and every VGPR/lane, including inactive lanes, sources and
// adjacent destinations. The validity bits are explicit test inputs.
fn check(form: Form, mut w: Wave, offsets: [u8; 2], addresses: &[usize], valid: &[bool]) {
    for (k, &at) in addresses.iter().enumerate() {
        let old: &[u32] = if matches!(form.action, Atomic(..)) {
            &[7]
        } else if k == 0 {
            &OLD0
        } else {
            &OLD1
        };
        seed(&mut w.lds, at, old, form.bytes);
    }
    let mut expected_lds = w.lds.clone();
    let mut expected_vgpr = w.vgpr.clone();
    for (k, (&at, &in_range)) in addresses.iter().zip(valid).enumerate() {
        match form.action {
            Write => {
                if in_range {
                    seed(
                        &mut expected_lds,
                        at,
                        if k == 0 { &DATA0 } else { &DATA1 },
                        form.bytes,
                    );
                }
            }
            Read(answer) => {
                let answer = if form.stride == 0 {
                    answer
                } else if k == 0 {
                    &OLD0[..form.bytes / 4]
                } else {
                    &OLD1[..form.bytes / 4]
                };
                for (j, &x) in answer.iter().enumerate() {
                    expected_vgpr[12 + k * (form.bytes / 4) + j][0] = if in_range { x } else { 0 };
                }
            }
            Exchange => {
                if in_range {
                    seed(
                        &mut expected_lds,
                        at,
                        if k == 0 { &DATA0 } else { &DATA1 },
                        4,
                    );
                }
                expected_vgpr[12 + k][0] = if in_range {
                    if k == 0 {
                        OLD0[0]
                    } else {
                        OLD1[0]
                    }
                } else {
                    0
                };
            }
            Atomic(new, rtn) => {
                if in_range {
                    seed(&mut expected_lds, at, &[new], 4);
                }
                if rtn {
                    expected_vgpr[12][0] = if in_range { 7 } else { 0 };
                }
            }
        }
    }
    let context = format!(
        "{} M0={:#x} LDS_SIZE={} base={:#x} offsets={offsets:?} valid={valid:?}",
        Format::Ds.name(form.op).unwrap(),
        w.m0,
        w.lds.len(),
        w.vgpr[0][0]
    );
    run(form.op, offsets, false, &mut w).unwrap_or_else(|e| panic!("{context}: {e:?}"));
    assert_eq!(w.lds, expected_lds, "{context}");
    assert_eq!(w.vgpr, expected_vgpr, "{context}");
}

#[test]
fn every_single_value_form_at_m0_and_lds_size_edges() {
    for form in forms().filter(|f| f.stride == 0) {
        let n = form.bytes;
        for (limit, valid) in [
            (0, false),
            (16, false),
            (16 + n - 1, false),
            (16 + n, true),
            (512, true),
        ] {
            // M0 clamps an otherwise fully populated 512-byte allocation.
            check(form, wave(limit as u32, 512, 0), [16, 0], &[16], &[valid]);
            // LDS_SIZE clamps an unrestricted M0 (also exercises empty/truncated LDS).
            check(form, wave(u32::MAX, limit, 0), [16, 0], &[16], &[valid]);
        }
        // Every possible partial prefix, including cuts between and within dwords.
        for prefix in 1..n {
            check(
                form,
                wave((16 + prefix) as u32, 512, 0),
                [16, 0],
                &[16],
                &[false],
            );
            check(
                form,
                wave(u32::MAX, 16 + prefix, 0),
                [16, 0],
                &[16],
                &[false],
            );
        }
        for (base, offsets, at) in [
            (16, [0, 0], 16),
            (0, [0, 1], 256),           // Single forms concatenate OFFSET1:OFFSET0.
            (0xffff_fff0, [32, 0], 16), // Effective address wraps before clamping.
        ] {
            for (limit, valid) in [(at + n - 1, false), (at + n, true)] {
                check(
                    form,
                    wave(limit as u32, 512, base),
                    offsets,
                    &[at],
                    &[valid],
                );
                check(form, wave(u32::MAX, limit, base), offsets, &[at], &[valid]);
            }
        }
        // High M0 bits must not enlarge the size field, including a zero low field.
        check(form, wave(0xfffe_0000, 512, 0), [16, 0], &[16], &[false]);
        check(
            form,
            wave(0xfffe_0000 | (16 + n) as u32, 512, 0),
            [16, 0],
            &[16],
            &[true],
        );
        // Last aligned values in real LDS allocations, including M0's 17th size bit.
        for size in [512, 65536] {
            let last = size - if n == 12 { 16 } else { n };
            check(
                form,
                wave(size as u32, size, last as u32),
                [0, 0],
                &[last],
                &[true],
            );
            check(
                form,
                wave(u32::MAX, size, size as u32),
                [0, 0],
                &[size],
                &[false],
            );
        }
        check(
            form,
            wave(u32::MAX, 512, 0xffff_fff0),
            [0, 0],
            &[0xffff_fff0],
            &[false],
        );
    }
}

#[test]
fn every_pair_form_clamps_each_value_independently_in_both_orders() {
    for form in forms().filter(|f| f.stride != 0) {
        let (n, stride) = (form.bytes, form.stride);
        // A nonzero base and offsets with a hole catch contiguous-span checks. Reverse
        // the offsets too: an out-of-range first value must not suppress a valid second.
        for (limit, valid) in [
            (0, [false, false]),
            (16 + stride, [false, false]),
            (16 + stride + n - 1, [false, false]),
            (16 + stride + n, [true, false]),
            (16 + 3 * stride, [true, false]),
            (16 + 3 * stride + n - 1, [true, false]),
            (16 + 3 * stride + n, [true, true]),
        ] {
            for reverse in [false, true] {
                let (offsets, addresses, valid) = if reverse {
                    ([3, 1], [16 + 3 * stride, 16 + stride], [valid[1], valid[0]])
                } else {
                    ([1, 3], [16 + stride, 16 + 3 * stride], valid)
                };
                check(
                    form,
                    wave(limit as u32, 2048, 16),
                    offsets,
                    &addresses,
                    &valid,
                );
                check(form, wave(u32::MAX, limit, 16), offsets, &addresses, &valid);
            }
        }
        // Check every partial prefix in either addressed value and either offset order.
        for prefix in 1..n {
            for (limit, valid) in [
                (16 + stride + prefix, [false, false]),
                (16 + 3 * stride + prefix, [true, false]),
            ] {
                for reverse in [false, true] {
                    let (offsets, addresses, valid) = if reverse {
                        ([3, 1], [16 + 3 * stride, 16 + stride], [valid[1], valid[0]])
                    } else {
                        ([1, 3], [16 + stride, 16 + 3 * stride], valid)
                    };
                    check(
                        form,
                        wave(limit as u32, 2048, 16),
                        offsets,
                        &addresses,
                        &valid,
                    );
                    check(form, wave(u32::MAX, limit, 16), offsets, &addresses, &valid);
                }
            }
        }
        // Even ST64 offsets wrap each address separately, before clamping. The first
        // address is huge/out, while the second wraps to a completely in-range value.
        let base = 0u32.wrapping_sub(stride as u32);
        check(
            form,
            wave(u32::MAX, 512, base),
            [0, 1],
            &[base as usize, 0],
            &[false, true],
        );
        // Last value ends exactly at the physical allocation (512 bytes and 64 KiB).
        for size in [512, 65536] {
            let base = size - n;
            check(
                form,
                wave(size as u32, size, base as u32),
                [0, 1],
                &[base, base + stride],
                &[true, false],
            );
        }
        check(
            form,
            wave(0xfffe_0000, 2048, 16),
            [1, 3],
            &[16 + stride, 16 + 3 * stride],
            &[false, false],
        );
    }
}

#[test]
fn cmpst_hit_miss_and_zero_compare_cannot_write_a_partial_value() {
    for op in [16, 48] {
        for (old, compare, new) in [(11, 11, 77), (5, 11, 5), (0, 0, 77)] {
            for (limit, valid) in [
                (16, false),
                (17, false),
                (18, false),
                (19, false),
                (20, true),
            ] {
                for allocation_bounds in [false, true] {
                    let mut w = if allocation_bounds {
                        wave(u32::MAX, limit, 16)
                    } else {
                        wave(limit as u32, 512, 16)
                    };
                    w.vgpr[4][0] = compare;
                    seed(&mut w.lds, 16, &[old], 4);
                    let mut expected_lds = w.lds.clone();
                    let mut expected_vgpr = w.vgpr.clone();
                    if valid {
                        seed(&mut expected_lds, 16, &[new], 4);
                    }
                    if op == 48 {
                        expected_vgpr[12][0] = if valid { old } else { 0 };
                    }
                    run(op, [0, 0], false, &mut w).unwrap();
                    assert_eq!(w.lds, expected_lds, "CMPST op={op} old={old} limit={limit}");
                    assert_eq!(w.vgpr, expected_vgpr);
                }
            }
        }
    }
}

#[test]
fn equal_pair_offsets_use_only_data0_or_are_named_errors() {
    for form in forms().filter(|f| f.stride != 0) {
        let at = 16 + form.stride;
        for exec in [0, 1] {
            for (limit, valid) in [
                (at, false),
                (at + form.bytes - 1, false),
                (at + form.bytes, true),
            ] {
                for allocation_bounds in [false, true] {
                    let mut w = if allocation_bounds {
                        wave(u32::MAX, limit, 16)
                    } else {
                        wave(limit as u32, 2048, 16)
                    };
                    w.exec = exec;
                    let mut expected_lds = w.lds.clone();
                    let expected_vgpr = w.vgpr.clone();
                    let result = run(form.op, [1, 1], false, &mut w);
                    if matches!(form.action, Write) {
                        result.unwrap();
                        if valid && exec != 0 {
                            seed(&mut expected_lds, at, &DATA0, form.bytes);
                        }
                    } else {
                        assert!(matches!(result, Err(InterpError::Unsupported {
                            why: "DS read2/wrxchg2 with equal offsets (destinations not defined)", ..
                        })), "{}: {result:?}", Format::Ds.name(form.op).unwrap());
                    }
                    assert_eq!(w.lds, expected_lds);
                    assert_eq!(w.vgpr, expected_vgpr);
                }
            }
        }
    }
}

#[test]
fn inactive_lanes_and_misaligned_forms_never_modify_lds_or_destinations() {
    for form in forms() {
        for limit in [0, 512] {
            let mut w = wave(limit, 512, 1);
            w.exec = 0;
            let before = w.clone();
            run(form.op, [0, 1], false, &mut w).unwrap();
            assert_eq!(w.lds, before.lds);
            assert_eq!(w.vgpr, before.vgpr);
            if form.bytes > 1 {
                w.exec = 1;
                let result = run(form.op, [0, 1], false, &mut w);
                assert!(
                    matches!(
                        result,
                        Err(InterpError::Unsupported {
                            why: "misaligned LDS address (memory violation, guide 3.11)",
                            ..
                        })
                    ),
                    "{}: {result:?}",
                    Format::Ds.name(form.op).unwrap()
                );
                assert_eq!(w.lds, before.lds);
                assert_eq!(w.vgpr, before.vgpr);
            }
        }
    }
}

#[test]
fn every_other_ds_form_is_refused_before_any_lane_or_memory_access() {
    let mut refused = 0;
    for &(op, name) in Format::Ds.table() {
        let memory = forms().any(|f| f.op == op);
        // These are the only nonmemory DS forms supported by the interpreter.
        if !memory && !matches!(op, 20 | 53) {
            refused += 1;
        }
        for exec in [0, 1] {
            for gds in [false, true] {
                if memory && !gds {
                    continue; // The memory forms are exercised by the edge matrices above.
                }
                let mut w = wave(0, 0, 0xffff_ffff);
                w.exec = exec;
                let before = w.clone();
                let result = run(op, [0, 1], gds, &mut w);
                if gds || (!memory && !matches!(op, 20 | 53)) {
                    assert!(
                        matches!(
                            result,
                            Err(InterpError::Unsupported { .. } | InterpError::Unimplemented { .. })
                        ),
                        "{name} exec={exec} gds={gds}: {result:?}"
                    );
                    assert_eq!(w.vgpr, before.vgpr);
                } else if op == 20 || exec == 0 {
                    result.unwrap();
                    assert_eq!(w.vgpr, before.vgpr);
                } else if op == 53 {
                    // SWIZZLE has no memory access, even with no LDS/M0 and bad ADDR.
                    result.unwrap();
                }
                assert_eq!(w.lds, before.lds);
            }
        }
    }
    assert_eq!(FORMS.len(), 54);
    assert_eq!(refused, 84); // Accounts for all 140 decoded DS opcodes.
}
