// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! S35 batches 8a/8b: LDS and workgroup barriers on the graphics-queue compute path.
//! Authored gfx701 kernels in tests/support/lds/*.s, encoded by LLVM 21 llvm-mc
//! (.inc next to each), never extracted from a title. Expected values come from the
//! CI ISA text, written out here, not from the interpreter. No Vulkan or unemups4.
use opgpu_pm4::{header::pkt3, opcode as op, words::to_bytes};
use opgpu_runtime::{draw::DrawEngine, *};

const IB: u64 = 0x10000;
const CODE: u64 = 0x20000;
const DATA: u64 = 0x30000;
const INPUT: u64 = DATA + 0x1000;
const LABEL: u64 = 0x60000;
const POISON: u32 = 0xa5a5a5a5;

// COMPUTE_PGM_RSRC2 fields (Mesa gfx7.json).
const TGID_X: u32 = 1 << 7;
const TIDIG_XY: u32 = 1 << 11;
const fn lds_size(units: u32) -> u32 {
    units << 15
}

#[derive(Default)]
struct Capture {
    events: Vec<Event>,
}
impl Sink for Capture {
    fn event(&mut self, e: Event) {
        self.events.push(e);
    }
    fn log(&mut self, _: Log) {}
}
struct Time;
impl clock::Clock for Time {
    fn elapsed_ns(&mut self) -> u128 {
        0
    }
}
fn packet(words: &mut Vec<u32>, op: u8, body: &[u32]) {
    words.push(pkt3(op, (body.len() - 1) as u16, false) | 2);
    words.extend(body);
}
fn sh(words: &mut Vec<u32>, index: u32, values: &[u32]) {
    let mut body = vec![index - 0x2c00];
    body.extend(values);
    packet(words, op::SET_SH_REG, &body);
}
fn descriptor(va: u64, stride: u32, records: u32) -> [u32; 4] {
    [
        va as u32,
        (va >> 32) as u32 | stride << 16,
        records,
        0x24fac,
    ]
}
/// A launch with 16 VGPRs and 24 SGPRs, nearest-even, IEEE off.
fn launch(threads: [u32; 3], users: &[u32], rsrc2: u32, grid: [u32; 3]) -> Vec<u32> {
    let mut w = Vec::new();
    sh(&mut w, 0x2e07, &threads);
    sh(&mut w, 0x2e0c, &[(CODE >> 8) as u32, (CODE >> 40) as u32]);
    sh(
        &mut w,
        0x2e12,
        &[3 | 2 << 6, (users.len() as u32) << 1 | rsrc2],
    );
    if !users.is_empty() {
        sh(&mut w, 0x2e40, users);
    }
    packet(&mut w, op::DISPATCH_DIRECT, &[grid[0], grid[1], grid[2], 5]);
    packet(
        &mut w,
        op::EVENT_WRITE_EOP,
        &[0x514, LABEL as u32, 1 << 29, 0x600d, 0],
    );
    w
}
fn setup(words: &[u32], code: &[u32]) -> (Runtime, PageImages, Submit) {
    let mut r = Runtime::default();
    r.create(1).unwrap();
    // This enables execution without constructing a Vulkan device.
    r.lane.draws = Some(DrawEngine::default());
    let mut p = PageImages::default();
    p.insert(1, 0, vec![0xa5; 0xc000]).unwrap();
    p.write(1, 0, &to_bytes(words)).unwrap();
    p.write(1, 0x4000, &to_bytes(code)).unwrap();
    for (va, off, len) in [
        (IB, 0, 0x3000),
        (CODE, 0x4000, code.len() as u64 * 4),
        (DATA, 0x8000, 0x2000),
        (LABEL, 0xb000, 64),
    ] {
        r.device
            .mappings
            .map(
                1,
                Map {
                    va,
                    size: len,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 1,
                    backing_offset: off,
                },
            )
            .unwrap();
    }
    let s = Submit {
        ctx: 1,
        queue: 0,
        submit_id: 17,
        flip_token: 0,
        flags: 0,
        ibs: vec![Ib {
            va: IB,
            dwords: words.len() as u32,
            kind: 0,
        }],
    };
    (r, p, s)
}
fn read(r: &Runtime, p: &impl Backing, va: u64, n: usize) -> Vec<u32> {
    let mut bytes = vec![0; n * 4];
    r.device.mappings.read(p, 1, va, &mut bytes).unwrap();
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|v| u32::from_le_bytes(*v))
        .collect()
}
/// Run a dispatch that must succeed and publish its label; returns the runtime state.
fn run(words: &[u32], code: &[u32], input: &[u32]) -> (Runtime, PageImages) {
    let (mut r, mut p, s) = setup(words, code);
    p.write(1, 0x9000, &to_bytes(input)).unwrap();
    let sum = r
        .submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
    assert_eq!(sum.executed_dispatches, 1);
    assert_eq!(read(&r, &p, LABEL, 1), [0x600d]);
    (r, p)
}
/// A dispatch that must fault by `reason`, with no label and no completion.
fn fails(words: &[u32], code: &[u32], reason: &str) {
    let (mut r, mut p, s) = setup(words, code);
    let mut c = Capture::default();
    let e = r.submit(&s, &mut p, &mut Time, &mut c).unwrap_err();
    assert!(format!("{e:?}").contains(reason), "{e:?}");
    assert!(matches!(c.events.last(), Some(Event::Error { .. })));
    assert!(!c
        .events
        .iter()
        .any(|e| matches!(e, Event::SubmitComplete { .. })));
    assert_eq!(read(&r, &p, LABEL, 1), [POISON]);
    // Nothing a faulting dispatch staged is published.
    assert_eq!(read(&r, &p, DATA, 4), [POISON; 4]);
}
fn inputs(n: usize, seed: u32) -> Vec<u32> {
    (0..n as u32)
        .map(|i| (i.wrapping_mul(0x9e37_79b9) ^ seed).rotate_left(i % 29))
        .collect()
}

