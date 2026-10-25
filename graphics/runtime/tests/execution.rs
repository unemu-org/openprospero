// SPDX-License-Identifier: BSD-2-Clause
use opgpu_pm4::{
    header::{pkt3, PKT2_NOP_PAD},
    opcode as op,
    words::to_bytes,
};
use opgpu_runtime::{
    clock::{self, Clock},
    dump::{self, Dump, Record},
    fixture, *,
};
use std::{cell::RefCell, rc::Rc};

const IB: u64 = 0x4_000000;
const LABEL: u64 = 0xff8_000500;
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
struct Time(u128);
impl Clock for Time {
    fn elapsed_ns(&mut self) -> u128 {
        self.0
    }
}
fn map(va: u64, size: u64, attr: u32, offset: u64) -> Map {
    Map {
        va,
        size,
        attr,
        backing: 9,
        backing_offset: offset,
    }
}
fn eop(va: u64, data_sel: u32, int_sel: u32, data: u64, release: bool) -> Vec<u32> {
    let sel = data_sel << 29 | int_sel << 24;
    let body = if release {
        vec![
            0x514,
            sel,
            va as u32,
            (va >> 32) as u32,
            data as u32,
            (data >> 32) as u32,
        ]
    } else {
        vec![
            0x514,
            va as u32,
            (va >> 32) as u32 | sel,
            data as u32,
            (data >> 32) as u32,
        ]
    };
    packet(
        if release {
            op::RELEASE_MEM
        } else {
            op::EVENT_WRITE_EOP
        },
        &body,
    )
}
fn packet(op: u8, body: &[u32]) -> Vec<u32> {
    let mut w = vec![pkt3(op, (body.len() - 1) as u16, false)];
    w.extend(body);
    w
}
fn write(va: u64, control: u32, data: &[u32]) -> Vec<u32> {
    let mut b = vec![control, va as u32, (va >> 32) as u32];
    b.extend(data);
    packet(op::WRITE_DATA, &b)
}
fn jump(va: u64, dwords: u32, chain: bool, constant: bool) -> Vec<u32> {
    packet(
        if constant {
            op::INDIRECT_BUFFER_CONST
        } else {
            op::INDIRECT_BUFFER
        },
        &[
            va as u32,
            (va >> 32) as u32,
            dwords | ((chain as u32) << 20),
        ],
    )
}
fn setup(words: &[u32]) -> (Runtime, PageImages, Submit) {
    let mut runtime = Runtime::default();
    runtime.create(1).unwrap();
    let mut pages = PageImages::default();
    pages.insert(9, 0x100, to_bytes(words)).unwrap();
    pages.insert(9, 0x5000, vec![0xa5; 64]).unwrap();
    runtime
        .mappings
        .map(1, map(IB, words.len() as u64 * 4, GPU_READ, 0x100))
        .unwrap();
    runtime
        .mappings
        .map(1, map(LABEL, 64, GPU_READ | GPU_WRITE, 0x5000))
        .unwrap();
    (
        runtime,
        pages,
        Submit {
            ctx: 1,
            queue: 0,
            submit_id: 77,
            flip_token: 0,
            flags: 0,
            ibs: vec![Ib {
                va: IB,
                dwords: words.len() as u32,
                kind: 0,
            }],
        },
    )
}
fn read(r: &Runtime, p: &impl Backing, ctx: u32, va: u64, len: usize) -> Vec<u8> {
    let mut b = vec![0; len];
    r.mappings.read(p, ctx, va, &mut b).unwrap();
    b
}
fn labels(c: &Capture) -> Vec<(u64, u64, u32, u32)> {
    c.events
        .iter()
        .filter_map(|e| match *e {
            Event::Label {
                va,
                value,
                width,
                int_sel,
                ..
            } => Some((va, value, width, int_sel)),
            _ => None,
        })
        .collect()
}
fn assert_failed(c: &Capture, code: u32) {
    assert!(matches!(c.events.last(),Some(Event::Error{fault,..}) if fault.code()==code));
    assert!(!c
        .events
        .iter()
        .any(|e| matches!(e, Event::SubmitComplete { .. })));
}

