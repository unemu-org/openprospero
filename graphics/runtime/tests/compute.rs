// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Authored gfx701 kernels. Encodings checked with LLVM 21 llvm-mc, never
//! extracted from a title. These tests run without Vulkan or unemups4.
use opgpu_pm4::{header::pkt3, opcode as op, words::to_bytes};
use opgpu_runtime::{draw::DrawEngine, *};

const IB: u64 = 0x10000;
const CODE: u64 = 0x20000;
const DATA: u64 = 0x30000;
const ALIAS: u64 = 0x40000;
const ARGS: u64 = 0x50000;
const LABEL: u64 = 0x60000;
const END: u32 = 0xbf810000;

#[derive(Default)]
struct Capture {
    events: Vec<Event>,
    logs: Vec<Log>,
}
impl Sink for Capture {
    fn event(&mut self, e: Event) {
        self.events.push(e);
    }
    fn log(&mut self, l: Log) {
        self.logs.push(l);
    }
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
fn launch(threads: [u32; 3], users: &[u32], flags: u32) -> Vec<u32> {
    let mut w = Vec::new();
    sh(&mut w, 0x2e07, &threads);
    sh(&mut w, 0x2e0c, &[(CODE >> 8) as u32, (CODE >> 40) as u32]);
    // Eight VGPRs and sixteen SGPRs; nearest-even, IEEE off.
    sh(
        &mut w,
        0x2e12,
        &[1 | 1 << 6, (users.len() as u32) << 1 | flags],
    );
    if !users.is_empty() {
        sh(&mut w, 0x2e40, users);
    }
    w
}
fn direct(w: &mut Vec<u32>, grid: [u32; 3]) {
    packet(w, op::DISPATCH_DIRECT, &[grid[0], grid[1], grid[2], 5]);
}
fn label(w: &mut Vec<u32>, value: u32) {
    packet(
        w,
        op::EVENT_WRITE_EOP,
        &[0x514, LABEL as u32, 1 << 29, value, 0],
    );
}
fn write(w: &mut Vec<u32>, va: u64, data: &[u32]) {
    let mut body = vec![5 << 8, va as u32, (va >> 32) as u32];
    body.extend(data);
    packet(w, op::WRITE_DATA, &body);
}
fn mov(v: u8, source: u32) -> u32 {
    0x7e000200 | u32::from(v) << 17 | source
}
fn store(v: u8, addr: u8, srsrc: u8, offset: u16) -> [u32; 2] {
    [
        0xe0702000 | u32::from(offset),
        0x80000000 | u32::from(srsrc / 4) << 16 | u32::from(v) << 8 | u32::from(addr),
    ]
}
fn load(v: u8, addr: u8, srsrc: u8, offset: u16) -> [u32; 2] {
    [
        0xe0302000 | u32::from(offset),
        0x80000000 | u32::from(srsrc / 4) << 16 | u32::from(v) << 8 | u32::from(addr),
    ]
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
    for (va, off, len, attr) in [
        (IB, 0, 0x3000, GPU_READ | GPU_WRITE),
        (CODE, 0x4000, code.len() as u64 * 4, GPU_READ | GPU_WRITE),
        (DATA, 0x8000, 0x2000, GPU_READ | GPU_WRITE),
        (ALIAS, 0x8000, 0x2000, GPU_READ | GPU_WRITE),
        (ARGS, 0xa000, 12, GPU_READ | GPU_WRITE),
        (LABEL, 0xb000, 64, GPU_READ | GPU_WRITE),
    ] {
        r.device
            .mappings
            .map(
                1,
                Map {
                    va,
                    size: len,
                    attr,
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
fn failed(r: &mut Runtime, p: &mut impl Backing, s: &Submit, reason: &str) -> Capture {
    let mut c = Capture::default();
    let e = r.submit(s, p, &mut Time, &mut c).unwrap_err();
    assert!(format!("{e:?}").contains(reason), "{e:?}");
    assert!(matches!(c.events.last(), Some(Event::Error { .. })));
    assert!(!c
        .events
        .iter()
        .any(|e| matches!(e, Event::SubmitComplete { .. })));
    c
}

#[test]
fn fill_masks_tail_wave_and_labels_see_committed_bytes() {
    for size in [1, 31, 64, 65, 1024] {
        let desc = descriptor(DATA, 4, 2048);
        let mut words = launch([size, 1, 1], &desc, 0);
        direct(&mut words, [1, 1, 1]);
        label(&mut words, 0x12345678);
        let mut code = vec![mov(1, 0xff), 0xdecafbad];
        code.extend(store(1, 0, 0, 0));
        code.push(END);
        let (mut r, mut p, s) = setup(&words, &code);
        let mut c = Capture::default();
        let sum = r.submit(&s, &mut p, &mut Time, &mut c).unwrap();
        assert_eq!(sum.executed_dispatches, 1);
        assert_eq!(sum.skipped_dispatches, 0);
        assert_eq!(
            read(&r, &p, DATA, size as usize + 1),
            [vec![0xdecafbad; size as usize], vec![0xa5a5a5a5]].concat()
        );
        assert_eq!(read(&r, &p, LABEL, 2), [0x12345678, 0xa5a5a5a5]);
        assert!(c.logs.iter().any(|l| l.action == "executed_compute"));
        assert!(matches!(
            c.events.first(),
            Some(Event::Label {
                value: 0x12345678,
                ..
            })
        ));
    }
}

#[test]
fn copy_uses_current_user_sgprs_and_maps() {
    let mut users = descriptor(DATA, 4, 2048).to_vec();
    users.extend(descriptor(DATA + 0x1000, 4, 1024));
    let mut words = launch([65, 1, 1], &users, 0);
    direct(&mut words, [1, 1, 1]);
    // Swap descriptors for the next dispatch; bytes must be read after the first commit.
    sh(&mut words, 0x2e40, &descriptor(ALIAS + 0x1000, 4, 1024));
    sh(&mut words, 0x2e44, &descriptor(DATA + 0x1800, 4, 512));
    direct(&mut words, [1, 1, 1]);
    let mut code = load(1, 0, 0, 0).to_vec();
    code.extend(store(1, 0, 4, 0));
    code.push(END);
    let (mut r, mut p, s) = setup(&words, &code);
    let values: Vec<u32> = (0..65).map(|i| (i * 13 + 19) ^ 0x51515151).collect();
    p.write(1, 0x8000, &to_bytes(&values)).unwrap();
    let sum = r
        .submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
    assert_eq!(sum.executed_dispatches, 2);
    assert_eq!(read(&r, &p, DATA + 0x1000, 65), values);
    assert_eq!(read(&r, &p, DATA + 0x1800, 65), values);
}

#[test]
fn ids_pack_enabled_system_sgprs_and_three_thread_coordinates() {
    // One output record per thread: local x/y/z and group x/y/z. The shader
    // computes record index using authored arithmetic, independent of launch().
    let desc = descriptor(DATA, 24, 256);
    let mut words = launch([4, 2, 2], &desc, 7 << 7 | 2 << 11);
    sh(&mut words, 0x2e04, &[1, 2, 3]);
    packet(&mut words, op::DISPATCH_DIRECT, &[3, 4, 5, 1]);
    // Index: ((gx-1)+2*(gy-2)+4*(gz-3))*16 + lx+4*ly+8*lz.
    // The following instructions were assembled with LLVM gfx701.
    let code = id_code();
    let (mut r, mut p, s) = setup(&words, &code);
    r.submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
    let data = read(&r, &p, DATA, 8 * 16 * 6 + 1);
    let mut expected = Vec::new();
    for gz in 3..5 {
        for gy in 2..4 {
            for gx in 1..3 {
                for lz in 0..2 {
                    for ly in 0..2 {
                        for lx in 0..4 {
                            expected.extend([lx, ly, lz, gx, gy, gz]);
                        }
                    }
                }
            }
        }
    }
    expected.push(0xa5a5a5a5);
    assert_eq!(data, expected);
    // Differential launch oracle: explicitly initialize the interpreter's wave
    // without the runtime launch decoder, MAP table or transaction adapter.
    use opgpu_gcn::{
        cfg::{Kind, Program},
        interp::{self, Env, MemFault, Memory, Wave},
    };
    use std::collections::BTreeMap;
    struct Flat(Vec<u8>);
    impl Memory for Flat {
        fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
            let off = va.checked_sub(DATA).ok_or(MemFault)? as usize;
            out.copy_from_slice(self.0.get(off..off + out.len()).ok_or(MemFault)?);
            Ok(())
        }
        fn write(&mut self, va: u64, bytes: &[u8]) -> Result<(), MemFault> {
            let off = va.checked_sub(DATA).ok_or(MemFault)? as usize;
            self.0
                .get_mut(off..off + bytes.len())
                .ok_or(MemFault)?
                .copy_from_slice(bytes);
            Ok(())
        }
    }
    let program = Program::build(&code, Kind::Shader).unwrap();
    let mut reference = Flat(vec![0xa5; data.len() * 4]);
    let subs = BTreeMap::new();
    for z in 3..5 {
        for y in 2..4 {
            for x in 1..3 {
                let mut wave = Wave {
                    exec: 0xffff,
                    ..Default::default()
                };
                wave.sgpr[..4].copy_from_slice(&desc);
                wave.sgpr[4..7].copy_from_slice(&[x, y, z]);
                for lane in 0..16 {
                    wave.vgpr[0][lane] = lane as u32 % 4;
                    wave.vgpr[1][lane] = lane as u32 / 4 % 2;
                    wave.vgpr[2][lane] = lane as u32 / 8;
                }
                interp::run(
                    &mut wave,
                    &program,
                    &mut Env {
                        code_va: CODE,
                        subroutines: &subs,
                        memory: &mut reference,
                        images: None,
                        max_instructions: 1000,
                        memtime: 0,
                    },
                )
                .unwrap();
            }
        }
    }
    assert_eq!(reference.0, to_bytes(&data));
}

fn id_code() -> Vec<u32> {
    // Independently assembled authored fixture; source is next to the encoding.
    include!("support/compute_ids.inc")
}

#[test]
fn indirect_arguments_follow_cp_writes_and_direct_commit() {
    let desc = descriptor(ARGS, 4, 3);
    let mut words = launch([3, 1, 1], &desc, 0);
    write(&mut words, ARGS, &[0, 0, 0]);
    direct(&mut words, [1, 1, 1]);
    sh(&mut words, 0x2e07, &[4, 1, 1]);
    sh(&mut words, 0x2e40, &descriptor(DATA, 4, 2048));
    packet(&mut words, op::SET_BASE, &[1, ARGS as u32, 0]);
    packet(&mut words, op::DISPATCH_INDIRECT, &[0, 5]);
    label(&mut words, 7);
    let mut code = vec![mov(1, 0x81)];
    code.extend(store(1, 0, 0, 0));
    code.push(END);
    let (mut r, mut p, s) = setup(&words, &code);
    r.submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
    assert_eq!(r.last_summary.executed_dispatches, 2);
    assert_eq!(read(&r, &p, ARGS, 3), [1, 1, 1]);
    assert_eq!(read(&r, &p, DATA, 5), [1, 1, 1, 1, 0xa5a5a5a5]);
}

#[test]
fn zero_grid_and_disabled_launch_do_not_fetch_shader_or_touch_memory() {
    for grid in [[0, 1, 1], [1, 0, 1], [1, 1, 0]] {
        let mut words = Vec::new();
        direct(&mut words, grid);
        label(&mut words, 7);
        let (mut r, mut p, s) = setup(&words, &[END]);
        r.submit(&s, &mut p, &mut Time, &mut Capture::default())
            .unwrap();
        assert_eq!(r.last_summary.executed_dispatches, 0);
        assert_eq!(read(&r, &p, LABEL, 1), [7]);
    }
    let mut words = Vec::new();
    packet(
        &mut words,
        op::DISPATCH_DIRECT,
        &[u32::MAX; 3].into_iter().chain([0]).collect::<Vec<_>>(),
    );
    let (mut r, mut p, s) = setup(&words, &[END]);
    r.submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
}

#[test]
fn late_wave_store_fault_rolls_back_whole_dispatch_and_suppresses_later_label() {
    let desc = descriptor(DATA, 4, 2048);
    let mut words = launch([65, 1, 1], &desc, 0);
    label(&mut words, 3);
    direct(&mut words, [1, 1, 1]);
    label(&mut words, 9);
    let mut code = store(0, 0, 0, 0).to_vec();
    code.push(END);
    let (mut r, mut p, s) = setup(&words, &code);
    r.device
        .mappings
        .unmap(1, DATA + 256, 0x2000 - 256)
        .unwrap();
    let c = failed(&mut r, &mut p, &s, "BadAddress");
    assert_eq!(read(&r, &p, DATA, 64), vec![0xa5a5a5a5; 64]);
    assert_eq!(read(&r, &p, LABEL, 1), [3]);
    assert_eq!(
        c.events
            .iter()
            .filter(|e| matches!(e, Event::Label { .. }))
            .count(),
        1
    );
    assert_eq!(r.last_summary.executed_dispatches, 0);
}

#[test]
fn shader_failure_after_staged_stores_has_no_partial_commit() {
    let mut users = descriptor(DATA, 4, 2048).to_vec();
    users.extend(descriptor(0x70000, 4, 2048));
    let mut words = launch([4, 1, 1], &users, 0);
    direct(&mut words, [1, 1, 1]);
    label(&mut words, 9);
    let mut code = store(0, 0, 0, 0).to_vec();
    code.extend(load(1, 0, 4, 0));
    code.push(END);
    let (mut r, mut p, s) = setup(&words, &code);
    failed(&mut r, &mut p, &s, "BadAddress");
    assert_eq!(read(&r, &p, DATA, 5), [0xa5a5a5a5; 5]);
    assert_eq!(read(&r, &p, LABEL, 1), [0xa5a5a5a5]);
}

#[test]
fn alias_store_forwarding_observes_exact_data() {
    let mut users = descriptor(DATA, 4, 2048).to_vec();
    users.extend(descriptor(ALIAS, 4, 2048));
    users.extend(descriptor(DATA + 128, 4, 1024));
    let mut words = launch([32, 1, 1], &users, 0);
    direct(&mut words, [1, 1, 1]);
    let mut code = vec![mov(1, 0xff), 0xaabbccdd];
    code.extend(store(1, 0, 0, 0));
    code.extend(load(2, 0, 4, 0));
    code.extend(store(2, 0, 8, 0));
    code.push(END);
    let (mut r, mut p, s) = setup(&words, &code);
    r.submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
    assert_eq!(read(&r, &p, DATA, 64), vec![0xaabbccdd; 64]);
}

#[test]
fn named_launch_and_instruction_refusals() {
    let desc = descriptor(DATA, 4, 2048);
    for (threads, flags, code, reason) in [
        ([0, 1, 1], 0, vec![END], "NUM_THREAD"),
        ([1 | 1 << 16, 1, 1], 0, vec![END], ".PARTIAL"),
        ([1025, 1, 1], 0, vec![END], "1024"),
        ([1, 1, 1], 1, vec![END], "scratch"),
        ([1, 1, 1], 129 << 15, vec![END], "LDS_SIZE"),
        ([1, 1, 1], 3 << 11, vec![END], "TIDIG"),
        ([1, 1, 1], 1 << 10, vec![mov(1, 4), END], "TG_SIZE read"),
        ([1, 1, 1], 0, vec![0xd8360000, 0x201, END], "GDS"),
        (
            [1, 1, 1],
            0,
            vec![0xd8000000, 0, END],
            "undefined initial register M0",
        ),
        // Batch 7 admits sampler-less load/store; sampling stays refused.
        ([1, 1, 1], 0, vec![0xf0800f00, 0, END], "image sampling"),
    ] {
        let mut words = launch(threads, &desc, flags);
        direct(&mut words, [1, 1, 1]);
        label(&mut words, 9);
        let (mut r, mut p, s) = setup(&words, &code);
        failed(&mut r, &mut p, &s, reason);
        assert_eq!(read(&r, &p, LABEL, 1), [0xa5a5a5a5]);
    }
}

#[test]
fn tg_size_enabled_but_unused_is_admitted() {
    let mut words = launch([1, 1, 1], &descriptor(DATA, 4, 2048), 1 << 10);
    direct(&mut words, [1, 1, 1]);
    let (mut r, mut p, s) = setup(&words, &[END]);
    r.submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
}

#[test]
fn unbounded_loop_faults_without_publication() {
    let mut words = launch([1, 1, 1], &[], 0);
    direct(&mut words, [1, 1, 1]);
    label(&mut words, 9);
    let (mut r, mut p, s) = setup(&words, &[0xbf82ffff]); // s_branch -1
    failed(&mut r, &mut p, &s, "StepLimit");
    assert_eq!(read(&r, &p, LABEL, 1), [0xa5a5a5a5]);
}

#[test]
fn dispatch_budget_and_queue_engine_forms_are_refused() {
    let mut words = launch([1024, 1, 1], &[], 0);
    direct(&mut words, [65, 1, 1]);
    let (mut r, mut p, mut s) = setup(&words, &[END]);
    failed(&mut r, &mut p, &s, "thread budget");
    s.queue = 1;
    failed(&mut r, &mut p, &s, "queue/flags/count");
    s.queue = 0;
    s.ibs[0].kind = 1;
    failed(&mut r, &mut p, &s, "constant engine");
    let mut words = launch([1, 1, 1], &[], 0);
    packet(&mut words, op::DISPATCH_INDIRECT, &[ARGS as u32, 0, 5]);
    let (mut r, mut p, s) = setup(&words, &[END]);
    failed(&mut r, &mut p, &s, "ring DISPATCH_INDIRECT");
}

#[test]
fn sparse_system_sgprs_follow_user_data_without_holes() {
    // Enable Y only: s4 is Y, not X or a reserved slot. TIDIG=0 loads v0 only.
    let mut words = launch([2, 1, 1], &descriptor(DATA, 4, 2048), 1 << 8);
    sh(&mut words, 0x2e04, &[0, 7, 0]);
    packet(&mut words, op::DISPATCH_DIRECT, &[1, 8, 1, 1]);
    let mut code = vec![mov(1, 4)];
    code.extend(store(1, 0, 0, 0));
    code.push(END);
    let (mut r, mut p, s) = setup(&words, &code);
    r.submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
    assert_eq!(read(&r, &p, DATA, 3), [7, 7, 0xa5a5a5a5]);
}

#[test]
fn unwritten_start_axes_are_zero_for_direct_and_indirect_dispatch() {
    for indirect in [false, true] {
        for (start, force, clear) in [
            ([None, None, None], false, false),
            ([None, None, None], false, true),
            ([Some(2), None, Some(4)], false, false),
            ([Some(2), None, Some(4)], false, true),
            ([Some(2), Some(3), Some(4)], true, false),
        ] {
            let expected = if force {
                [0; 3]
            } else {
                start.map(|v| v.unwrap_or(0))
            };
            let end = expected.map(|v| v + 1);
            let mut words = launch([1, 1, 1], &descriptor(DATA, 16, 512), 7 << 7);
            for (i, value) in start.iter().enumerate() {
                if let Some(value) = value {
                    sh(&mut words, 0x2e04 + i as u32, &[*value]);
                }
            }
            // CLEAR_STATE is context-only and must preserve explicit SH writes.
            if clear {
                packet(&mut words, op::CLEAR_STATE, &[0]);
            }
            let initiator = 1 | if force { 4 } else { 0 };
            if indirect {
                packet(&mut words, op::SET_BASE, &[1, ARGS as u32, 0]);
                packet(&mut words, op::DISPATCH_INDIRECT, &[0, initiator]);
            } else {
                packet(
                    &mut words,
                    op::DISPATCH_DIRECT,
                    &[end[0], end[1], end[2], initiator],
                );
            }
            label(&mut words, 0x12345678);
            let mut code = Vec::new();
            for i in 0..3 {
                code.push(mov(1, 4 + i));
                code.extend(store(1, 0, 0, (i * 4) as u16));
            }
            code.push(END);
            let (mut r, mut p, s) = setup(&words, &code);
            p.write(1, 0xa000, &to_bytes(&end)).unwrap();
            let mut c = Capture::default();
            let sum = r.submit(&s, &mut p, &mut Time, &mut c).unwrap();
            assert_eq!(sum.executed_dispatches, 1);
            assert_eq!(
                read(&r, &p, DATA, 4),
                [expected.to_vec(), vec![0xa5a5a5a5]].concat()
            );
            assert_eq!(read(&r, &p, LABEL, 1), [0x12345678]);
            assert!(c
                .events
                .iter()
                .any(|e| matches!(e, Event::SubmitComplete { .. })));
        }
    }
}

#[test]
fn unwritten_declared_user_data_is_zero_and_explicit_values_win() {
    let mut words = launch([1, 1, 1], &descriptor(DATA, 64, 128), 0);
    // Declare all sixteen user words, but leave most of s4..s15 unwritten.
    sh(&mut words, 0x2e13, &[16 << 1]);
    sh(&mut words, 0x2e46, &[0x12345678]);
    sh(&mut words, 0x2e4f, &[0xabcdef01]);
    let mut code = Vec::new();
    for i in 4..16 {
        code.push(mov(1, i));
        code.extend(store(1, 0, 0, ((i - 4) * 4) as u16));
    }
    code.push(END);
    packet(&mut words, op::DISPATCH_DIRECT, &[1, 1, 1, 1]);
    let (mut r, mut p, s) = setup(&words, &code);
    let sum = r
        .submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
    assert_eq!(sum.executed_dispatches, 1);
    let mut expected = vec![0; 12];
    expected[2] = 0x12345678;
    expected[11] = 0xabcdef01;
    expected.push(0xa5a5a5a5);
    assert_eq!(read(&r, &p, DATA, 13), expected);
}

#[test]
fn every_required_launch_word_still_faults_when_unwritten() {
    let required = [
        (0x2e0c, (CODE >> 8) as u32),
        (0x2e0d, 0),
        (0x2e12, 1 | 1 << 6),
        (0x2e13, 0),
        (0x2e07, 1),
        (0x2e08, 1),
        (0x2e09, 1),
    ];
    for &(missing, _) in &required {
        let mut words = Vec::new();
        for &(index, value) in &required {
            if index != missing {
                sh(&mut words, index, &[value]);
            }
        }
        packet(&mut words, op::DISPATCH_DIRECT, &[1, 1, 1, 1]);
        label(&mut words, 0x12345678);
        let (mut r, mut p, s) = setup(&words, &[END]);
        let c = failed(
            &mut r,
            &mut p,
            &s,
            &format!("compute missing register {missing:#x}"),
        );
        assert!(!c.events.iter().any(|e| matches!(e, Event::Label { .. })));
        assert_eq!(read(&r, &p, LABEL, 1), [0xa5a5a5a5]);
    }
}

#[test]
fn missing_launch_registers_and_permissions_are_never_synthesized() {
    let mut words = Vec::new();
    direct(&mut words, [1, 1, 1]);
    let (mut r, mut p, s) = setup(&words, &[END]);
    failed(&mut r, &mut p, &s, "missing register");
    // Even forwarded loads require GPU_READ, not just the preceding store's GPU_WRITE.
    let mut words = launch([1, 1, 1], &descriptor(DATA, 4, 2048), 0);
    direct(&mut words, [1, 1, 1]);
    let mut code = store(0, 0, 0, 0).to_vec();
    code.extend(load(1, 0, 0, 0));
    code.push(END);
    let (mut r, mut p, s) = setup(&words, &code);
    r.device.mappings.attr(1, DATA, 0x2000, GPU_WRITE).unwrap();
    failed(&mut r, &mut p, &s, "permission");
    assert_eq!(read(&r, &p, ALIAS, 1), [0xa5a5a5a5]);
    r.device.mappings.attr(1, DATA, 0x2000, GPU_READ).unwrap();
    failed(&mut r, &mut p, &s, "permission");
    // Buffer operands must stay inside the encoded register allocation.
    let mut words = launch([1, 1, 1], &descriptor(DATA, 4, 2048), 0);
    direct(&mut words, [1, 1, 1]);
    let mut code = store(8, 0, 0, 0).to_vec();
    code.push(END);
    let (mut r, mut p, s) = setup(&words, &code);
    failed(&mut r, &mut p, &s, "VGPR outside allocation");
}

#[test]
fn write_only_destination_commits_and_adjacent_map_fragments_are_translated() {
    let mut words = launch([2, 1, 1], &descriptor(DATA, 4, 2048), 0);
    direct(&mut words, [1, 1, 1]);
    let mut code = store(0, 0, 0, 0).to_vec();
    code.push(END);
    let (mut r, mut p, s) = setup(&words, &code);
    // Split the first dword into non-contiguous backing fragments, with no READ permission.
    r.device.mappings.unmap(1, DATA, 0x2000).unwrap();
    for (va, off, n) in [(DATA, 0x8001, 2), (DATA + 2, 0x8010, 6)] {
        r.device
            .mappings
            .map(
                1,
                Map {
                    va,
                    size: n,
                    attr: GPU_WRITE,
                    backing: 1,
                    backing_offset: off,
                },
            )
            .unwrap();
    }
    r.submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
    let mut bytes = [0; 20];
    p.read(1, 0x8000, &mut bytes).unwrap();
    assert_eq!(&bytes[..4], &[0xa5, 0, 0, 0xa5]);
    assert_eq!(&bytes[16..20], &[0, 0, 1, 0]);
    let mut last = [0; 3];
    p.read(1, 0x8014, &mut last).unwrap();
    assert_eq!(last, [0, 0, 0xa5]);
}

struct FailCommit {
    pages: PageImages,
    fail: bool,
}
impl Backing for FailCommit {
    fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
        self.pages.check(id, off, n, w)
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        self.pages.read(id, off, out)
    }
    fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
        if self.fail && off == 0x9000 {
            self.fail = false;
            self.pages.write(id, off, &bytes[..2])?;
            return Err("injected partial backing write".into());
        }
        self.pages.write(id, off, bytes)
    }
}

#[test]
fn commit_failure_undoes_successful_and_partially_written_fragments() {
    let mut users = descriptor(DATA, 4, 2048).to_vec();
    users.extend(descriptor(DATA + 0x1000, 4, 1024));
    let mut words = launch([4, 1, 1], &users, 0);
    label(&mut words, 3);
    direct(&mut words, [1, 1, 1]);
    label(&mut words, 9);
    let mut code = store(0, 0, 0, 0).to_vec();
    code.extend(store(0, 0, 4, 0));
    code.push(END);
    let (mut r, p, s) = setup(&words, &code);
    let mut p = FailCommit {
        pages: p,
        fail: true,
    };
    failed(&mut r, &mut p, &s, "injected partial backing write");
    assert_eq!(read(&r, &p, DATA, 4), [0xa5a5a5a5; 4]);
    assert_eq!(read(&r, &p, DATA + 0x1000, 4), [0xa5a5a5a5; 4]);
    assert_eq!(read(&r, &p, LABEL, 1), [3]);
    // The failed submit does not poison the next launch or invent completion.
    let sum = r
        .submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
    assert_eq!(sum.executed_dispatches, 1);
    assert_eq!(read(&r, &p, DATA, 4), [0, 1, 2, 3]);
}

#[test]
fn compute_commit_patches_a_future_acquired_command_root() {
    let next_va = IB + 0x1000;
    let mut tail = Vec::new();
    write(&mut tail, DATA, &[99]);
    label(&mut tail, 9);
    let mut words = launch([1, 1, 1], &descriptor(next_va + 16, 4, 1), 0);
    direct(&mut words, [1, 1, 1]);
    let mut code = vec![mov(1, 0x87)];
    code.extend(store(1, 0, 0, 0));
    code.push(END);
    let (mut r, mut p, mut s) = setup(&words, &code);
    p.write(1, 0x1000, &to_bytes(&tail)).unwrap();
    s.ibs.push(Ib {
        va: next_va,
        dwords: tail.len() as u32,
        kind: 0,
    });
    r.submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
    assert_eq!(read(&r, &p, DATA, 1), [7]);
    assert_eq!(read(&r, &p, LABEL, 1), [9]);
}

#[test]
fn completed_dispatch_survives_a_later_dispatch_fault() {
    let mut words = launch([1, 1, 1], &descriptor(DATA, 4, 2048), 0);
    direct(&mut words, [1, 1, 1]);
    label(&mut words, 3);
    sh(&mut words, 0x2e40, &descriptor(0x70000, 4, 2048));
    direct(&mut words, [1, 1, 1]);
    label(&mut words, 9);
    let mut code = store(0, 0, 0, 0).to_vec();
    code.push(END);
    let (mut r, mut p, s) = setup(&words, &code);
    failed(&mut r, &mut p, &s, "BadAddress");
    assert_eq!(r.last_summary.executed_dispatches, 1);
    assert_eq!(read(&r, &p, DATA, 1), [0]);
    assert_eq!(read(&r, &p, LABEL, 1), [3]);
}

#[test]
fn repeated_memory_accesses_hit_a_dispatch_wide_budget_without_commit() {
    let mut words = launch([64, 1, 1], &descriptor(DATA, 4, 2048), 0);
    direct(&mut words, [1, 1, 1]);
    label(&mut words, 9);
    let mut code = load(1, 0, 0, 0).to_vec();
    code.extend(store(1, 0, 0, 0));
    code.push(0xbf82fffb); // s_branch -5, to the load at dword zero.
    let (mut r, mut p, s) = setup(&words, &code);
    failed(&mut r, &mut p, &s, "memory budget exhausted");
    assert_eq!(read(&r, &p, DATA, 64), vec![0xa5a5a5a5; 64]);
    assert_eq!(read(&r, &p, LABEL, 1), [0xa5a5a5a5]);
}

#[test]
fn undefined_inputs_and_cfg_joins_never_inherit_interpreter_zeros() {
    let desc = descriptor(DATA, 4, 2048);
    let mut join = vec![0xbe840381, 0xbf068004, 0xbf840001, mov(1, 0x81)];
    join.extend(store(1, 0, 0, 0));
    join.push(END);
    let mut backedge = store(1, 0, 0, 0).to_vec();
    backedge.extend([mov(1, 0x81), 0xbf82fffc]);
    for (code, size, reason) in [
        (vec![mov(1, 15), END], 1, "undefined initial register s15"),
        (vec![mov(1, 0x102), END], 1, "undefined initial register v2"),
        (vec![0xbf840000, END], 1, "undefined initial register SCC"),
        (join, 64, "undefined initial register v1"),
        (backedge, 64, "undefined initial register v1"),
        (vec![0xbefe0480, END], 1, "partial wave"),
    ] {
        let mut words = launch([size, 1, 1], &desc, 0);
        direct(&mut words, [1, 1, 1]);
        label(&mut words, 9);
        let (mut r, mut p, s) = setup(&words, &code);
        failed(&mut r, &mut p, &s, reason);
        assert_eq!(read(&r, &p, DATA, 1), [0xa5a5a5a5]);
    }
}

// S35 ln17: `ShaderClear` and another LN kernel write their store data (or the
// v_sad_u32 input) after a bounds-check EXEC narrowing and read it under the
// same EXEC. A narrowed EXEC only keeps lanes that were active, so those lanes
// are defined; any other EXEC write may enable lanes the write never reached.
const V_CMP_GT_U32_16_V0: u32 = 0x7d880090; // vcc = 16 > v0
const V_CMPX_GT_U32_16_V0: u32 = 0x7da80090; // exec = vcc = 16 > v0
const S_AND_SAVEEXEC_S4_VCC: u32 = 0xbe84246a;
const S_AND_EXEC_EXEC_VCC: u32 = 0x87fe6a7e;
const S_MOV_EXEC_S4: u32 = 0xbefe0404;
const S_ANDN2_EXEC_S4_EXEC: u32 = 0x8afe7e04;
const S_MOV_EXEC_ALL: u32 = 0xbefe04c1;

#[test]
fn readfirstlane_with_empty_exec_requires_a_whole_wave_definition() {
    // READFIRSTLANE reads lane zero with EXEC=0. A write under that EXEC
    // initializes no lane; restoring EXEC must not publish interpreter zeros.
    let readfirst = [0x7e080501]; // v_readfirstlane_b32 s4, v1

    // A plain clear and a bounds check that drops every lane.
    for clear in [0xbefe0480, 0x7da80080] {
        for initialized in [false, true] {
            let mut words = launch([64, 1, 1], &descriptor(DATA, 4, 2048), 0);
            direct(&mut words, [1, 1, 1]);
            label(&mut words, 9);
            let mut code = Vec::new();
            if initialized {
                code.extend([mov(1, 0xff), 0x600d]);
            }
            code.extend([clear, mov(1, 0xff), 0xdecafbad]);
            code.extend(readfirst);
            code.extend([S_MOV_EXEC_ALL, mov(2, 4)]);
            code.extend(store(2, 0, 0, 0));
            code.push(END);
            let (mut r, mut p, s) = setup(&words, &code);
            if initialized {
                let sum = r
                    .submit(&s, &mut p, &mut Time, &mut Capture::default())
                    .unwrap();
                assert_eq!(sum.executed_dispatches, 1);
                assert_eq!(read(&r, &p, DATA, 64), vec![0x600d; 64]);
                assert_eq!(read(&r, &p, LABEL, 1), [9]);
            } else {
                failed(&mut r, &mut p, &s, "undefined initial register v1");
                assert_eq!(read(&r, &p, DATA, 64), vec![0xa5a5a5a5; 64]);
                assert_eq!(read(&r, &p, LABEL, 1), [0xa5a5a5a5]);
            }
        }
    }
}

#[test]
fn vector_writes_under_a_narrowed_exec_define_the_active_lanes() {
    let narrowings: [&[u32]; 3] = [
        &[V_CMPX_GT_U32_16_V0],
        &[V_CMP_GT_U32_16_V0, S_AND_SAVEEXEC_S4_VCC],
        &[V_CMP_GT_U32_16_V0, S_AND_EXEC_EXEC_VCC],
    ];
    for narrow in narrowings {
        let mut words = launch([64, 1, 1], &descriptor(DATA, 4, 2048), 0);
        direct(&mut words, [1, 1, 1]);
        label(&mut words, 9);
        let mut code = narrow.to_vec();
        code.extend([mov(1, 0xff), 0xdecafbad]);
        code.extend(store(1, 0, 0, 0));
        code.push(END);
        let (mut r, mut p, s) = setup(&words, &code);
        let sum = r
            .submit(&s, &mut p, &mut Time, &mut Capture::default())
            .unwrap_or_else(|e| panic!("{narrow:x?}: {e:?}"));
        assert_eq!(sum.executed_dispatches, 1);
        assert_eq!(
            read(&r, &p, DATA, 64),
            [vec![0xdecafbad; 16], vec![0xa5a5a5a5; 48]].concat(),
            "{narrow:x?}"
        );
        assert_eq!(read(&r, &p, LABEL, 1), [9]);
    }
}

#[test]
fn exec_writes_that_can_enable_lanes_drop_active_lane_definitions() {
    let narrowed = [
        V_CMP_GT_U32_16_V0,
        S_AND_SAVEEXEC_S4_VCC,
        mov(1, 0xff),
        0xdecafbad,
    ];
    // Restore, else-branch flip and a plain move may each enable lanes 16..63,
    // which never received v1. A whole-wave write before the narrowing stays.
    for widen in [S_MOV_EXEC_S4, S_ANDN2_EXEC_S4_EXEC, S_MOV_EXEC_ALL] {
        let mut words = launch([64, 1, 1], &descriptor(DATA, 4, 2048), 0);
        direct(&mut words, [1, 1, 1]);
        label(&mut words, 9);
        let mut code = narrowed.to_vec();
        code.push(widen);
        code.extend(store(1, 0, 0, 0));
        code.push(END);
        let (mut r, mut p, s) = setup(&words, &code);
        failed(&mut r, &mut p, &s, "undefined initial register v1");
        assert_eq!(read(&r, &p, DATA, 1), [0xa5a5a5a5]);
    }
    let mut words = launch([64, 1, 1], &descriptor(DATA, 4, 2048), 0);
    direct(&mut words, [1, 1, 1]);
    label(&mut words, 9);
    let mut code = vec![mov(1, 0xff), 0x600d];
    code.extend(narrowed);
    code.push(S_MOV_EXEC_S4);
    code.extend(store(1, 0, 0, 0));
    code.push(END);
    let (mut r, mut p, s) = setup(&words, &code);
    r.submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
    assert_eq!(
        read(&r, &p, DATA, 64),
        [vec![0xdecafbad; 16], vec![0x600d; 48]].concat()
    );
}

// Every CI MUBUF/MTBUF load/store, with an independent opcode-based oracle for
// VDATA direction and width. Formats use 32-bit UINT components and identity
// DST_SEL so register values and memory bytes have simple analytic expectations.
fn buffer_forms() -> Vec<(&'static str, [u32; 2], u8, bool, usize)> {
    let mut forms = Vec::new();
    for (typed, table) in [
        (false, opgpu_gcn::opcodes::MUBUF),
        (true, opgpu_gcn::opcodes::MTBUF),
    ] {
        for &(op, name) in table {
            let (width, store, bytes) = match op {
                0..=3 => (op as u8 + 1, false, (op as usize + 1) * 4),
                4..=7 => (op as u8 - 3, true, (op as usize - 3) * 4),
                8 | 9 if !typed => (1, false, 1),
                10 | 11 if !typed => (1, false, 2),
                12 if !typed => (1, false, 4),
                13 if !typed => (2, false, 8),
                14 if !typed => (4, false, 16),
                15 if !typed => (3, false, 12),
                24 if !typed => (1, true, 1),
                26 if !typed => (1, true, 2),
                28 if !typed => (1, true, 4),
                29 if !typed => (2, true, 8),
                30 if !typed => (4, true, 16),
                31 if !typed => (3, true, 12),
                _ => {
                    assert!(
                        !name.contains("_load_") && !name.contains("_store_"),
                        "missing buffer fixture: {name}"
                    );
                    continue; // Atomics and cache operations are not loads/stores.
                }
            };
            let word0 = if typed {
                0xe8000000 | 4 << 23 | 14 << 19 | u32::from(op) << 16
            } else {
                0xe0000000 | u32::from(op) << 18
            };
            forms.push((name, [word0 | 1 << 13, 0x80000100], width, store, bytes));
        }
    }
    assert_eq!(forms.len(), 30);
    forms
}

fn vector_descriptor() -> [u32; 4] {
    // Leave room in each record for the load-result stores at byte offset 64.
    let mut desc = descriptor(DATA, 128, 64);
    desc[3] = 14 << 15 | 4 << 12 | 0xfac;
    desc
}

#[test]
fn all_buffer_stores_require_every_vdata_input_before_publication() {
    for (name, inst, width, is_store, _) in buffer_forms() {
        if !is_store {
            continue;
        }
        for missing in 1..=width {
            let mut words = launch([1, 1, 1], &vector_descriptor(), 0);
            direct(&mut words, [1, 1, 1]);
            // Reproduce the review: an implicit zero must never satisfy a wait
            // and allow the following EOP and submit completion to publish.
            packet(
                &mut words,
                op::WAIT_REG_MEM,
                &[0x13, DATA as u32, 0, 0, !0, 0],
            );
            label(&mut words, 9);
            let mut code: Vec<_> = (1..=width)
                .filter(|&v| v != missing)
                .map(|v| mov(v, 0x80))
                .collect();
            code.extend(inst);
            code.push(END);
            let (mut r, mut p, s) = setup(&words, &code);
            let c = failed(
                &mut r,
                &mut p,
                &s,
                &format!("undefined initial register v{missing}"),
            );
            assert_eq!(read(&r, &p, DATA, 4), [0xa5a5a5a5; 4], "{name}");
            assert_eq!(read(&r, &p, LABEL, 1), [0xa5a5a5a5], "{name}");
            assert!(
                !c.events.iter().any(|e| matches!(e, Event::Label { .. })),
                "{name}"
            );
            assert_eq!(r.last_summary.executed_dispatches, 0, "{name}");
        }
    }
}

#[test]
fn all_buffer_forms_validate_address_resource_offset_and_data_extents() {
    for (name, inst, width, is_store, _) in buffer_forms() {
        let inputs: Vec<_> = if is_store {
            (1..=width).map(|v| mov(v, 0x81)).collect()
        } else {
            Vec::new()
        };
        for (word0, word1, reason) in [
            (inst[0], inst[1] | 6, "undefined initial register v6"),
            (inst[0] | 1 << 12, inst[1], "undefined initial register v1"),
            (inst[0], inst[1] | 1 << 16, "undefined initial register s4"),
            (
                inst[0],
                (inst[1] & 0x00ffffff) | 15 << 24,
                "undefined initial register s15",
            ),
            (
                inst[0],
                (inst[1] & !0xff00) | u32::from(9 - width) << 8,
                "VGPR outside allocation",
            ),
        ] {
            let mut words = launch([1, 1, 1], &vector_descriptor(), 0);
            direct(&mut words, [1, 1, 1]);
            label(&mut words, 9);
            let mut code = inputs.clone();
            // The paired index/offset case reads v0 and v1. Keep v1 undefined
            // even for stores by moving their initialized VDATA to v[2:5].
            let word1 = if word0 & (1 << 12) != 0 {
                code = if is_store {
                    (2..2 + width).map(|v| mov(v, 0x81)).collect()
                } else {
                    Vec::new()
                };
                (word1 & !0xff00) | 2 << 8
            } else {
                word1
            };
            code.extend([word0, word1, END]);
            let (mut r, mut p, s) = setup(&words, &code);
            failed(&mut r, &mut p, &s, reason);
            assert_eq!(read(&r, &p, DATA, 4), [0xa5a5a5a5; 4], "{name}");
            assert_eq!(read(&r, &p, LABEL, 1), [0xa5a5a5a5], "{name}");
        }
    }
}

#[test]
fn all_buffer_loads_define_vdata_and_initialized_stores_commit_exact_bytes() {
    let values = [0x11223344, 0x55667718, 0x61722329, 0x31425365];
    for (name, inst, width, is_store, bytes) in buffer_forms() {
        for mode in [0, 1 << 12, 1 << 13, 3 << 12] {
            let mut words = launch([1, 1, 1], &vector_descriptor(), 0);
            direct(&mut words, [1, 1, 1]);
            label(&mut words, 9);
            let mut code = vec![mov(6, 0x80), mov(7, 0x80)];
            if is_store {
                for v in 1..=width {
                    code.extend([mov(v, 0xff), values[usize::from(v - 1)]]);
                }
            }
            // With neither address flag, VADDR is unused, even out of allocation.
            code.extend([
                (inst[0] & !(3 << 12)) | mode,
                inst[1] | if mode == 0 { 255 } else { 6 },
            ]);
            if !is_store {
                for v in 1..=width {
                    code.extend(store(v, 0, 0, 64 + u16::from(v - 1) * 4));
                }
            }
            code.push(END);
            let (mut r, mut p, s) = setup(&words, &code);
            if !is_store {
                p.write(1, 0x8000, &to_bytes(&values)).unwrap();
            }
            let mut c = Capture::default();
            let sum = r
                .submit(&s, &mut p, &mut Time, &mut c)
                .unwrap_or_else(|e| panic!("{name} address mode {mode:#x}: {e:?}"));
            assert_eq!(sum.executed_dispatches, 1, "{name}");
            let (offset, expected) = if is_store {
                let mut expected = vec![0xa5; 20];
                expected[..bytes].copy_from_slice(&to_bytes(&values)[..bytes]);
                (0, expected)
            } else {
                let mut expected = values[..usize::from(width)].to_vec();
                if bytes < 4 {
                    expected[0] &= (1 << (bytes * 8)) - 1;
                }
                expected.push(0xa5a5a5a5);
                (64, to_bytes(&expected))
            };
            let mut actual = vec![0; expected.len()];
            r.device
                .mappings
                .read(&p, 1, DATA + offset, &mut actual)
                .unwrap();
            assert_eq!(actual, expected, "{name} address mode {mode:#x}");
            assert_eq!(read(&r, &p, LABEL, 1), [9]);
            assert!(c
                .events
                .iter()
                .any(|e| matches!(e, Event::SubmitComplete { .. })));
        }
    }
}

#[test]
fn bounded_scalar_loop_defines_its_inputs_before_use() {
    let mut words = launch([1, 1, 1], &descriptor(DATA, 4, 2048), 0);
    direct(&mut words, [1, 1, 1]);
    // s_mov_b32 s4,1; add s4,s4,1; cmp_lt s4,10; cbranch_scc1 add;
    // v_mov_b32 v1,s4; store; end.
    let mut code = vec![0xbe840381, 0x80048104, 0xbf0a8a04, 0xbf85fffd, mov(1, 4)];
    code.extend(store(1, 0, 0, 0));
    code.push(END);
    let (mut r, mut p, s) = setup(&words, &code);
    r.submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap();
    assert_eq!(read(&r, &p, DATA, 2), [10, 0xa5a5a5a5]);
}

#[test]
fn scalar_buffer_loads_define_fresh_sgprs_and_zero_clamped_words() {
    // All five CI scalar buffer widths, fresh s16 onward, including an empty
    // descriptor, a partial load and a complete load. The output buffer and
    // label make both admission and the interpreter observable.
    for (opcode, width) in [(8, 1), (9, 2), (10, 4), (11, 8), (12, 16)] {
        for available in [0, 1, width] {
            let mut users = descriptor(DATA, 0, available * 4).to_vec();
            users.extend(descriptor(DATA + 0x1000, 0, 64));
            let mut words = launch([1, 1, 1], &users, 0);
            sh(&mut words, 0x2e12, &[1 | 3 << 6]); // 32 SGPRs
            let source: Vec<_> = (0..width).map(|k| 0x1234_0000 + k).collect();
            write(&mut words, DATA, &source);
            direct(&mut words, [1, 1, 1]);
            label(&mut words, 0x76543210);
            let mut code = vec![0xc0000100 | opcode << 22 | 16 << 15];
            for k in 0..width {
                code.push(mov(1, 16 + k));
                code.extend(store(1, 0, 4, k as u16 * 4));
            }
            code.push(END);
            let (mut r, mut p, submit) = setup(&words, &code);
            r.submit(&submit, &mut p, &mut Time, &mut Capture::default())
                .unwrap();
            let want: Vec<_> = (0..width)
                .map(|k| if k < available { source[k as usize] } else { 0 })
                .collect();
            assert_eq!(
                read(&r, &p, DATA + 0x1000, width as usize),
                want,
                "opcode={opcode} available={available}"
            );
            assert_eq!(read(&r, &p, LABEL, 1), [0x76543210]);
        }
    }
}

#[test]
fn scalar_buffer_admission_still_requires_descriptor_and_offset_inputs() {
    for (instruction, missing) in [
        (0xc2080900, "s8"),  // s_buffer_load_dword s16, s[8:11], 0
        (0xc208000f, "s15"), // s_buffer_load_dword s16, s[0:3], s15
    ] {
        let mut words = launch([1, 1, 1], &descriptor(DATA, 0, 4), 0);
        sh(&mut words, 0x2e12, &[1 | 3 << 6]);
        direct(&mut words, [1, 1, 1]);
        let (mut r, mut p, submit) = setup(&words, &[instruction, END]);
        failed(
            &mut r,
            &mut p,
            &submit,
            &format!("undefined initial register {missing}"),
        );
    }
}

/// Discovery (OPGPU_DISCOVERY=1) skips a dispatch whose admission or
/// interpreter refuses it, keeps executing the submit and publishes later
/// labels. The identical submit fails without discovery. Memory faults keep
/// failing the submit in both modes.
#[test]
fn discovery_skips_a_refused_dispatch_and_publishes_a_later_label() {
    const SECOND: u64 = CODE + 0x100;
    let desc = descriptor(DATA, 4, 2048);
    for (refused, reason) in [
        (vec![0xbf900000, END], "s_sendmsg"), // message: admission
        (vec![0xbf82ffff], "StepLimit"),      // s_branch -1: interpreter
    ] {
        // The refused program at CODE, an admitted store at CODE + 0x100.
        let mut code = refused.clone();
        code.resize(64, END);
        code.extend([mov(1, 0xff), 0x600d_cafe]);
        code.extend(store(1, 0, 0, 0));
        code.push(END);
        let mut words = launch([1, 1, 1], &desc, 0);
        direct(&mut words, [1, 1, 1]);
        sh(
            &mut words,
            0x2e0c,
            &[(SECOND >> 8) as u32, (SECOND >> 40) as u32],
        );
        direct(&mut words, [1, 1, 1]);
        label(&mut words, 9);
        for enabled in [false, true] {
            let (mut r, mut p, s) = setup(&words, &code);
            if !enabled {
                failed(&mut r, &mut p, &s, reason);
                assert_eq!(read(&r, &p, LABEL, 1), [0xa5a5a5a5]);
                assert_eq!(read(&r, &p, DATA, 1), [0xa5a5a5a5]);
                continue;
            }
            let mut inventory = inventory::Inventory::default();
            inventory.enable_discovery();
            r.inventory = Some(inventory);
            let mut c = Capture::default();
            let sum = r.submit(&s, &mut p, &mut Time, &mut c).unwrap();
            assert_eq!((sum.skipped_dispatches, sum.executed_dispatches), (1, 1));
            assert_eq!(read(&r, &p, DATA, 2), [0x600d_cafe, 0xa5a5a5a5]);
            assert_eq!(read(&r, &p, LABEL, 1), [9]);
            assert!(c
                .events
                .iter()
                .any(|e| matches!(e, Event::Label { value: 9, .. })));
            assert!(c
                .events
                .iter()
                .any(|e| matches!(e, Event::SubmitComplete { .. })));
            let actions: Vec<_> = c.logs.iter().map(|l| l.action).collect();
            assert!(actions.contains(&"discovery_skipped"), "{actions:?}");
            assert!(actions.contains(&"executed_compute"), "{actions:?}");
            let summary = r.inventory.as_ref().unwrap().summary();
            assert_eq!(summary["skipped"]["total"], 1);
            let signature = &summary["skipped"]["records"][0]["signature"];
            assert_eq!(signature["operation"], "dispatch");
            assert!(
                signature["reason"].as_str().unwrap().contains(reason),
                "{signature}"
            );
            // The ingress census applies the same static launch/program gate;
            // the interpreter's dynamic step limit is only observed live.
            let launches: Vec<_> = summary["requirements"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["requirement"]["gate"] == "compute_admission")
                .collect();
            let count = |name: &str| -> u64 {
                launches
                    .iter()
                    .map(|r| r["counts"][name].as_u64().unwrap())
                    .sum()
            };
            assert_eq!(count("decoded"), 2, "{launches:?}");
            let refused = u64::from(reason == "s_sendmsg");
            assert_eq!(count("refused"), refused, "{launches:?}");
            assert_eq!(count("admitted"), 2 - refused, "{launches:?}");
        }
    }
}

/// An unreadable program address is a refusal of the dispatch in discovery
/// (the host never reads the program), with the address in its reason. Without
/// discovery the submit still fails with the address fault.
#[test]
fn discovery_skips_a_dispatch_whose_program_address_is_unmapped() {
    const UNMAPPED: u64 = 0xdead_0000;
    let mut words = launch([1, 1, 1], &descriptor(DATA, 4, 2048), 0);
    sh(
        &mut words,
        0x2e0c,
        &[(UNMAPPED >> 8) as u32, (UNMAPPED >> 40) as u32],
    );
    direct(&mut words, [1, 1, 1]);
    label(&mut words, 9);
    for enabled in [false, true] {
        let (mut r, mut p, s) = setup(&words, &[END]);
        if !enabled {
            failed(&mut r, &mut p, &s, "BadAddress");
            assert_eq!(read(&r, &p, LABEL, 1), [0xa5a5a5a5]);
            continue;
        }
        let mut inventory = inventory::Inventory::default();
        inventory.enable_discovery();
        r.inventory = Some(inventory);
        let mut c = Capture::default();
        let sum = r.submit(&s, &mut p, &mut Time, &mut c).unwrap();
        assert_eq!((sum.skipped_dispatches, sum.executed_dispatches), (1, 0));
        assert_eq!(read(&r, &p, LABEL, 1), [9]);
        let summary = r.inventory.as_ref().unwrap().summary();
        let reason = summary["skipped"]["records"][0]["signature"]["reason"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            reason.starts_with("skipped_shader_program_unreadable: CS program va=0xdead0000"),
            "{reason}"
        );
    }
}

#[test]
fn discovery_keeps_failing_compute_memory_faults() {
    // An unmapped store destination is a memory fault, never a skip.
    let mut words = launch([1, 1, 1], &descriptor(0x90_0000, 4, 2048), 0);
    direct(&mut words, [1, 1, 1]);
    label(&mut words, 9);
    let mut code = vec![mov(1, 0xff), 7];
    code.extend(store(1, 0, 0, 0));
    code.push(END);
    for enabled in [false, true] {
        let (mut r, mut p, s) = setup(&words, &code);
        if enabled {
            let mut inventory = inventory::Inventory::default();
            inventory.enable_discovery();
            r.inventory = Some(inventory);
        }
        let c = failed(&mut r, &mut p, &s, "BadAddress");
        assert!(!c.logs.iter().any(|l| l.action == "discovery_skipped"));
        assert_eq!(read(&r, &p, LABEL, 1), [0xa5a5a5a5]);
    }
}