#[test]
fn reduction_sums_each_workgroup_in_its_own_lds() {
    let code = include!("support/lds/reduce.inc");
    let mut users = descriptor(INPUT, 4, 1024).to_vec();
    users.extend(descriptor(DATA, 4, 4));
    let words = launch([256, 1, 1], &users, TGID_X | lds_size(2), [4, 1, 1]);
    let input = inputs(1024, 0x5eed);
    let (r, p) = run(&words, &code, &input);
    let expected: Vec<u32> = input
        .chunks(256)
        .map(|g| g.iter().fold(0u32, |a, &v| a.wrapping_add(v)))
        .collect();
    assert_eq!(read(&r, &p, DATA, 5), [expected, vec![POISON]].concat());
}

#[test]
fn prefix_sum_reads_neighbours_of_other_waves() {
    let code = include!("support/lds/scan.inc");
    let mut users = descriptor(INPUT, 4, 256).to_vec();
    users.extend(descriptor(DATA, 4, 256));
    let words = launch([256, 1, 1], &users, lds_size(2), [1, 1, 1]);
    let input = inputs(256, 0x1234);
    let (r, p) = run(&words, &code, &input);
    let mut sum = 0u32;
    let expected: Vec<u32> = input
        .iter()
        .map(|&v| {
            sum = sum.wrapping_add(v);
            sum
        })
        .collect();
    assert_eq!(read(&r, &p, DATA, 257), [expected, vec![POISON]].concat());
}

#[test]
fn transpose_through_lds_crosses_waves() {
    let code = include!("support/lds/transpose.inc");
    let mut users = descriptor(INPUT, 4, 256).to_vec();
    users.extend(descriptor(DATA, 4, 256));
    let words = launch([16, 16, 1], &users, TIDIG_XY | lds_size(2), [1, 1, 1]);
    let input = inputs(256, 0x7777);
    let (r, p) = run(&words, &code, &input);
    let expected: Vec<u32> = (0..256).map(|i| input[(i % 16) * 16 + i / 16]).collect();
    assert_eq!(read(&r, &p, DATA, 256), expected);
}