#[test]
fn synthetic_v1_replay_has_exact_six_timestamp_labels_and_one_draw() {
    let d = fixture::synthetic();
    let bytes = d.encode();
    assert_eq!(bytes, include_bytes!("data/synthetic-r86.opgpdump"));
    assert_eq!(Dump::decode(&bytes).unwrap().encode(), bytes);
    let mut r = Runtime::default();
    let mut p = PageImages::default();
    let mut c = Capture::default();
    let summaries = d
        .replay(&mut r, &mut p, &mut Time(1_000_000), &mut c)
        .unwrap();
    let expected: Vec<_> = fixture::LABELS
        .iter()
        .enumerate()
        .map(|(i, &va)| (va, 27_001, 8, if i == 5 { 2 } else { 0 }))
        .collect();
    assert_eq!(labels(&c), expected);
    assert_eq!(
        c.events.last(),
        Some(&Event::SubmitComplete {
            ctx: 1,
            submit_id: 1
        })
    );
    assert_eq!(c.events.len(), 7);
    assert_eq!(summaries[0].skipped_draws, 1);
    assert_eq!(summaries[0].skipped_dispatches, 0);
    assert_eq!(summaries[0].labels, 6);
    assert_eq!(summaries[0].barriers, 2);
    assert_eq!(
        c.logs
            .iter()
            .filter(|l| l.action == "skipped_no_draw")
            .count(),
        1
    );
    for va in fixture::LABELS {
        assert_eq!(read(&r, &p, 1, va, 8), 27_001u64.to_le_bytes());
    }
}

#[test]
fn all_eop_and_release_selector_combinations_and_32bit_neighbors() {
    for release in [false, true] {
        for data_sel in 0..8 {
            for int_sel in 0..4 {
                let data = 0x11223344_55667788;
                let (mut r, mut p, s) = setup(&eop(LABEL, data_sel, int_sel, data, release));
                let mut c = Capture::default();
                let result = r.submit(&s, &mut p, &mut Time(1_000_000_000), &mut c);
                let supported = matches!(data_sel, 0 | 1 | 2 | 4)
                    && matches!(int_sel, 0 | 2)
                    && !(data_sel == 0 && int_sel != 0);
                assert_eq!(
                    result.is_ok(),
                    supported,
                    "release={release} data={data_sel} int={int_sel}"
                );
                if !supported {
                    assert_failed(&c, 5);
                    assert_eq!(read(&r, &p, 1, LABEL, 16), vec![0xa5; 16]);
                    continue;
                }
                let (value, width) = match data_sel {
                    0 => {
                        assert!(labels(&c).is_empty());
                        assert_eq!(read(&r, &p, 1, LABEL, 16), vec![0xa5; 16]);
                        continue;
                    }
                    1 => (0x55667788, 4),
                    2 => (data, 8),
                    4 => (27_000_001, 8),
                    _ => unreachable!(),
                };
                assert_eq!(labels(&c), vec![(LABEL, value, width, int_sel)]);
                assert_eq!(
                    read(&r, &p, 1, LABEL, width as usize),
                    value.to_le_bytes()[..width as usize]
                );
                assert_eq!(read(&r, &p, 1, LABEL + width as u64, 8), vec![0xa5; 8]);
            }
        }
    }
}

#[test]
fn discard_never_touches_unmapped_address_and_bad_destinations_fault() {
    let (mut r, mut p, s) = setup(&eop(0x1234, 0, 0, 99, false));
    let mut c = Capture::default();
    r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap();
    assert!(labels(&c).is_empty());
    for release in [false, true] {
        let mut w = eop(LABEL, 1, 0, 4, release);
        w[if release { 2 } else { 3 }] |= 2 << 16;
        let (mut r, mut p, s) = setup(&w);
        let mut c = Capture::default();
        assert!(r.submit(&s, &mut p, &mut Time(0), &mut c).is_err());
        assert_failed(&c, 5);
    }
}

