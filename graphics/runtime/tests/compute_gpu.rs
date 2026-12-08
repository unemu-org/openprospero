// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! S35 GPU compute, phase 1 (docs/research/s35-gpu-compute.md): authored gfx701
//! buffer kernels on the Vulkan compute route. Tests marked #[ignore] need a
//! Vulkan device (MoltenVK on macOS); run them with `-- --include-ignored`.
//! ComputeRoute::Compare runs the interpreter too and fails the dispatch unless
//! both routes stage the same bytes.
use opgpu_pm4::{header::pkt3, opcode as op, words::to_bytes};
use opgpu_runtime::{compute_gpu::ComputeRoute, draw::DrawEngine, *};

include!("support/compute_gpu_kernels.rs");

const IB: u64 = 0x10000;
const CODE: u64 = 0x20000;
const LABEL: u64 = 0x60000;
const DATA: u64 = 0x100000;
const ALIAS: u64 = 0x2000000;
const UNMAPPED: u64 = 0x3000000;
const DATA_OFFSET: u64 = 0x10000;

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
/// DATA (and its alias ALIAS) map `data_bytes` of backing 1 at DATA_OFFSET.
fn setup(
    words: &[u32],
    code: &[u32],
    data_bytes: u64,
    route: ComputeRoute,
) -> (Runtime, PageImages, Submit) {
    let mut r = Runtime::default();
    r.create(1).unwrap();
    r.lane.draws = Some(DrawEngine::default().with_compute_route(route));
    let mut p = PageImages::default();
    p.insert(1, 0, vec![0xa5; (DATA_OFFSET + data_bytes) as usize])
        .unwrap();
    p.write(1, 0, &to_bytes(words)).unwrap();
    p.write(1, 0x4000, &to_bytes(code)).unwrap();
    for (va, off, len) in [
        (IB, 0, 0x3000),
        (CODE, 0x4000, code.len() as u64 * 4),
        (LABEL, 0xb000, 64),
        (DATA, DATA_OFFSET, data_bytes),
        (ALIAS, DATA_OFFSET, data_bytes),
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
fn stats(r: &Runtime) -> opgpu_runtime::compute_gpu::ComputeStats {
    r.lane.draws.as_ref().unwrap().compute_stats().clone()
}
fn run(r: &mut Runtime, p: &mut PageImages, s: &Submit) -> Capture {
    let mut c = Capture::default();
    r.submit(s, p, &mut Time, &mut c).unwrap();
    c
}

#[test]
#[ignore = "needs a Vulkan device"]
fn fill_matches_the_interpreter_for_partial_waves_and_groups() {
    for (threads, grid) in [(1, 1), (31, 1), (48, 3), (64, 7), (65, 1), (1024, 1)] {
        let desc = descriptor(DATA, 4, 4096);
        let mut words = launch([threads, 1, 1], &desc, 1 << 7);
        direct(&mut words, [grid, 1, 1]);
        label(&mut words, 0x12345678);
        let (mut r, mut p, s) = setup(&words, FILL, 0x4000, ComputeRoute::Compare);
        let c = run(&mut r, &mut p, &s);
        assert!(c
            .logs
            .iter()
            .any(|l| l.action == "executed_compute_compared"));
        let mut expected = vec![0xa5a5a5a5; 64 * grid as usize + threads as usize + 1];
        for g in 0..grid as usize {
            for t in 0..threads as usize {
                expected[g * 64 + t] = 0xdecafbad;
            }
        }
        assert_eq!(
            read(&r, &p, DATA, expected.len()),
            expected,
            "{threads}x{grid}"
        );
        assert_eq!(read(&r, &p, LABEL, 1), [0x12345678]);
        assert_eq!(stats(&r).compared_dispatches, 1);
        assert!(stats(&r).refusals.is_empty(), "{:?}", stats(&r).refusals);
    }
}

#[test]
#[ignore = "needs a Vulkan device"]
fn copy_reads_current_memory_and_later_dispatches_see_gpu_stores() {
    let mut users = descriptor(DATA, 4, 1024).to_vec();
    users.extend(descriptor(DATA + 0x1000, 4, 1024));
    let mut words = launch([64, 1, 1], &users, 1 << 7);
    direct(&mut words, [4, 1, 1]);
    // The second copy reads the first one's output: the commit precedes it.
    sh(&mut words, 0x2e40, &descriptor(DATA + 0x1000, 4, 1024));
    sh(&mut words, 0x2e44, &descriptor(DATA + 0x2000, 4, 1024));
    direct(&mut words, [4, 1, 1]);
    let values: Vec<u32> = (0..256).map(|i| (i * 13 + 19) ^ 0x51515151).collect();
    for route in [ComputeRoute::Gpu, ComputeRoute::Compare] {
        let (mut r, mut p, s) = setup(&words, COPY, 0x4000, route);
        p.write(1, DATA_OFFSET, &to_bytes(&values)).unwrap();
        let c = run(&mut r, &mut p, &s);
        let xored: Vec<u32> = values.iter().map(|v| v ^ 0x5a5a5a5a).collect();
        assert_eq!(read(&r, &p, DATA + 0x1000, 256), xored);
        assert_eq!(read(&r, &p, DATA + 0x2000, 256), values);
        let s = stats(&r);
        assert!(s.refusals.is_empty(), "{:?}", s.refusals);
        if route == ComputeRoute::Gpu {
            assert_eq!(s.gpu_dispatches, 2);
            assert_eq!(s.interpreter_dispatches, 0);
            assert!(c.logs.iter().any(|l| l.action == "executed_compute_gpu"));
        } else {
            assert_eq!(s.compared_dispatches, 2);
        }
    }
}

#[test]
#[ignore = "needs a Vulkan device"]
fn ids_strided_bytes_and_scalar_loads_match_the_interpreter() {
    // Local and workgroup IDs with COMPUTE_START offsets (compute_ids.s).
    let desc = descriptor(DATA, 24, 256);
    let mut words = launch([4, 2, 2], &desc, 7 << 7 | 2 << 11);
    sh(&mut words, 0x2e04, &[1, 2, 3]);
    packet(&mut words, op::DISPATCH_DIRECT, &[3, 4, 5, 1]);
    let ids: Vec<u32> = include!("support/compute_ids.inc");
    let (mut r, mut p, s) = setup(&words, &ids, 0x4000, ComputeRoute::Compare);
    run(&mut r, &mut p, &s);
    assert_eq!(read(&r, &p, DATA, 6), [0, 0, 0, 1, 2, 3]);
    assert_eq!(stats(&r).compared_dispatches, 1);

    // Dword, byte and unaligned short stores into 16-byte records.
    let mut words = launch([64, 1, 1], &descriptor(DATA, 16, 64), 0);
    direct(&mut words, [1, 1, 1]);
    let (mut r, mut p, s) = setup(&words, STRIDED, 0x4000, ComputeRoute::Compare);
    run(&mut r, &mut p, &s);
    let record = read(&r, &p, DATA + 16 * 7, 4);
    assert_eq!(record, [0x107, 0xa5a507a5, 0xa5_0107_a5, 0xa5a5a5a5]);
    assert_eq!(stats(&r).compared_dispatches, 1);

    // A scalar constant load in a store program (the R-M7 wave barrier).
    let mut users = descriptor(DATA, 4, 64).to_vec();
    users.extend(descriptor(DATA + 0x1000, 4, 4));
    let mut words = launch([64, 1, 1], &users, 0);
    direct(&mut words, [1, 1, 1]);
    let (mut r, mut p, s) = setup(&words, SCALAR_THEN_STORE, 0x4000, ComputeRoute::Compare);
    p.write(1, DATA_OFFSET + 0x1000, &1000u32.to_le_bytes())
        .unwrap();
    run(&mut r, &mut p, &s);
    let expected: Vec<u32> = (1000..1064).collect();
    assert_eq!(read(&r, &p, DATA, 64), expected);
}

#[test]
#[ignore = "needs a Vulkan device"]
fn full_hd_clear_runs_on_the_gpu_beyond_the_interpreter_budget() {
    const W: u32 = 1920;
    const H: u32 = 1080;
    let bytes = u64::from(W * H) * 4;
    let mut words = launch([8, 8, 1], &descriptor(DATA, 4, W * H), 3 << 7 | 1 << 11);
    direct(&mut words, [W / 8, H / 8, 1]);
    label(&mut words, 9);
    let (mut r, mut p, s) = setup(&words, CLEAR, bytes + 4, ComputeRoute::Gpu);
    let c = run(&mut r, &mut p, &s);
    assert!(c.logs.iter().any(|l| l.action == "executed_compute_gpu"));
    let mut out = vec![0; bytes as usize + 4];
    r.device.mappings.read(&p, 1, DATA, &mut out).unwrap();
    assert!(out[..bytes as usize]
        .as_chunks::<4>()
        .0
        .iter()
        .all(|v| u32::from_le_bytes(*v) == 0x3f800000));
    assert_eq!(out[bytes as usize..], [0xa5; 4]);
    assert_eq!(read(&r, &p, LABEL, 1), [9]);
    assert_eq!(stats(&r).gpu_dispatches, 1);
    // The interpreter route refuses the same dispatch by its thread budget.
    let (mut r, mut p, s) = setup(&words, CLEAR, bytes + 4, ComputeRoute::Interpreter);
    let e = r
        .submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap_err();
    assert!(
        format!("{e:?}").contains("thread budget exhausted"),
        "{e:?}"
    );
}

#[test]
#[ignore = "needs a Vulkan device"]
fn discarded_gpu_runs_fall_back_to_the_interpreter() {
    // Two VAs reaching one physical byte: the GPU run is discarded whole and the
    // interpreter's ordered stores decide the bytes.
    let mut users = descriptor(DATA, 4, 64).to_vec();
    users.extend(descriptor(ALIAS, 4, 64));
    let mut words = launch([64, 1, 1], &users, 0);
    direct(&mut words, [1, 1, 1]);
    let (mut r, mut p, s) = setup(&words, ALIAS_STORE, 0x4000, ComputeRoute::Gpu);
    let c = run(&mut r, &mut p, &s);
    assert!(c.logs.iter().any(|l| l.action == "executed_compute"));
    assert_eq!(read(&r, &p, DATA, 64), (0..64).collect::<Vec<_>>());
    let st = stats(&r);
    assert_eq!((st.gpu_dispatches, st.interpreter_dispatches), (0, 1));
    assert_eq!(
        st.refusals.keys().collect::<Vec<_>>(),
        ["GPU stores reach one physical byte through two VAs"]
    );
    // A store outside the MAPs: the interpreter reports its exact fault.
    let mut words = launch([64, 1, 1], &descriptor(UNMAPPED, 4, 64), 1 << 7);
    direct(&mut words, [1, 1, 1]);
    let (mut r, mut p, s) = setup(&words, FILL, 0x4000, ComputeRoute::Gpu);
    let e = r
        .submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap_err();
    assert!(matches!(e, Fault::BadAddress { va: UNMAPPED, .. }), "{e:?}");
    assert_eq!(
        stats(&r).refusals.keys().collect::<Vec<_>>(),
        ["GPU store outside writable MAPs"]
    );
}

#[test]
#[ignore = "needs a Vulkan device"]
fn gpu_faults_discard_the_run_and_the_interpreter_reports_the_fault() {
    // A load from an unmapped VA raises the recompiler's memory fault on the GPU.
    let mut users = descriptor(UNMAPPED, 4, 64).to_vec();
    users.extend(descriptor(DATA, 4, 64));
    let mut words = launch([64, 1, 1], &users, 1 << 7);
    direct(&mut words, [1, 1, 1]);
    let (mut r, mut p, s) = setup(&words, COPY, 0x4000, ComputeRoute::Gpu);
    let e = r
        .submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap_err();
    assert!(matches!(e, Fault::BadAddress { va: UNMAPPED, .. }), "{e:?}");
    assert_eq!(read(&r, &p, DATA, 1), [0xa5a5a5a5]);
    assert_eq!(
        stats(&r).refusals.keys().collect::<Vec<_>>(),
        ["GPU run reported a fault"]
    );
    // The next dispatch on the same engine starts with a clear status.
    let mut words = launch([64, 1, 1], &descriptor(DATA, 4, 64), 1 << 7);
    direct(&mut words, [1, 1, 1]);
    let (_, mut p2, s2) = setup(&words, FILL, 0x4000, ComputeRoute::Gpu);
    let mut r2 = r;
    run(&mut r2, &mut p2, &s2);
    assert_eq!(read(&r2, &p2, DATA, 64), vec![0xdecafbad; 64]);
    assert_eq!(stats(&r2).gpu_dispatches, 1);
}

#[test]
fn recompiler_refusals_stay_on_the_interpreter_without_a_device() {
    // A load after a vector store (R-M1) is refused by the recompiler before any
    // Vulkan work, so this runs without a device.
    let mut words = launch([64, 1, 1], &descriptor(DATA, 4, 128), 0);
    direct(&mut words, [1, 1, 1]);
    let (mut r, mut p, s) = setup(&words, LOAD_AFTER_STORE, 0x4000, ComputeRoute::Gpu);
    let c = run(&mut r, &mut p, &s);
    assert!(c.logs.iter().any(|l| l.action == "executed_compute"));
    assert_eq!(read(&r, &p, DATA, 2), [7, 7]);
    let st = stats(&r);
    assert_eq!((st.gpu_dispatches, st.interpreter_dispatches), (0, 1));
    assert_eq!(st.refusals.get("recompiler refusal"), Some(&1));
    // Compare mode requires the GPU route: a refusal fails the dispatch.
    let (mut r, mut p, s) = setup(&words, LOAD_AFTER_STORE, 0x4000, ComputeRoute::Compare);
    let e = r
        .submit(&s, &mut p, &mut Time, &mut Capture::default())
        .unwrap_err();
    assert!(
        format!("{e:?}").contains("compute compare: GPU route refused: recompiler refusal"),
        "{e:?}"
    );
}

#[test]
fn lds_programs_stay_on_the_interpreter_workgroups_without_a_device() {
    // The shared admission takes LDS and s_barrier for the interpreter's
    // workgroups (compute_lds.rs); the GPU route refuses both before translation,
    // so this runs without a device and the interpreter decides the dispatch.
    let code: Vec<u32> = include!("support/lds/reduce.inc");
    let input: Vec<u32> = (0..1024u32).map(|i| i.wrapping_mul(0x9e37_79b9)).collect();
    let mut users = descriptor(DATA, 4, 1024).to_vec();
    users.extend(descriptor(DATA + 0x1000, 4, 4));
    let mut words = Vec::new();
    sh(&mut words, 0x2e07, &[256, 1, 1]);
    sh(
        &mut words,
        0x2e0c,
        &[(CODE >> 8) as u32, (CODE >> 40) as u32],
    );
    // RSRC2: user SGPRs, TGID_X and LDS_SIZE = 2 (1 KiB per workgroup).
    sh(
        &mut words,
        0x2e12,
        &[3 | 2 << 6, (users.len() as u32) << 1 | 1 << 7 | 2 << 15],
    );
    sh(&mut words, 0x2e40, &users);
    direct(&mut words, [4, 1, 1]);
    label(&mut words, 0x600d);
    let (mut r, mut p, s) = setup(&words, &code, 0x2000, ComputeRoute::Gpu);
    p.write(1, DATA_OFFSET, &to_bytes(&input)).unwrap();
    let c = run(&mut r, &mut p, &s);
    assert!(c.logs.iter().any(|l| l.action == "executed_compute"));
    let expected: Vec<u32> = input
        .chunks(256)
        .map(|g| g.iter().fold(0u32, |a, &v| a.wrapping_add(v)))
        .collect();
    assert_eq!(read(&r, &p, DATA + 0x1000, 4), expected);
    assert_eq!(read(&r, &p, LABEL, 1), [0x600d]);
    let st = stats(&r);
    assert_eq!((st.gpu_dispatches, st.interpreter_dispatches), (0, 1));
    assert_eq!(
        st.refusals.get("compute LDS on the GPU route is phase 2"),
        Some(&1)
    );
}

#[test]
fn interpreter_route_is_the_library_default() {
    assert_eq!(
        DrawEngine::default().compute_route,
        ComputeRoute::Interpreter
    );
    let mut words = launch([64, 1, 1], &descriptor(DATA, 4, 128), 1 << 7);
    direct(&mut words, [1, 1, 1]);
    let (mut r, mut p, s) = setup(&words, FILL, 0x4000, ComputeRoute::default());
    let c = run(&mut r, &mut p, &s);
    assert!(c.logs.iter().any(|l| l.action == "executed_compute"));
    assert_eq!(read(&r, &p, DATA, 1), [0xdecafbad]);
    let st = stats(&r);
    assert_eq!((st.gpu_dispatches, st.interpreter_dispatches), (0, 1));
    assert!(st.refusals.is_empty());
}

#[test]
fn loops_fall_back_before_vulkan_and_never_publish_on_step_limit() {
    for code in [STORE_THEN_LOOP, &[0xbf82ffff]] {
        let mut users = descriptor(DATA, 4, 64).to_vec();
        users.push(1); // STORE_THEN_LOOP's exit condition never becomes true.
        let mut words = launch([1, 1, 1], &users, 0);
        direct(&mut words, [1, 1, 1]);
        label(&mut words, 9);
        let (mut r, mut p, s) = setup(&words, code, 0x1000, ComputeRoute::Gpu);
        let e = r
            .submit(&s, &mut p, &mut Time, &mut Capture::default())
            .unwrap_err();
        assert!(format!("{e:?}").contains("StepLimit"), "{e:?}");
        assert_eq!(read(&r, &p, DATA, 1), [0xa5a5a5a5]);
        assert_eq!(read(&r, &p, LABEL, 1), [0xa5a5a5a5]);
        assert_eq!(stats(&r).gpu_dispatches, 0);
        assert_eq!(
            stats(&r)
                .refusals
                .get("GPU compute loop without a proven bound"),
            Some(&1)
        );
    }
    // The same conditional loop terminates for another input; fallback still
    // executes it correctly, including the store and following EOP.
    let mut users = descriptor(DATA, 4, 64).to_vec();
    users.push(0);
    let mut words = launch([1, 1, 1], &users, 0);
    direct(&mut words, [1, 1, 1]);
    label(&mut words, 9);
    let (mut r, mut p, s) = setup(&words, STORE_THEN_LOOP, 0x1000, ComputeRoute::Gpu);
    run(&mut r, &mut p, &s);
    assert_eq!(read(&r, &p, DATA, 1), [0]);
    assert_eq!(read(&r, &p, LABEL, 1), [9]);
    assert_eq!(stats(&r).interpreter_dispatches, 1);
    assert_eq!(stats(&r).gpu_dispatches, 0);
}

#[test]
#[ignore = "needs a Vulkan device"]
fn racing_byte_stores_never_invent_values() {
    // Each of 256 workgroups has two lanes writing 1 and 2 to its low byte.
    // Either winner is legal; 3 (the former AND/OR interleaving) is not.
    // Repeat dispatches to exercise contention while verifying that the three
    // unmarked neighboring bytes retain their original contents.
    let mut words = launch([2, 1, 1], &descriptor(DATA, 4, 256), 1 << 7);
    for _ in 0..16 {
        direct(&mut words, [256, 1, 1]);
    }
    let (mut r, mut p, s) = setup(&words, RACING_BYTES, 0x1000, ComputeRoute::Gpu);
    run(&mut r, &mut p, &s);
    for value in read(&r, &p, DATA, 256) {
        assert!(
            value == 0xa5a5a501 || value == 0xa5a5a502,
            "invented byte: {value:#x}"
        );
    }
    assert_eq!(stats(&r).gpu_dispatches, 16);
    assert!(stats(&r).refusals.is_empty(), "{:?}", stats(&r));
}

#[test]
#[ignore = "needs a Vulkan device"]
fn adjacent_byte_writers_preserve_each_others_bytes() {
    let mut words = launch([64, 1, 1], &descriptor(DATA, 1, 64), 0);
    direct(&mut words, [1, 1, 1]);
    let (mut r, mut p, s) = setup(&words, PACKED_BYTES, 0x1000, ComputeRoute::Compare);
    run(&mut r, &mut p, &s);
    let mut bytes = vec![0; 68];
    r.device.mappings.read(&p, 1, DATA, &mut bytes).unwrap();
    assert_eq!(bytes[..64], (1..=64).collect::<Vec<u8>>());
    assert_eq!(bytes[64..], [0xa5; 4]);
    assert_eq!(stats(&r).compared_dispatches, 1);
}