/// Negative control: the same kernel with its s_barrier replaced by s_nop no longer
/// transposes, so the transpose test depends on the barrier, not on wave order.
#[test]
fn transpose_without_its_barrier_reads_unwritten_lds() {
    let mut code: Vec<u32> = include!("support/lds/transpose.inc");
    let barrier = code.iter().position(|&w| w == 0xbf8a0000).unwrap();
    code[barrier] = 0xbf800000; // s_nop 0
    let mut users = descriptor(INPUT, 4, 256).to_vec();
    users.extend(descriptor(DATA, 4, 256));
    let words = launch([16, 16, 1], &users, TIDIG_XY | lds_size(2), [1, 1, 1]);
    let input = inputs(256, 0x7777);
    let (r, p) = run(&words, &code, &input);
    let out = read(&r, &p, DATA, 256);
    // Wave 0 (y < 4) runs first and sees only its own column block; every other
    // element it reads is still the zeroed allocation.
    for (i, &got) in out[..64].iter().enumerate() {
        let (x, y) = (i % 16, i / 16);
        let want = if x < 4 { input[x * 16 + y] } else { 0 };
        assert_eq!(got, want, "x {x}, y {y}");
    }
    assert_ne!(
        out,
        (0..256)
            .map(|i| input[(i % 16) * 16 + i / 16])
            .collect::<Vec<_>>()
    );
}

#[test]
fn paired_and_64_bit_forms_cross_waves() {
    let code = include!("support/lds/pairs.inc");
    let mut users = descriptor(INPUT, 4, 256).to_vec();
    users.extend(descriptor(DATA, 0, 0x1000));
    let words = launch([256, 1, 1], &users, lds_size(4), [1, 1, 1]);
    let input = inputs(256, 0x4242);
    let (r, p) = run(&words, &code, &input);
    let mut expected = Vec::new();
    for t in 0..256usize {
        let s = 255 - t;
        let pair = [input[s], input[s].wrapping_add(s as u32)];
        expected.extend(pair);
        expected.extend(pair);
    }
    assert_eq!(read(&r, &p, DATA, 1024), expected);
}

#[test]
fn atomics_under_contention_return_unique_values() {
    let code = include!("support/lds/atomics.inc");
    for n in [100u32, 256, 512] {
        let mut users = descriptor(DATA, 0, 0x2000).to_vec();
        users.push(8 * n);
        let words = launch([n, 1, 1], &users, lds_size(1), [1, 1, 1]);
        let (r, p) = run(&words, &code, &[]);
        let out = read(&r, &p, DATA, 2 * n as usize + 4);
        // DS_ADD_RTN_U32 returns each old count exactly once.
        let mut counts: Vec<u32> = (0..n as usize).map(|t| out[2 * t]).collect();
        counts.sort_unstable();
        assert_eq!(counts, (0..n).collect::<Vec<_>>(), "n = {n}");
        // DS_WRXCHG_RTN_B32: the initial -1 and every thread ID are each seen once,
        // either returned to a thread or left in the slot.
        let mut seen: Vec<u32> = (0..n as usize).map(|t| out[2 * t + 1]).collect();
        seen.push(out[2 * n as usize + 2]);
        seen.sort_unstable();
        let mut ids: Vec<u32> = (0..n).collect();
        ids.push(u32::MAX);
        assert_eq!(seen, ids, "n = {n}");
        // Final count, DS_MAX_U32 of the IDs; the record after the summary is untouched.
        assert_eq!(out[2 * n as usize..2 * n as usize + 2], [n, n - 1]);
        assert_eq!(out[2 * n as usize + 3], POISON);
    }
}

#[test]
fn waves_at_different_barriers_fault_by_name() {
    let code = include!("support/lds/divergent.inc");
    let words = launch([128, 1, 1], &descriptor(DATA, 4, 4), 0, [1, 1, 1]);
    fails(
        &words,
        &code,
        "divergent s_barrier: wave 0 waits at dword 2, wave 1 at dword 4",
    );
}

#[test]
fn a_wave_that_ends_early_does_not_hold_the_barrier() {
    let code = include!("support/lds/early_end.inc");
    for live in [0u32, 1] {
        let mut users = descriptor(DATA, 4, 128).to_vec();
        users.push(live);
        let words = launch([128, 1, 1], &users, lds_size(1), [1, 1, 1]);
        let (r, p) = run(&words, &code, &[]);
        let out = read(&r, &p, DATA, 128);
        for t in 0..128u32 {
            let want = if t / 64 == live { t ^ 63 } else { POISON };
            assert_eq!(out[t as usize], want, "live wave {live}, thread {t}");
        }
    }
}