#[test]
fn mapping_adjacency_aliases_permissions_and_context_isolation() {
    let mut r = Runtime::default();
    r.create(1).unwrap();
    r.create(2).unwrap();
    let mut p = PageImages::default();
    p.insert(9, 100, vec![0xaa; 16]).unwrap();
    // Unrelated guest VA, backing offset and host address. CPU protections are 0.
    r.mappings
        .map(1, map(LABEL, 4, GPU_READ | GPU_WRITE, 100))
        .unwrap();
    r.mappings
        .map(1, map(LABEL + 4, 12, GPU_READ | GPU_WRITE, 104))
        .unwrap();
    r.mappings
        .map(1, map(0x400000, 16, GPU_READ | GPU_WRITE, 100))
        .unwrap();
    r.mappings
        .write(&mut p, 1, LABEL, &123456u64.to_le_bytes())
        .unwrap();
    assert_eq!(read(&r, &p, 1, 0x400000, 8), 123456u64.to_le_bytes());
    assert!(r.mappings.read(&p, 2, LABEL, &mut [0; 8]).is_err());
    r.mappings.attr(1, LABEL + 4, 4, GPU_READ).unwrap();
    assert!(r
        .mappings
        .write(&mut p, 1, LABEL, &0u64.to_le_bytes())
        .is_err());
    assert_eq!(read(&r, &p, 1, LABEL, 8), 123456u64.to_le_bytes());
    r.mappings.attr(1, LABEL + 4, 4, GPU_WRITE).unwrap();
    assert!(r.mappings.read(&p, 1, LABEL, &mut [0; 8]).is_err());
    r.mappings
        .attr(1, LABEL + 4, 4, GPU_READ | GPU_WRITE)
        .unwrap();
    r.mappings.unmap(1, LABEL + 4, 4).unwrap();
    assert!(r
        .mappings
        .write(&mut p, 1, LABEL, &0u64.to_le_bytes())
        .is_err());
    assert_eq!(read(&r, &p, 1, 0x400000, 8), 123456u64.to_le_bytes());
    r.destroy(1).unwrap();
    r.create(1).unwrap();
    assert!(r.mappings.read(&p, 1, 0x400000, &mut [0; 4]).is_err());
}

#[test]
fn mapping_overflows_holes_bad_backings_and_mutation_atomicity() {
    let mut m = Mappings::default();
    m.create(1).unwrap();
    for (va, size, offset) in [
        (u64::MAX - 3, 8, 0),
        (1 << 40, 4, 0),
        (1, 0, 0),
        (16, 8, u64::MAX - 3),
    ] {
        assert!(m
            .map(1, map(va, size, GPU_READ | GPU_WRITE, offset))
            .is_err());
    }
    m.map(1, map(0x1000, 4, GPU_READ | GPU_WRITE, 0)).unwrap();
    m.map(1, map(0x1004, 4, GPU_READ | GPU_WRITE, 8)).unwrap();
    assert!(m.map(1, map(0x1002, 4, GPU_READ, 0)).is_err());
    assert!(m.attr(1, 0x1000, 12, 0).is_err());
    assert!(m.unmap(1, 0x1000, 12).is_err());
    let mut p = PageImages::default();
    p.insert(9, 0, vec![0xaa; 4]).unwrap();
    assert!(m.write(&mut p, 1, 0x1000, &[0; 8]).is_err());
    let mut b = [0; 4];
    m.read(&p, 1, 0x1000, &mut b).unwrap();
    assert_eq!(b, [0xaa; 4]);
    for va in [0x2000, u64::MAX - 3, 1 << 40] {
        assert!(m.write(&mut p, 1, va, &[0; 8]).is_err());
    }
    assert!(m.read(&p, 99, 0x1000, &mut b).is_err());
}

#[test]
fn eop_crosses_adjacent_maps_and_faults_without_partial_store() {
    for writable in [true, false] {
        let (mut r, mut p, s) = setup(&eop(LABEL, 2, 2, 0x12345678abcdef01, false));
        r.mappings.unmap(1, LABEL, 64).unwrap();
        r.mappings
            .map(1, map(LABEL, 4, GPU_READ | GPU_WRITE, 0x5000))
            .unwrap();
        r.mappings
            .map(
                1,
                map(
                    LABEL + 4,
                    4,
                    GPU_READ | if writable { GPU_WRITE } else { 0 },
                    0x5004,
                ),
            )
            .unwrap();
        let mut c = Capture::default();
        let out = r.submit(&s, &mut p, &mut Time(0), &mut c);
        if writable {
            out.unwrap();
            assert_eq!(labels(&c)[0].1, 0x12345678abcdef01);
        } else {
            assert_eq!(out.unwrap_err().code(), 4);
            assert!(labels(&c).is_empty());
            assert_eq!(read(&r, &p, 1, LABEL, 8), vec![0xa5; 8]);
            assert_failed(&c, 4);
        }
    }
}

#[test]
fn write_data_increment_one_address_confirm_and_flip_label_width() {
    for dst in [1, 2, 5] {
        for one in [false, true] {
            for confirm in [false, true] {
                let control = dst << 8 | (one as u32) << 16 | (confirm as u32) << 20;
                let (mut r, mut p, s) = setup(&write(LABEL, control, &[1, 2, 3]));
                let mut c = Capture::default();
                r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap();
                assert_eq!(
                    labels(&c),
                    (1..=3)
                        .map(|i| (LABEL + if one { 0 } else { (i - 1) * 4 }, i, 4, 0))
                        .collect::<Vec<_>>()
                );
                assert_eq!(
                    read(&r, &p, 1, LABEL, 4),
                    if one { 3u32 } else { 1u32 }.to_le_bytes()
                );
                assert_eq!(
                    read(&r, &p, 1, LABEL + if one { 4 } else { 12 }, 4),
                    [0xa5; 4]
                );
            }
        }
    }
    let (mut r, mut p, s) = setup(&write(LABEL + 8 * 2, 0x500, &[1]));
    let mut c = Capture::default();
    r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap();
    assert_eq!(labels(&c), vec![(LABEL + 16, 1, 4, 0)]);
    assert_eq!(read(&r, &p, 1, LABEL + 20, 4), [0xa5; 4]);
}

#[test]
fn write_data_rejects_register_gds_unknown_engine_and_reserved_control() {
    for ctrl in [
        0,
        0x300,
        0x400,
        0x80000500,
        0xc0000500,
        0x500 | 1,
        0x500 | 1 << 17,
    ] {
        let (mut r, mut p, s) = setup(&write(LABEL, ctrl, &[1]));
        let mut c = Capture::default();
        assert!(
            r.submit(&s, &mut p, &mut Time(0), &mut c).is_err(),
            "{ctrl:#x}"
        );
        assert_failed(&c, 5);
        assert!(labels(&c).is_empty());
    }
}

#[test]
fn ccb_dcb_order_and_nested_constant_ib_are_preserved() {
    let first = write(LABEL, 0x80000500, &[1]);
    let second = write(LABEL, 0x500, &[2]);
    let (mut r, mut p, mut s) = setup(&first);
    s.ibs[0].kind = 1;
    let other = IB + 0x1000;
    p.insert(9, 0x2000, to_bytes(&second)).unwrap();
    r.mappings
        .map(1, map(other, second.len() as u64 * 4, GPU_READ, 0x2000))
        .unwrap();
    s.ibs.push(Ib {
        va: other,
        dwords: second.len() as u32,
        kind: 0,
    });
    let mut c = Capture::default();
    r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap();
    assert_eq!(labels(&c), vec![(LABEL, 1, 4, 0), (LABEL, 2, 4, 0)]);
    assert_eq!(c.logs.iter().map(|l| l.kind).collect::<Vec<_>>(), [1, 0]);
    let root = jump(other, first.len() as u32, false, true);
    let (mut r, mut p, s) = setup(&root);
    p.insert(9, 0x2000, to_bytes(&first)).unwrap();
    r.mappings
        .map(1, map(other, first.len() as u64 * 4, GPU_READ, 0x2000))
        .unwrap();
    let mut c = Capture::default();
    r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap();
    assert_eq!(labels(&c), vec![(LABEL, 1, 4, 0)]);
    assert_eq!(c.logs[1].kind, 1);
}