#[test]
fn endless_barrier_loops_hit_the_step_budget() {
    let code = include!("support/lds/barrier_loop.inc");
    let words = launch([128, 1, 1], &[], 0, [1, 1, 1]);
    fails(&words, &code, "StepLimit");
}

#[test]
fn lds_size_and_m0_bound_every_access() {
    let code = include!("support/lds/bounds.inc");
    // 512 B: stores of t >= 128 are dropped; M0 = 256 hides t >= 64 from reads.
    // Without an allocation every read returns zero (CI ISA 3.6.1).
    for (units, stored) in [(1u32, 128u32), (0, 0)] {
        let words = launch(
            [256, 1, 1],
            &descriptor(DATA, 0, 0x800),
            lds_size(units),
            [1, 1, 1],
        );
        let (r, p) = run(&words, &code, &[]);
        let out = read(&r, &p, DATA, 513);
        for t in 0..256u32 {
            let small = if t < stored.min(64) { t + 1 } else { 0 };
            let full = if t < stored { t + 1 } else { 0 };
            assert_eq!(
                out[2 * t as usize..2 * t as usize + 2],
                [small, full],
                "LDS_SIZE {units}, thread {t}"
            );
        }
        assert_eq!(out[512], POISON);
    }
}

#[test]
fn every_workgroup_starts_with_a_fresh_allocation() {
    let code = include!("support/lds/fresh.inc");
    let words = launch(
        [64, 1, 1],
        &descriptor(DATA, 4, 128),
        TGID_X | lds_size(1),
        [2, 1, 1],
    );
    let (r, p) = run(&words, &code, &[]);
    assert_eq!(
        read(&r, &p, DATA, 129),
        [vec![0; 128], vec![POISON]].concat()
    );
}

#[test]
fn misaligned_lds_addresses_fault_by_name() {
    let code = include!("support/lds/misaligned.inc");
    let words = launch([1, 1, 1], &[], lds_size(1), [1, 1, 1]);
    fails(&words, &code, "misaligned LDS address");
}

#[test]
fn lds_allocations_are_budgeted_per_dispatch() {
    // 4097 one-thread groups with 64 KiB each exceed the 256 MiB clearing budget.
    let words = launch([1, 1, 1], &[], lds_size(128), [4097, 1, 1]);
    fails(&words, &[0xbf810000], "compute LDS budget exhausted");
    // LDS_SIZE above the 64 KiB a GFX7 workgroup can have is a launch error.
    let words = launch([1, 1, 1], &[], lds_size(129), [1, 1, 1]);
    fails(&words, &[0xbf810000], "LDS_SIZE asks for 66048 bytes");
}

#[test]
fn named_lds_instruction_refusals() {
    for (code, reason) in [
        // ds_write_b32 v1, v2 gds
        (
            vec![0xbefc03c1, 0xd8360000, 0x00000201, 0xbf810000],
            "GDS is unsupported",
        ),
        // ds_add_u64 v1, v[2:3]
        (
            vec![0xbefc03c1, 0xd9000000, 0x00000201, 0xbf810000],
            "outside batches 8a/8b",
        ),
        // ds_max_rtn_f32 v3, v1, v2
        (
            vec![0xbefc03c1, 0xd8cc0000, 0x03000201, 0xbf810000],
            "outside batches 8a/8b",
        ),
        // ds_swizzle_b32 v1, v0 offset:swizzle(QUAD_PERM,3,2,1,0)
        (vec![0xd8d4801b, 0x01000000, 0xbf810000], "DS_SWIZZLE"),
        // ds_read_b32 v1, v0 without a definition of M0
        (
            vec![0xd8d80000, 0x01000000, 0xbf810000],
            "undefined initial register M0",
        ),
        // s_mov_b32 m0, -1; ds_read_b32 v1, v5 (v5 is never defined)
        (
            vec![0xbefc03c1, 0xd8d80000, 0x01000005, 0xbf810000],
            "undefined initial register v5",
        ),
        // s_mov_b32 m0, -1; ds_read_b128 v[14:17], v0: past the 16 allocated VGPRs
        (
            vec![0xbefc03c1, 0xdbfc0000, 0x0e000000, 0xbf810000],
            "VGPR outside allocation",
        ),
    ] {
        let words = launch([64, 1, 1], &[], lds_size(1), [1, 1, 1]);
        fails(&words, &code, reason);
    }
}