#[test]
fn ib_call_returns_chain_discards_tail_and_loops_are_bounded() {
    let target = IB + 0x1000;
    for chain in [false, true] {
        let callee = write(LABEL, 0x500, &[2]);
        let mut root = write(LABEL, 0x500, &[1]);
        root.extend(jump(target, callee.len() as u32, chain, false));
        root.extend(write(LABEL, 0x500, &[3]));
        let (mut r, mut p, s) = setup(&root);
        p.insert(9, 0x2000, to_bytes(&callee)).unwrap();
        r.mappings
            .map(1, map(target, callee.len() as u64 * 4, GPU_READ, 0x2000))
            .unwrap();
        let mut c = Capture::default();
        r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap();
        let values: Vec<_> = labels(&c).iter().map(|l| l.1).collect();
        assert_eq!(values, if chain { vec![1, 2] } else { vec![1, 2, 3] });
    }
    for chain in [false, true] {
        let (mut r, mut p, s) = setup(&jump(IB, 4, chain, false));
        r.limits.max_dwords = 16;
        let mut c = Capture::default();
        let err = r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap_err();
        assert_eq!(err.code(), 5);
        assert_failed(&c, 5);
        assert!(r.last_summary.packets <= 4);
    }
}

#[test]
fn faults_stop_side_effects_and_ib_fetches_and_allow_next_submit() {
    let mut words = write(LABEL, 0x500, &[1]);
    words.extend(eop(0x9990000, 2, 2, 2, false));
    words.extend(write(LABEL, 0x500, &[3]));
    words.extend(jump(0xdead0000, 4, false, false));
    let (mut r, mut p, s) = setup(&words);
    let mut c = Capture::default();
    assert_eq!(
        r.submit(&s, &mut p, &mut Time(0), &mut c)
            .unwrap_err()
            .code(),
        4
    );
    assert_eq!(labels(&c), vec![(LABEL, 1, 4, 0)]);
    assert_eq!(r.last_summary.packets, 2);
    assert_eq!(r.last_summary.faults, 1);
    assert_failed(&c, 4);
    // Fault retirement does not leave a context permanently active/busy.
    let mut next = s.clone();
    next.ibs[0].dwords = 5;
    let mut c = Capture::default();
    r.submit(&next, &mut p, &mut Time(0), &mut c).unwrap();
    assert!(matches!(
        c.events.last(),
        Some(Event::SubmitComplete { .. })
    ));
}

#[test]
fn unsupported_control_flow_ce_dependencies_dma_and_malformed_packets_terminate() {
    let cases = vec![
        vec![0x40000000],
        vec![pkt3(op::EVENT_WRITE_EOP, 4, false), 0],
        packet(0x22, &[0, 0, 0]),
        packet(0x86, &[0]),
        packet(op::DMA_DATA, &[0; 6]),
        packet(op::EVENT_WRITE_EOS, &[0; 4]),
        packet(0xff, &[0]),
        {
            let mut w = write(LABEL, 0x500, &[1]);
            w[0] |= 1;
            w
        },
        {
            let mut w = eop(LABEL, 1, 0, 1, false);
            w[0] += 1 << 16;
            w.push(0);
            w
        },
    ];
    for mut words in cases {
        words.extend(write(LABEL, 0x500, &[99]));
        let (mut r, mut p, s) = setup(&words);
        let mut c = Capture::default();
        assert!(r.submit(&s, &mut p, &mut Time(0), &mut c).is_err());
        assert_failed(&c, 5);
        assert!(labels(&c).is_empty());
    }
}

#[test]
fn draws_dispatches_barriers_nops_and_state_are_observable() {
    let mut words = packet(op::SET_CONTEXT_REG, &[0x10, 0x123]);
    words.extend(packet(op::INDEX_TYPE, &[1]));
    words.extend(packet(op::NUM_INSTANCES, &[2]));
    words.extend(packet(op::SET_BASE, &[1, 0x12340000, 0]));
    words.extend(packet(op::DRAW_INDEX_AUTO, &[3, 2]));
    words.extend(packet(op::DISPATCH_DIRECT, &[1, 2, 3, 1]));
    words.extend(packet(op::SURFACE_SYNC, &[0; 4]));
    words.extend(packet(op::ACQUIRE_MEM, &[0; 6]));
    words.extend(packet(op::PFP_SYNC_ME, &[0]));
    words.extend(packet(op::NOP, &[0x123]));
    words.push(PKT2_NOP_PAD);
    let (mut r, mut p, s) = setup(&words);
    let mut c = Capture::default();
    let sum = r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap();
    assert_eq!(
        (
            sum.skipped_draws,
            sum.skipped_dispatches,
            sum.barriers,
            sum.nops
        ),
        (1, 1, 3, 2)
    );
    let state = r.state(1).unwrap();
    assert_eq!(state.regs.get(0xa010), Some(0x123));
    assert_eq!(state.index_type, Some(1));
    assert_eq!(state.instances, Some(2));
    assert_eq!(state.bases[&1], 0x12340000);
    assert_eq!(
        c.logs
            .iter()
            .filter(|l| l.action == "skipped_no_draw")
            .count(),
        2
    );
}

#[test]
fn wait_reads_mapped_memory_and_times_out_instead_of_inventing_shader_output() {
    for expected in [1, 2] {
        let mut words = write(LABEL, 0x500, &[1]);
        words.extend(packet(op::DRAW_INDEX_AUTO, &[3, 2]));
        words.extend(packet(
            op::WAIT_REG_MEM,
            &[0x13, LABEL as u32, (LABEL >> 32) as u32, expected, !0, 10],
        ));
        words.extend(eop(LABEL + 8, 1, 2, 9, false));
        let (mut r, mut p, s) = setup(&words);
        r.limits.wait_polls = 3;
        let mut c = Capture::default();
        let result = r.submit(&s, &mut p, &mut Time(0), &mut c);
        assert_eq!(result.is_ok(), expected == 1);
        if expected == 2 {
            assert_failed(&c, 5);
            assert_eq!(labels(&c).len(), 1);
        }
    }
}

#[test]
fn clock_scaling_is_exact_monotonic_nonzero_and_connection_wide() {
    let cases = [
        (0, 1),
        (37, 1),
        (38, 2),
        (1_000_000, 27001),
        (1_000_000_000, 27000001),
    ];
    for (ns, expected) in cases {
        assert_eq!(clock::ticks(ns).unwrap(), expected);
    }
    assert!(clock::ticks(u128::MAX).is_err());
    let (mut r, mut p, mut s) = setup(&eop(LABEL, 4, 0, 0, false));
    let mut c = Capture::default();
    for (ns, _) in cases {
        r.submit(&s, &mut p, &mut Time(ns), &mut c).unwrap();
    }
    r.create(2).unwrap();
    r.mappings.map(2, map(IB, 24, GPU_READ, 0x100)).unwrap();
    r.mappings
        .map(2, map(LABEL, 64, GPU_READ | GPU_WRITE, 0x5000))
        .unwrap();
    s.ctx = 2;
    r.submit(&s, &mut p, &mut Time(1_000_000_000), &mut c)
        .unwrap();
    let before = c.events.len();
    assert!(r.submit(&s, &mut p, &mut Time(0), &mut c).is_err());
    assert!(matches!(&c.events[before..],[Event::Error{fault,..}] if fault.code()==5));
    let values: Vec<_> = labels(&c).iter().map(|l| l.1).collect();
    assert!(values.windows(2).all(|w| w[0] <= w[1]));
}