#[test]
fn every_admitted_form_runs_with_isa_results() {
    let code = include!("support/lds/forms.inc");
    let words = launch(
        [1, 1, 1],
        &descriptor(DATA, 0, 0x2000),
        lds_size(4),
        [1, 1, 1],
    );
    let (r, p) = run(&words, &code, &[]);
    let out = read(&r, &p, DATA, 2048);
    let v = [0, 0, 0x11223344u32, 0x55667788, 0x99aabbcc, 0xddeeff00];
    // The final LDS image, from table 12.7 and the offset units of 10.3.
    let mut lds = vec![0u32; 512];
    lds[0] = 0xbbcc << 16 | 0xcc; // DS_WRITE_B8 at 0, DS_WRITE_B16 at 2.
    lds[1] = v[4];
    lds[2..4].copy_from_slice(&v[2..4]);
    lds[4..7].copy_from_slice(&v[2..5]);
    lds[8..12].copy_from_slice(&v[2..6]);
    lds[12..14].copy_from_slice(&v[4..6]); // WRITE2_B32: offsets in dwords.
    lds[14..18].copy_from_slice(&v[2..6]); // WRITE2_B64: offsets in qwords.
    lds[64] = v[2]; // WRITE2ST64_B32: offsets in 256 bytes.
    lds[128] = v[3];
    lds[256..258].copy_from_slice(&v[4..6]); // WRITE2ST64_B64: offsets in 512 bytes.
    lds[384..386].copy_from_slice(&v[2..4]);
    let (init, d0, d1) = (0x8000_0010u32, 0x20u32, 0xff0fu32);
    let results = [
        init.wrapping_add(d0),                              // ADD
        init.wrapping_sub(d0),                              // SUB
        d0.wrapping_sub(init),                              // RSUB
        if init >= d0 { 0 } else { init + 1 },              // INC
        if init == 0 || init > d0 { d0 } else { init - 1 }, // DEC
        (init as i32).min(d0 as i32) as u32,                // MIN_I32
        (init as i32).max(d0 as i32) as u32,                // MAX_I32
        init.min(d0),                                       // MIN_U32
        init.max(d0),                                       // MAX_U32
        init & d0,                                          // AND
        init | d0,                                          // OR
        init ^ d0,                                          // XOR
        (init & !d0) | d1,                                  // MSKOR (chapter 13)
    ];
    for (k, x) in results.into_iter().enumerate() {
        lds[192 + 2 * k] = x;
        lds[193 + 2 * k] = x;
    }
    lds[218] = init; // CMPST with DATA0 != old keeps old.
    lds[219] = d1; // CMPST_RTN with DATA0 == old stores DATA1.
    lds[220] = d0; // WRXCHG_RTN
    lds[221] = init - d0; // WRAP_RTN: old >= DATA0.
    lds[222..224].copy_from_slice(&[d0, d1]); // WRXCHG2_RTN_B32 at 888.
    lds[276] = d0; // WRXCHG2ST64_RTN_B32 at 1104 and 1104 + 256.
    lds[340] = d1;
    for (k, (&got, &want)) in out[..512].iter().zip(&lds).enumerate() {
        assert_eq!(got, want, "LDS dword {k}");
    }
    // Every *_rtn form returned the initial value (20 dwords), then nothing.
    assert_eq!(out[512..532], [init; 20]);
    assert_eq!(out[532], POISON);
    let reads = [
        &[0xcc][..],
        &[0xffff_ffcc],
        &[0xbbcc],
        &[0xffff_bbcc],
        &v[4..5],
        &v[2..4],
        &v[2..5],
        &v[2..6],
        &v[4..6],
        &v[2..6],
        &v[2..4],
        &[v[4], v[5], v[2], v[3]],
    ]
    .concat();
    assert_eq!(out[768..768 + reads.len()], reads[..]);
    assert_eq!(out[768 + reads.len()], POISON);
}