// Both services see the same backing, so assertions execute *during* callback,
// not after submit returns. They also distinguish publish from an ordinary write.
#[derive(Clone)]
struct Probe(Rc<RefCell<(PageImages, Vec<&'static str>)>>);
impl Backing for Probe {
    fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
        self.0.borrow().0.check(id, off, n, w)
    }
    fn read(&self, id: u32, off: u64, b: &mut [u8]) -> Result<(), String> {
        self.0.borrow().0.read(id, off, b)
    }
    fn write(&mut self, id: u32, off: u64, b: &[u8]) -> Result<(), String> {
        let mut p = self.0.borrow_mut();
        p.1.push("write");
        p.0.write(id, off, b)
    }
    fn publish(&mut self) -> Result<(), String> {
        self.0.borrow_mut().1.push("publish");
        Ok(())
    }
}
struct Visible {
    probe: Probe,
    events: Vec<Event>,
}
impl Sink for Visible {
    fn event(&mut self, e: Event) {
        if let Event::Label {
            va, value, width, ..
        } = e
        {
            let mut p = self.probe.0.borrow_mut();
            assert_eq!(p.1.last(), Some(&"publish"));
            let mut bytes = vec![0; width as usize];
            p.0.read(9, 0x5000 + va - LABEL, &mut bytes).unwrap();
            assert_eq!(bytes, value.to_le_bytes()[..width as usize]);
            p.1.push("label");
        }
        if matches!(e, Event::SubmitComplete { .. }) {
            self.probe.0.borrow_mut().1.push("complete");
        }
        self.events.push(e);
    }
    fn log(&mut self, _: Log) {}
}
#[test]
fn memory_is_published_before_each_label_and_completion() {
    let mut words = write(LABEL, 0x500, &[1]);
    words.extend(eop(LABEL + 8, 4, 2, 0, false));
    let (mut r, p, s) = setup(&words);
    let mut probe = Probe(Rc::new(RefCell::new((p, Vec::new()))));
    let mut sink = Visible {
        probe: probe.clone(),
        events: Vec::new(),
    };
    r.submit(&s, &mut probe, &mut Time(1_000_000), &mut sink)
        .unwrap();
    assert_eq!(
        probe.0.borrow().1,
        vec!["write", "publish", "label", "write", "publish", "label", "complete"]
    );
    assert_eq!(sink.events.len(), 3);
}

#[test]
fn submit_shape_and_missing_context_fail_without_writes() {
    for variant in 0..7 {
        let (mut r, mut p, mut s) = setup(&write(LABEL, 0x500, &[1]));
        match variant {
            0 => s.ctx = 9,
            1 => s.queue = 3,
            2 => s.flags = 1,
            3 => s.ibs.clear(),
            4 => s.ibs[0].kind = 2,
            5 => s.ibs[0].dwords = 0,
            6 => s.ibs[0].va += 1,
            _ => unreachable!(),
        }
        let mut c = Capture::default();
        assert!(r.submit(&s, &mut p, &mut Time(0), &mut c).is_err());
        assert_failed(&c, if variant == 0 { 6 } else { 1 });
        assert!(labels(&c).is_empty());
    }
}

#[test]
fn dump_frames_lengths_expected_replies_and_corruption() {
    let mut d = fixture::synthetic();
    for (i, &va) in fixture::LABELS.iter().enumerate() {
        d.records.push(Record::Expected(dump::event_message(
            &Event::Label {
                ctx: 1,
                va,
                value: 1,
                width: 8,
                int_sel: if i == 5 { 2 } else { 0 },
            },
            i as u32 + 1,
        )));
    }
    d.records.push(Record::Expected(dump::event_message(
        &Event::SubmitComplete {
            ctx: 1,
            submit_id: 1,
        },
        7,
    )));
    let encoded = d.encode();
    let d = Dump::decode(&encoded).unwrap();
    d.replay(
        &mut Runtime::default(),
        &mut PageImages::default(),
        &mut Time(0),
        &mut Capture::default(),
    )
    .unwrap();
    assert!(d
        .replay(
            &mut Runtime::default(),
            &mut PageImages::default(),
            &mut Time(1000),
            &mut Capture::default()
        )
        .is_err());
    assert_eq!(
        dump::event_message(
            &Event::Label {
                ctx: 1,
                va: LABEL,
                value: 1,
                width: 4,
                int_sel: 0
            },
            1
        )
        .len(),
        44
    );
    assert_eq!(
        dump::event_message(
            &Event::SubmitComplete {
                ctx: 1,
                submit_id: 1
            },
            2
        )
        .len(),
        28
    );
    for n in [0, 8, 15, 20, encoded.len() - 1] {
        assert!(Dump::decode(&encoded[..n]).is_err());
    }
    let mut bad = encoded.clone();
    bad[8] = 0;
    assert!(Dump::decode(&bad).is_err());
    let mut bad = encoded;
    bad[24 + 4] = 0;
    assert!(Dump::decode(&bad).is_err());
}

#[test]
fn opgpu_cli_requires_no_draw_and_replays_repository_fixture() {
    let bin = env!("CARGO_BIN_EXE_opgpu");
    assert!(!std::process::Command::new(bin)
        .arg("replay")
        .output()
        .unwrap()
        .status
        .success());
    let out = std::process::Command::new(bin)
        .args(["replay", "--no-draw"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.lines().filter(|l| l.starts_with("LABEL ")).count(), 6);
    assert_eq!(
        text.lines()
            .filter(|l| l.starts_with("SUBMIT_COMPLETE "))
            .count(),
        1
    );
    assert_eq!(
        text.lines()
            .filter(|l| l.starts_with("skipped_no_draw "))
            .count(),
        1
    );
    assert!(text.contains("27000000 Hz"));
    assert!(text.contains("offset=1"));
    let out = std::process::Command::new(bin)
        .args([
            "replay",
            "--no-draw",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/data/synthetic-r86.opgpdump"
            ),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn high_backing_offsets_are_translated_without_intermediate_overflow() {
    let mut r = Runtime::default();
    r.create(1).unwrap();
    let mut p = PageImages::default();
    let offset = u64::MAX - 15;
    p.insert(9, offset, vec![0; 8]).unwrap();
    p.insert(9, offset + 8, vec![0; 7]).unwrap();
    r.mappings
        .map(1, map(LABEL, 15, GPU_READ | GPU_WRITE, offset))
        .unwrap();
    r.mappings
        .attr(1, LABEL + 4, 4, GPU_READ | GPU_WRITE)
        .unwrap();
    r.mappings
        .write(&mut p, 1, LABEL, &12345678u64.to_le_bytes())
        .unwrap();
    assert_eq!(read(&r, &p, 1, LABEL, 8), 12345678u64.to_le_bytes());
    r.mappings.unmap(1, LABEL + 8, 4).unwrap();
    assert_eq!(read(&r, &p, 1, LABEL + 12, 3), [0; 3]);
}

#[test]
fn injected_read_write_and_publication_failures_never_complete() {
    struct Broken {
        pages: PageImages,
        stage: u8,
    }
    impl Backing for Broken {
        fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
            self.pages.check(id, off, n, w)
        }
        fn read(&self, id: u32, off: u64, b: &mut [u8]) -> Result<(), String> {
            if self.stage == 0 {
                Err("injected read failure".into())
            } else {
                self.pages.read(id, off, b)
            }
        }
        fn write(&mut self, id: u32, off: u64, b: &[u8]) -> Result<(), String> {
            if self.stage == 1 {
                Err("injected write failure".into())
            } else {
                self.pages.write(id, off, b)
            }
        }
        fn publish(&mut self) -> Result<(), String> {
            Err("injected publication failure".into())
        }
    }
    for stage in 0..3 {
        let (mut r, p, s) = setup(&eop(LABEL, 2, 2, 123, false));
        let mut b = Broken { pages: p, stage };
        let mut c = Capture::default();
        assert_eq!(
            r.submit(&s, &mut b, &mut Time(0), &mut c)
                .unwrap_err()
                .code(),
            4
        );
        assert_failed(&c, 4);
        assert!(labels(&c).is_empty());
        if stage == 2 {
            assert_eq!(read(&r, &b.pages, 1, LABEL, 8), 123u64.to_le_bytes());
        }
    }
}

#[test]
fn bad_ib_controls_permissions_and_unaligned_labels_fault() {
    let mut cases = Vec::new();
    for bit in [1, 1 << 21, 1 << 22, 1 << 24] {
        let mut words = jump(IB, 4, false, false);
        if bit == 1 {
            words[1] |= 1;
        } else {
            words[3] |= bit;
        }
        cases.push(words);
    }
    cases.push(eop(LABEL + 4, 2, 0, 1, false));
    cases.push(write(LABEL + 1, 0x500, &[1]));
    for words in cases {
        let (mut r, mut p, s) = setup(&words);
        let mut c = Capture::default();
        assert!(r.submit(&s, &mut p, &mut Time(0), &mut c).is_err());
        assert_failed(&c, 5);
        assert!(labels(&c).is_empty());
    }
    let (mut r, mut p, s) = setup(&eop(LABEL, 1, 0, 1, false));
    r.mappings.attr(1, IB, 24, GPU_WRITE).unwrap();
    let mut c = Capture::default();
    assert!(r.submit(&s, &mut p, &mut Time(0), &mut c).is_err());
    assert_failed(&c, 4);
}
