// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Compute-queue rings and cross-queue waits (S35 batches 9 and 11), driven by
//! authored rings and doorbells without the kernel, Vulkan or unemups4.
use opgpu_pm4::{header::pkt3, opcode as op, words::to_bytes};
use opgpu_runtime::{compute_queue::QueueMap, draw::DrawEngine, *};
use std::cell::Cell;

const IB: u64 = 0x10000;
const NESTED: u64 = 0x14000;
const CODE: u64 = 0x20000;
const DATA: u64 = 0x30000;
const ARGS: u64 = 0x50000;
const LABEL: u64 = 0x60000;
const RING: u64 = 0x70000;
const RPTR: u64 = 0x80000;
const BELL: u64 = 0x80100;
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

const BELL_OFFSET: u64 = 0xd100;

fn packet(words: &mut Vec<u32>, opcode: u8, body: &[u32]) {
    words.push(pkt3(opcode, (body.len() - 1) as u16, false) | 2);
    words.extend(body);
}
fn write(w: &mut Vec<u32>, va: u64, data: &[u32]) {
    let mut body = vec![5 << 8, va as u32, (va >> 32) as u32];
    body.extend(data);
    packet(w, op::WRITE_DATA, &body);
}
fn wait(w: &mut Vec<u32>, va: u64, reference: u32) {
    // Memory space, function Equal, ME engine (Mesa sid.h WAIT_REG_MEM_EQUAL).
    packet(
        w,
        op::WAIT_REG_MEM,
        &[0x13, va as u32, (va >> 32) as u32, reference, !0, 10],
    );
}
fn release(w: &mut Vec<u32>, va: u64, value: u32, int_sel: u32) {
    packet(
        w,
        op::RELEASE_MEM,
        &[
            0x514,
            1 << 29 | int_sel << 24,
            va as u32,
            (va >> 32) as u32,
            value,
            0,
        ],
    );
}
fn eop(w: &mut Vec<u32>, va: u64, value: u32) {
    packet(
        w,
        op::EVENT_WRITE_EOP,
        &[0x514, va as u32, (va >> 32) as u32 | 1 << 29, value, 0],
    );
}
fn sh(w: &mut Vec<u32>, index: u32, values: &[u32]) {
    let mut body = vec![index - 0x2c00];
    body.extend(values);
    packet(w, op::SET_SH_REG, &body);
}
fn nop(w: &mut Vec<u32>, dwords: usize) {
    packet(w, op::NOP, &vec![0; dwords - 1]);
}
fn jump(w: &mut Vec<u32>, va: u64, dwords: usize, chain: bool) {
    packet(
        w,
        op::INDIRECT_BUFFER,
        &[
            va as u32,
            (va >> 32) as u32,
            dwords as u32 | (chain as u32) << 20,
        ],
    );
}

fn qmap(ring_log2: u32) -> QueueMap {
    QueueMap {
        queue: 3,
        pipe: 0,
        slot: 2,
        priority: 0,
        ring_log2,
        ring_va: RING,
        rptr_va: RPTR,
        doorbell_va: BELL,
    }
}

/// Graphics IB, an optional nested IB, code and a ring of 2^ring_log2 bytes.
fn setup(graphics: &[u32], ring_log2: u32) -> (Runtime, PageImages, Submit) {
    let mut r = Runtime::default();
    r.create(1).unwrap();
    r.lane.draws = Some(DrawEngine::default());
    r.limits.queue_wait_sleep_us = 0;
    r.limits.queue_wait_rounds = 4;
    let mut p = PageImages::default();
    p.insert(1, 0, vec![0xa5; 0xe000]).unwrap();
    p.write(1, 0, &to_bytes(graphics)).unwrap();
    p.write(1, 0xb000, &[0; 64]).unwrap();
    p.write(1, 0xd000, &[0; 0x200]).unwrap();
    const RW: u32 = GPU_READ | GPU_WRITE;
    for (va, off, len, attr) in [
        (IB, 0, 0x3000, RW),
        (NESTED, 0x3000, 0x1000, RW),
        (CODE, 0x4000, 0x1000, RW),
        (DATA, 0x8000, 0x2000, RW),
        (ARGS, 0xa000, 12, RW),
        (LABEL, 0xb000, 64, RW),
        (RING, 0xc000, 1 << ring_log2, RW),
        (RPTR, 0xd000, 0x100, RW),
        // The /dev/gc doorbell page is GPU-W only (Sony prot 0x22).
        (BELL, 0xd100, 0x100, GPU_WRITE),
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
    r.queue_map(1, qmap(ring_log2)).unwrap();
    let s = Submit {
        ctx: 1,
        queue: 0,
        submit_id: 17,
        flip_token: 0,
        flags: 0,
        ibs: vec![Ib {
            va: IB,
            dwords: graphics.len() as u32,
            kind: 0,
        }],
    };
    (r, p, s)
}
/// Store ring words at a dword offset and ring the doorbell, like Gnm does.
fn ring(p: &mut PageImages, at: u32, words: &[u32], wptr: u32) {
    p.write(1, 0xc000 + u64::from(at) * 4, &to_bytes(words))
        .unwrap();
    p.write(1, 0xd100, &wptr.to_le_bytes()).unwrap();
}
fn read(r: &Runtime, p: &impl Backing, va: u64, n: usize) -> Vec<u32> {
    let mut bytes = vec![0; n * 4];
    r.device.mappings.read(p, 1, va, &mut bytes).unwrap();
    bytes
        .chunks(4)
        .map(|v| u32::from_le_bytes(v.try_into().unwrap()))
        .collect()
}
/// Model the kernel's scalar acquisition followed by mapping synchronization.
fn announce(r: &mut Runtime, p: &impl Backing) {
    for id in 1..=63 {
        if let Some(q) = r.queue_status(1, id) {
            let mut word = [0; 4];
            p.read_acquire(&[(1, BELL_OFFSET + q.map.doorbell_va - BELL, 4)], &mut word)
                .unwrap();
            r.queue_doorbell(1, id, u32::from_le_bytes(word)).unwrap();
        }
    }
}
fn submit_synced(
    r: &mut Runtime,
    s: &Submit,
    p: &mut impl Backing,
    clock: &mut impl clock::Clock,
    sink: &mut impl Sink,
) -> Result<Summary, Fault> {
    announce(r, p);
    r.submit(s, p, clock, sink)
}
fn labels(c: &Capture) -> Vec<(u64, u64)> {
    c.events
        .iter()
        .filter_map(|e| match *e {
            Event::Label { va, value, .. } => Some((va, value)),
            _ => None,
        })
        .collect()
}
fn graphics(build: impl FnOnce(&mut Vec<u32>)) -> Vec<u32> {
    let mut w = Vec::new();
    build(&mut w);
    w
}

#[test]
fn ring_work_runs_before_the_submit_and_publishes_the_read_pointer() {
    let g = graphics(|w| eop(w, LABEL + 16, 9));
    let (mut r, mut p, s) = setup(&g, 8);
    let mut rw = Vec::new();
    write(&mut rw, LABEL, &[1]);
    release(&mut rw, LABEL + 8, 0x55, 0);
    let wptr = rw.len() as u32;
    ring(&mut p, 0, &rw, wptr);
    let mut c = Capture::default();
    submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
    assert_eq!(labels(&c), [(LABEL, 1), (LABEL + 8, 0x55), (LABEL + 16, 9)]);
    assert_eq!(read(&r, &p, RPTR, 1), [wptr]);
    let st = r.queue_status(1, 3).unwrap();
    assert_eq!(
        (st.rptr, st.blocked, st.fault, st.packets),
        (wptr, false, None, 2)
    );
    assert!(matches!(
        c.events.last(),
        Some(Event::SubmitComplete { .. })
    ));
}

#[test]
fn vmid_ring_ib_writes_the_label_needed_by_a_graphics_wait_in_discovery() {
    for size in [0x39, 0x8a] {
        let g = graphics(|w| {
            wait(w, LABEL, 7);
            eop(w, LABEL + 16, 9);
        });
        let (mut r, mut p, s) = setup(&g, 8);
        let mut inventory = opgpu_runtime::inventory::Inventory::default();
        inventory.enable_discovery();
        r.inventory = Some(inventory);
        let mut child = Vec::new();
        release(&mut child, LABEL, 7, 0);
        let remaining = size - child.len();
        nop(&mut child, remaining);
        p.write(1, 0x3000, &to_bytes(&child)).unwrap();
        let mut rw = Vec::new();
        jump(&mut rw, NESTED, child.len(), false);
        rw[3] |= 0x0180_0000;
        let wptr = rw.len() as u32;
        ring(&mut p, 0, &rw, wptr);
        let mut c = Capture::default();
        submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
        assert_eq!(labels(&c), [(LABEL, 7), (LABEL + 16, 9)]);
        let st = r.queue_status(1, 3).unwrap();
        assert!(st.fault.is_none() && !st.blocked);
        assert_eq!(st.rptr, wptr);
        assert!(
            r.inventory.as_ref().unwrap().summary()["skipped"]["records"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn ring_ib_gfx7_metadata_executes_children_and_preserves_nested_chain() {
    let mut controls = vec![0, 1 << 22, 1 << 23, 1 << 28, 1 << 29];
    controls.extend((24..28).map(|bit| 1 << bit));
    controls.extend((0..16).map(|vmid| vmid << 24));
    controls.extend((0..3).map(|policy| policy << 28 | 0x0fc0_0000));
    for chain in [false, true] {
        for &control in &controls {
            let g = graphics(|w| eop(w, LABEL + 16, 9));
            let (mut r, mut p, s) = setup(&g, 8);
            r.limits.max_depth = 2;
            let mut child = Vec::new();
            release(&mut child, LABEL, 1, 0);
            p.write(1, 0x3100, &to_bytes(&child)).unwrap();
            let mut ib = Vec::new();
            jump(&mut ib, NESTED + 0x100, child.len(), chain);
            ib[3] |= control;
            release(&mut ib, LABEL + 4, 2, 0);
            p.write(1, 0x3000, &to_bytes(&ib)).unwrap();
            let mut rw = Vec::new();
            jump(&mut rw, NESTED, ib.len(), false);
            rw[3] |= control;
            release(&mut rw, LABEL + 8, 3, 0);
            let wptr = rw.len() as u32;
            ring(&mut p, 0, &rw, wptr);
            let mut c = Capture::default();
            submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
            let expected = if chain {
                vec![(LABEL, 1), (LABEL + 8, 3), (LABEL + 16, 9)]
            } else {
                vec![(LABEL, 1), (LABEL + 4, 2), (LABEL + 8, 3), (LABEL + 16, 9)]
            };
            assert_eq!(labels(&c), expected, "control={control:#010x}");
            let st = r.queue_status(1, 3).unwrap();
            assert!(st.fault.is_none() && !st.blocked, "{st:?}");
            assert_eq!(st.rptr, wptr);
            assert_eq!(read(&r, &p, RPTR, 1), [wptr]);
        }
    }
}

#[test]
fn ring_ib_unsupported_fields_report_words_and_stop_before_later_fences() {
    let mut cases = vec![
        (1, 0, 0, "SWAP"),
        (2, 0, 0, "SWAP"),
        (3, 0, 0, "SWAP"),
        (0, 0, 1 << 20, "CHAIN from the ring"),
        (0, 0, 1 << 21, "PRE_ENA"),
        (0, 0, 3 << 28, "CACHE_POLICY"),
        (0, 0, 1 << 30, "control"),
        (0, 0, 1 << 31, "control"),
    ];
    cases.extend((8..32).map(|bit| (0, 1 << bit, 0, "address")));
    for (swap, base_hi, control, name) in cases {
        let g = graphics(|w| eop(w, LABEL + 16, 9));
        let (mut r, mut p, s) = setup(&g, 8);
        let mut rw = Vec::new();
        write(&mut rw, LABEL, &[1]);
        let at = rw.len() as u32;
        let words = [NESTED as u32 | swap, base_hi, 4 | control];
        packet(&mut rw, op::INDIRECT_BUFFER, &words);
        release(&mut rw, LABEL + 8, 3, 0);
        let wptr = rw.len() as u32;
        ring(&mut p, 0, &rw, wptr);
        let mut c = Capture::default();
        submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
        let st = r.queue_status(1, 3).unwrap();
        let Some(Fault::BadPacket { va, reason }) = &st.fault else {
            panic!("{st:?}")
        };
        assert_eq!(*va, RING + u64::from(at) * 4);
        assert!(reason.contains(name), "{reason}");
        for (field, word) in [
            ("base_lo", words[0]),
            ("base_hi", words[1]),
            ("control", words[2]),
        ] {
            assert!(
                reason.contains(&format!("{field}={word:#010x}")),
                "{reason}"
            );
        }
        // A refused ring CHAIN is not consumed; shared jump validation happens
        // after fetching the four-dword packet, as in the original executor.
        let retired = at + if control == 1 << 20 { 0 } else { 4 };
        assert_eq!(st.rptr, retired);
        assert_eq!(read(&r, &p, RPTR, 1), [retired]);
        assert_eq!(labels(&c), [(LABEL, 1), (LABEL + 16, 9)]);
    }
}

#[test]
fn graphics_compute_graphics_chain_yields_both_ways() {
    // Graphics publishes X, waits for Y; the ring waits for X, then publishes Y.
    let (x, y, z) = (LABEL, LABEL + 4, LABEL + 8);
    let g = graphics(|w| {
        write(w, x, &[1]);
        wait(w, y, 1);
        eop(w, z, 3);
    });
    let (mut r, mut p, s) = setup(&g, 8);
    let mut rw = Vec::new();
    wait(&mut rw, x, 1);
    write(&mut rw, y, &[1]);
    let wptr = rw.len() as u32;
    ring(&mut p, 0, &rw, wptr);
    let mut c = Capture::default();
    submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
    assert_eq!(labels(&c), [(x, 1), (y, 1), (z, 3)]);
    assert_eq!(read(&r, &p, RPTR, 1), [wptr]);
    assert_eq!(r.queue_status(1, 3).unwrap().packets, 2);
}

#[test]
fn a_blocked_ring_keeps_its_wait_and_a_precise_read_pointer_across_submits() {
    let x = LABEL;
    let g = graphics(|w| nop(w, 2));
    let (mut r, mut p, s) = setup(&g, 8);
    let mut rw = Vec::new();
    write(&mut rw, LABEL + 8, &[7]);
    let at_wait = rw.len() as u32;
    wait(&mut rw, x, 1);
    write(&mut rw, LABEL + 12, &[8]);
    let wptr = rw.len() as u32;
    ring(&mut p, 0, &rw, wptr);
    let mut c = Capture::default();
    submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
    let st = r.queue_status(1, 3).unwrap();
    assert!(st.blocked && st.fault.is_none());
    assert_eq!(st.rptr, at_wait);
    assert_eq!(read(&r, &p, RPTR, 1), [at_wait]);
    assert_eq!(labels(&c), [(LABEL + 8, 7)]);
    // The CPU satisfies the wait; the next submit's service resumes the ring.
    p.write(1, 0xb000, &1u32.to_le_bytes()).unwrap();
    let mut c = Capture::default();
    submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
    assert_eq!(labels(&c), [(LABEL + 12, 8)]);
    assert_eq!(read(&r, &p, RPTR, 1), [wptr]);
    assert!(!r.queue_status(1, 3).unwrap().blocked);
}

#[test]
fn unsatisfiable_waits_are_their_own_fault_class_and_name_the_producers() {
    let g = graphics(|w| {
        write(w, LABEL + 8, &[4]);
        wait(w, LABEL, 1);
        eop(w, LABEL + 12, 5);
    });
    // Mapped but idle: bounded rounds, then the queue's state is named.
    let (mut r, mut p, s) = setup(&g, 8);
    let mut c = Capture::default();
    let e = submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap_err();
    let Fault::UnsatisfiedWait {
        address,
        reference,
        last,
        producers,
        ..
    } = &e
    else {
        panic!("{e:?}")
    };
    assert_eq!((*address, *reference, *last), (LABEL, 1, Some(0)));
    assert!(
        producers.contains("queue 3 pipe=0 slot=2 rptr=0x0 idle"),
        "{producers}"
    );
    assert_eq!(
        e.code(),
        5,
        "BAD_PACKET on the wire: prefix kept, context retained"
    );
    assert_eq!(labels(&c), [(LABEL + 8, 4)], "no later fence is fabricated");
    assert!(matches!(c.events.last(), Some(Event::Error { .. })));
    // No queue at all: the same class, failing at once with its own cause.
    r.queue_unmap(1, 3).unwrap();
    let e = submit_synced(&mut r, &s, &mut p, &mut Time, &mut Capture::default()).unwrap_err();
    assert!(
        matches!(&e, Fault::UnsatisfiedWait { producers, .. } if producers == "no compute queue is mapped for this context"),
        "{e:?}"
    );
}

#[test]
fn the_ring_seam_joins_a_straddling_packet() {
    let g = graphics(|w| nop(w, 2));
    let (mut r, mut p, s) = setup(&g, 6); // 16 dwords
    let mut pad = Vec::new();
    nop(&mut pad, 12);
    ring(&mut p, 0, &pad, 12);
    submit_synced(&mut r, &s, &mut p, &mut Time, &mut Capture::default()).unwrap();
    assert_eq!(r.queue_status(1, 3).unwrap().rptr, 12);
    // A five-dword WRITE_DATA at dwords 12..15 and 0.
    let mut rw = Vec::new();
    write(&mut rw, LABEL, &[0x5ea]);
    ring(&mut p, 12, &rw[..4], 1);
    p.write(1, 0xc000, &to_bytes(&rw[4..])).unwrap();
    let mut c = Capture::default();
    submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
    assert_eq!(labels(&c), [(LABEL, 0x5ea)]);
    assert_eq!(read(&r, &p, RPTR, 1), [1]);
}

#[test]
fn refused_ring_packets_stop_only_their_queue_at_a_precise_read_pointer() {
    let cases: Vec<(&str, Box<dyn Fn(&mut Vec<u32>)>)> = vec![
        (
            "DRAW_INDEX_AUTO",
            Box::new(|w| packet(w, op::DRAW_INDEX_AUTO, &[3, 2])),
        ),
        ("EVENT_WRITE_EOP", Box::new(|w| eop(w, LABEL + 8, 1))),
        (
            "SET_CONTEXT_REG",
            Box::new(|w| packet(w, op::SET_CONTEXT_REG, &[0x10, 1])),
        ),
        ("SET_SH_REG", Box::new(|w| sh(w, 0x2c40, &[1]))),
        (
            "CHAIN from the ring",
            Box::new(|w| jump(w, NESTED, 4, true)),
        ),
        (
            "INDIRECT_BUFFER_CONST",
            Box::new(|w| packet(w, op::INDIRECT_BUFFER_CONST, &[NESTED as u32, 0, 4])),
        ),
        ("doorbell write pointer", Box::new(|_| {})),
    ];
    for (reason, bad) in cases {
        let g = graphics(|w| eop(w, LABEL + 16, 9));
        let (mut r, mut p, s) = setup(&g, 8);
        let mut rw = Vec::new();
        write(&mut rw, LABEL, &[1]);
        let at = rw.len() as u32;
        bad(&mut rw);
        write(&mut rw, LABEL + 4, &[2]);
        let wptr = if reason == "doorbell write pointer" {
            64
        } else {
            rw.len() as u32
        };
        ring(&mut p, 0, &rw, wptr);
        let mut c = Capture::default();
        submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
        let st = r.queue_status(1, 3).unwrap();
        let fault = format!("{:?}", st.fault.expect(reason));
        assert!(fault.contains(reason), "{reason}: {fault}");
        if reason == "doorbell write pointer" {
            assert_eq!((st.rptr, labels(&c).len()), (0, 1));
            continue;
        }
        assert_eq!(st.rptr, at, "{reason}");
        assert_eq!(read(&r, &p, RPTR, 1), [at]);
        assert_eq!(labels(&c), [(LABEL, 1), (LABEL + 16, 9)], "{reason}");
        // A later graphics wait on that queue's fence names the faulted queue.
        let g = graphics(|w| wait(w, LABEL + 4, 2));
        p.write(1, 0, &to_bytes(&g)).unwrap();
        let s = Submit {
            ibs: vec![Ib {
                va: IB,
                dwords: g.len() as u32,
                kind: 0,
            }],
            ..s
        };
        let e = submit_synced(&mut r, &s, &mut p, &mut Time, &mut Capture::default()).unwrap_err();
        assert!(
            matches!(&e, Fault::UnsatisfiedWait { producers, .. } if producers.contains("faulted")),
            "{e:?}"
        );
    }
}

/// Records the gap and ring-IB hooks next to the ordinary events.
#[derive(Default)]
struct Hooks {
    c: Capture,
    observe: bool,
    gaps: Vec<executor::Gap>,
    ring_ibs: Vec<(u32, u32, u8, u64, Vec<u8>)>,
}
impl Sink for Hooks {
    fn event(&mut self, e: Event) {
        self.c.event(e);
    }
    fn log(&mut self, l: Log) {
        self.c.log(l);
    }
    fn observe_ib_faults(&self) -> bool {
        self.observe
    }
    fn gap(&mut self, gap: executor::Gap) {
        self.gaps.push(gap);
    }
    fn ring_ib(&mut self, ib: executor::RingIb<'_>) {
        self.ring_ibs
            .push((ib.ctx, ib.queue, ib.depth, ib.va, ib.bytes.to_vec()));
    }
}

#[test]
fn ring_release_mem_interrupts_write_the_label_and_record_only_the_interrupt_gap() {
    // S35 ln17: queue 41 ends its work with RELEASE_MEM data_sel 1, int_sel 3
    // and then waits on that label. Refusing the packet dropped the label and
    // blocked the ring and every graphics wait behind it.
    for data_sel in [0u32, 1, 2] {
        for int_sel in 1..=3u32 {
            let g = graphics(|w| {
                wait(w, LABEL + 4, 7);
                eop(w, LABEL + 16, 9);
            });
            let (mut r, mut p, s) = setup(&g, 8);
            let mut rw = Vec::new();
            packet(
                &mut rw,
                op::RELEASE_MEM,
                &[
                    0x514,
                    data_sel << 29 | int_sel << 24,
                    LABEL as u32,
                    0,
                    0x55,
                    0,
                ],
            );
            if data_sel != 0 {
                wait(&mut rw, LABEL, 0x55);
            }
            write(&mut rw, LABEL + 4, &[7]);
            let wptr = rw.len() as u32;
            ring(&mut p, 0, &rw, wptr);
            let mut h = Hooks::default();
            submit_synced(&mut r, &s, &mut p, &mut Time, &mut h).unwrap();
            let what = format!("data_sel={data_sel} int_sel={int_sel}");
            let expected = if data_sel == 0 {
                vec![(LABEL + 4, 7), (LABEL + 16, 9)]
            } else {
                vec![(LABEL, 0x55), (LABEL + 4, 7), (LABEL + 16, 9)]
            };
            assert_eq!(labels(&h.c), expected, "{what}");
            // The kernel raises the graphics queue's EOP event for int_sel 2:
            // a ring label is never reported with an interrupt selector.
            assert!(
                h.c.events
                    .iter()
                    .all(|e| !matches!(e, Event::Label { int_sel, .. } if *int_sel != 0)),
                "{what}"
            );
            assert_eq!(
                h.gaps,
                [executor::Gap {
                    ctx: 1,
                    queue: 3,
                    packet_va: RING,
                    name: executor::RING_INTERRUPT_GAP,
                    reason: h.gaps[0].reason,
                    selectors: (data_sel as u8, int_sel as u8),
                }],
                "{what}"
            );
            assert!(h.gaps[0].reason.contains("interrupt not delivered"));
            let st = r.queue_status(1, 3).unwrap();
            assert_eq!(
                (st.rptr, st.blocked, st.fault),
                (wptr, false, None),
                "{what}"
            );
            assert_eq!(read(&r, &p, LABEL, 2)[1], 7);
            if data_sel != 0 {
                assert_eq!(read(&r, &p, LABEL, 1), [0x55]);
            }
        }
    }
}

#[test]
fn ring_interrupt_gaps_are_named_unresolved_inventory_records() {
    let g = graphics(|w| eop(w, LABEL + 16, 9));
    let (mut r, mut p, s) = setup(&g, 8);
    let path = std::env::temp_dir().join(format!("opgpu-ring-gap-{}.json", std::process::id()));
    r.inventory = Some(opgpu_runtime::inventory::Inventory::new(path.clone()).unwrap());
    let mut rw = Vec::new();
    release(&mut rw, LABEL, 1, 3);
    release(&mut rw, LABEL + 4, 2, 3);
    let wptr = rw.len() as u32;
    ring(&mut p, 0, &rw, wptr);
    let mut c = Capture::default();
    submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
    assert_eq!(labels(&c), [(LABEL, 1), (LABEL + 4, 2), (LABEL + 16, 9)]);
    let summary = r.inventory.as_ref().unwrap().summary();
    let gaps: Vec<_> = summary["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["requirement"]["kind"] == "gap")
        .collect();
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    let gap = gaps[0];
    assert_eq!(gap["requirement"]["name"], executor::RING_INTERRUPT_GAP);
    assert_eq!(gap["requirement"]["queue"], 3);
    assert_eq!(gap["requirement"]["selectors"], serde_json::json!([1, 3]));
    assert_eq!(gap["counts"]["unresolved"], 2);
    assert_eq!(gap["counts"]["refused"], 0);
    assert_eq!(gap["counts"]["executed"], 2);
    let _ = std::fs::remove_file(path);
}

#[test]
fn unsatisfied_waits_name_the_wait_a_blocked_ring_is_stopped_at() {
    for nested in [false, true] {
        let g = graphics(|w| wait(w, LABEL + 8, 1));
        let (mut r, mut p, s) = setup(&g, 8);
        let mut body = Vec::new();
        write(&mut body, LABEL + 12, &[1]);
        let at = body.len() as u64 * 4;
        // Mask 0xff00, function GREATER (6): visible in the report.
        packet(
            &mut body,
            op::WAIT_REG_MEM,
            &[0x16, LABEL as u32, 0, 0x300, 0xff00, 10],
        );
        write(&mut body, LABEL + 8, &[1]);
        // The read pointer stops on the wait, or after the IB packet that called it.
        let (rw, va, depth, rptr) = if nested {
            p.write(1, 0x3000, &to_bytes(&body)).unwrap();
            let mut rw = Vec::new();
            jump(&mut rw, NESTED, body.len(), false);
            let called = rw.len() as u64;
            (rw, NESTED + at, 1, called)
        } else {
            (body, RING + at, 0, at / 4)
        };
        let wptr = rw.len() as u32;
        ring(&mut p, 0, &rw, wptr);
        let e = submit_synced(&mut r, &s, &mut p, &mut Time, &mut Capture::default()).unwrap_err();
        let Fault::UnsatisfiedWait { producers, .. } = &e else {
            panic!("{e:?}")
        };
        assert!(
            producers.contains(&format!(
                "queue 3 pipe=0 slot=2 rptr={rptr:#x} blocked at a wait: packet_va={va:#x} depth={depth} address={LABEL:#x} reference=0x300 mask=0xff00 function=Greater"
            )),
            "{producers}"
        );
    }
}

#[test]
fn ring_bytes_reach_the_sink_only_when_diagnostics_observe_them() {
    for observe in [false, true] {
        let g = graphics(|w| nop(w, 2));
        let (mut r, mut p, s) = setup(&g, 8);
        let mut ib = Vec::new();
        write(&mut ib, LABEL + 4, &[1]);
        p.write(1, 0x3000, &to_bytes(&ib)).unwrap();
        let mut rw = Vec::new();
        jump(&mut rw, NESTED, ib.len(), false);
        release(&mut rw, LABEL, 2, 0);
        let wptr = rw.len() as u32;
        ring(&mut p, 0, &rw, wptr);
        let mut h = Hooks {
            observe,
            ..Hooks::default()
        };
        submit_synced(&mut r, &s, &mut p, &mut Time, &mut h).unwrap();
        assert_eq!(labels(&h.c), [(LABEL + 4, 1), (LABEL, 2)]);
        let seen = h.ring_ibs;
        if observe {
            assert_eq!(
                seen,
                [
                    (1, 3, 0, RING, to_bytes(&rw)),
                    (1, 3, 1, NESTED, to_bytes(&ib)),
                ]
            );
        } else {
            assert!(seen.is_empty());
        }
    }
}

#[test]
fn unmap_abandons_a_blocked_ring() {
    let g = graphics(|w| nop(w, 2));
    let (mut r, mut p, s) = setup(&g, 8);
    let mut rw = Vec::new();
    wait(&mut rw, LABEL, 1);
    write(&mut rw, LABEL + 4, &[1]);
    let wptr = rw.len() as u32;
    ring(&mut p, 0, &rw, wptr);
    submit_synced(&mut r, &s, &mut p, &mut Time, &mut Capture::default()).unwrap();
    assert!(r.queue_status(1, 3).unwrap().blocked);
    r.queue_unmap(1, 3).unwrap();
    assert!(r.queue_status(1, 3).is_none());
    assert!(r.queue_unmap(1, 3).is_err());
    p.write(1, 0xb000, &1u32.to_le_bytes()).unwrap();
    let mut c = Capture::default();
    submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
    assert!(labels(&c).is_empty(), "abandoned work never runs");
    // A fresh map of the same identity starts at read pointer zero.
    r.queue_map(1, qmap(8)).unwrap();
    assert_eq!(r.queue_status(1, 3).unwrap().rptr, 0);
    r.destroy(1).unwrap();
    assert!(r.queue_status(1, 3).is_none());
}

#[test]
fn nested_buffers_run_from_the_ring_and_resume_inside_after_a_wait() {
    let g = graphics(|w| nop(w, 2));
    let (mut r, mut p, s) = setup(&g, 8);
    let mut ib = Vec::new();
    write(&mut ib, LABEL + 4, &[1]);
    wait(&mut ib, LABEL, 1);
    write(&mut ib, LABEL + 8, &[2]);
    p.write(1, 0x3000, &to_bytes(&ib)).unwrap();
    let mut rw = Vec::new();
    jump(&mut rw, NESTED, ib.len(), false);
    let after_ib = rw.len() as u32;
    release(&mut rw, LABEL + 12, 3, 0);
    let wptr = rw.len() as u32;
    ring(&mut p, 0, &rw, wptr);
    let mut c = Capture::default();
    submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
    assert_eq!(labels(&c), [(LABEL + 4, 1)]);
    let st = r.queue_status(1, 3).unwrap();
    // The CP has fetched the IB packet; the ring slot may be reused.
    assert!(st.blocked);
    assert_eq!(st.rptr, after_ib);
    p.write(1, 0xb000, &1u32.to_le_bytes()).unwrap();
    let mut c = Capture::default();
    submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
    assert_eq!(labels(&c), [(LABEL + 8, 2), (LABEL + 12, 3)]);
    assert_eq!(read(&r, &p, RPTR, 1), [wptr]);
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

#[test]
fn ring_dispatches_use_queue_registers_and_the_absolute_indirect_form() {
    // Graphics waits on the ring's release, after both dispatches committed.
    let g = graphics(|w| {
        wait(w, LABEL, 1);
        eop(w, LABEL + 8, 2);
    });
    let (mut r, mut p, s) = setup(&g, 8);
    let mut code = vec![mov(1, 0xff), 0xdecafbad];
    code.extend(store(1, 0, 0, 0));
    code.push(END);
    p.write(1, 0x4000, &to_bytes(&code)).unwrap();
    p.write(1, 0xa000, &to_bytes(&[1, 1, 1])).unwrap();
    let d = |va: u64| [va as u32, (va >> 32) as u32 | 4 << 16, 2048, 0x24fac];
    let mut rw = Vec::new();
    sh(&mut rw, 0x2e07, &[2, 1, 1]);
    sh(&mut rw, 0x2e0c, &[(CODE >> 8) as u32, (CODE >> 40) as u32]);
    sh(&mut rw, 0x2e12, &[1 | 1 << 6, 4 << 1]);
    sh(&mut rw, 0x2e40, &d(DATA));
    packet(&mut rw, op::DISPATCH_DIRECT, &[1, 1, 1, 5]);
    sh(&mut rw, 0x2e40, &d(DATA + 0x100));
    packet(
        &mut rw,
        op::DISPATCH_INDIRECT,
        &[ARGS as u32, (ARGS >> 32) as u32, 5],
    );
    release(&mut rw, LABEL, 1, 0);
    let wptr = rw.len() as u32;
    ring(&mut p, 0, &rw, wptr);
    let mut c = Capture::default();
    let sum = submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
    assert_eq!(read(&r, &p, DATA, 3), [0xdecafbad, 0xdecafbad, 0xa5a5a5a5]);
    assert_eq!(read(&r, &p, DATA + 0x100, 2), [0xdecafbad; 2]);
    assert_eq!(labels(&c), [(LABEL, 1), (LABEL + 8, 2)]);
    let st = r.queue_status(1, 3).unwrap();
    assert_eq!((st.dispatches, st.rptr), (2, wptr));
    // Ring work is the queue's, not the graphics submit's; its registers too.
    assert_eq!(sum.executed_dispatches, 0);
    assert_eq!(r.state(1).unwrap().regs.get(0x2e07), None);
}

#[test]
fn queue_map_and_unmap_replay_through_the_message_boundary() {
    let mut r = Runtime::default();
    r.create(1).unwrap();
    let message = |ty: u16, body: &[u8]| {
        let mut m = 0x5047_504fu32.to_le_bytes().to_vec();
        m.extend(1u16.to_le_bytes());
        m.extend(ty.to_le_bytes());
        m.extend((body.len() as u32).to_le_bytes());
        m.extend(1u32.to_le_bytes());
        m.extend(body);
        m
    };
    let mut body = Vec::new();
    for v in [1u32, 3, 0, 2, 0, 12] {
        body.extend(v.to_le_bytes());
    }
    for v in [RING, RPTR, BELL] {
        body.extend(v.to_le_bytes());
    }
    let mut p = PageImages::default();
    let mut c = Capture::default();
    dump::execute_message(&mut r, &mut p, &message(0x32, &body), &mut Time, &mut c).unwrap();
    assert_eq!(r.queue_status(1, 3).unwrap().map, qmap(12));
    assert!(
        dump::execute_message(&mut r, &mut p, &message(0x32, &body), &mut Time, &mut c).is_err()
    );
    let unmap: Vec<u8> = [1u32, 3].iter().flat_map(|v| v.to_le_bytes()).collect();
    dump::execute_message(&mut r, &mut p, &message(0x34, &unmap), &mut Time, &mut c).unwrap();
    assert!(r.queue_status(1, 3).is_none());
    // Unknown contexts are NO_CONTEXT, as for every other request.
    body[..4].copy_from_slice(&9u32.to_le_bytes());
    assert!(matches!(
        dump::execute_message(&mut r, &mut p, &message(0x32, &body), &mut Time, &mut c),
        Err(Fault::NoContext(9))
    ));
}

#[test]
fn empty_submit_kicks_compute_without_a_graphics_ib_and_unmap_abandons_waits() {
    let (mut r, mut p, mut s) = setup(&[], 8);
    s.ibs.clear();
    let mut work = Vec::new();
    write(&mut work, LABEL, &[7]);
    wait(&mut work, LABEL + 4, 9);
    write(&mut work, LABEL + 8, &[11]);
    ring(&mut p, 0, &work, work.len() as u32);
    let mut c = Capture::default();
    announce(&mut r, &p);
    dump::execute_message(
        &mut r,
        &mut p,
        &dump::submit_message(&s, 1),
        &mut Time,
        &mut c,
    )
    .unwrap();
    assert_eq!(read(&r, &p, LABEL, 3), [7, 0, 0]);
    assert!(r.queue_status(1, 3).unwrap().blocked);
    r.queue_unmap(1, 3).unwrap();
    r.queue_map(1, qmap(8)).unwrap();
    // Same identity can be reused after close/unmap; its old snapshot is gone.
    let mut next = Vec::new();
    write(&mut next, LABEL + 12, &[13]);
    ring(&mut p, 0, &next, next.len() as u32);
    s.submit_id += 1;
    submit_synced(&mut r, &s, &mut p, &mut Time, &mut Capture::default()).unwrap();
    assert_eq!(read(&r, &p, LABEL, 4), [7, 0, 0, 13]);
    r.destroy(1).unwrap();
    assert!(r.queue_status(1, 3).is_none());
}

#[test]
fn compute_uses_only_the_announced_doorbell_through_command_backing() {
    struct Ordered {
        pages: PageImages,
        acquires: Cell<u32>,
    }
    impl Backing for Ordered {
        fn check(&self, id: u32, off: u64, n: usize, write: bool) -> Result<(), String> {
            self.pages.check(id, off, n, write)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            assert_ne!(
                off, BELL_OFFSET,
                "doorbell must never use the byte-copy path"
            );
            self.pages.read(id, off, out)
        }
        fn read_acquire(&self, spans: &[(u32, u64, usize)], out: &mut [u8]) -> Result<(), String> {
            assert_eq!(spans, &[(1, BELL_OFFSET, 4)]);
            self.acquires.set(self.acquires.get() + 1);
            self.pages.read_acquire(spans, out)
        }
        fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
            self.pages.write(id, off, data)
        }
    }
    let (mut r, mut p, mut s) = setup(&[], 8);
    s.ibs.clear();
    let mut work = Vec::new();
    write(&mut work, LABEL, &[17]);
    ring(&mut p, 0, &work, work.len() as u32);
    let mut backing = Ordered {
        pages: p,
        acquires: Cell::new(0),
    };
    announce(&mut r, &backing);
    backing.acquires.set(0);
    r.submit(&s, &mut backing, &mut Time, &mut Capture::default())
        .unwrap();
    assert_eq!(backing.acquires.get(), 0);
    assert_eq!(read(&r, &backing.pages, RPTR, 1), [work.len() as u32]);
    assert_eq!(read(&r, &backing.pages, LABEL, 1), [17]);
}

#[test]
fn doorbell_published_after_the_mapping_snapshot_waits_for_the_next_synced_kick() {
    let (mut r, mut p, mut s) = setup(&[], 8);
    s.ibs.clear();
    let new_va = 0x90000;
    let mut work = Vec::new();
    write(&mut work, LABEL, &[1]);
    let first = work.len() as u32;
    wait(&mut work, LABEL + 4, 7);
    write(&mut work, LABEL + 8, &[2]);
    let announced = work.len() as u32;
    ring(&mut p, 0, &work, announced);
    // This is the write pointer acquired BEFORE the kernel's immutable MAP
    // plan. The first request will stop at the wait and retain its frames.
    let mut c = Capture::default();
    dump::execute_message(
        &mut r,
        &mut p,
        &dump::doorbell_message(1, 3, announced, 1),
        &mut Time,
        &mut c,
    )
    .unwrap();
    r.submit(&s, &mut p, &mut Time, &mut c).unwrap();
    assert_eq!(r.queue_status(1, 3).unwrap().rptr, first);
    assert!(r.queue_status(1, 3).unwrap().blocked);

    // A guest maps a new buffer and appends work using it after that plan
    // freezes. Shared RAM/doorbell changes are visible now, but MAP is not.
    let mut later = Vec::new();
    write(&mut later, new_va, &[42]);
    let newer = announced + later.len() as u32;
    ring(&mut p, announced, &later, newer);
    p.write(1, 0xb004, &7u32.to_le_bytes()).unwrap();
    // Resuming pending frames and then trying another acquisition, including
    // post-submit service, must not execute the newly published work.
    c = Capture::default();
    r.submit(&s, &mut p, &mut Time, &mut c).unwrap();
    let q = r.queue_status(1, 3).unwrap();
    assert!(q.fault.is_none() && !q.blocked, "{q:?}");
    assert_eq!(q.rptr, announced);
    assert_eq!(labels(&c), [(LABEL + 8, 2)]);
    assert_eq!(read(&r, &p, RPTR, 1), [announced]);

    // The next poll acquires the newer pointer, exports its mapping, then
    // sends DOORBELL and the empty SUBMIT. The queue stays usable throughout.
    let map = Map {
        va: new_va,
        size: 4,
        attr: memory::GPU_READ | memory::GPU_WRITE,
        backing: 1,
        backing_offset: 0xd200,
    };
    for msg in [
        dump::map_message(1, &map, 2),
        dump::doorbell_message(1, 3, newer, 3),
        dump::submit_message(&s, 4),
    ] {
        dump::execute_message(&mut r, &mut p, &msg, &mut Time, &mut c).unwrap();
    }
    assert_eq!(read(&r, &p, new_va, 1), [42]);
    assert_eq!(read(&r, &p, RPTR, 1), [newer]);
    assert!(r.queue_status(1, 3).unwrap().fault.is_none());
    assert!(r.queue_doorbell(1, 63, 0).is_err());
    assert!(matches!(
        r.queue_doorbell(9, 3, 0),
        Err(Fault::NoContext(9))
    ));
}

#[test]
fn label_budget_is_shared_across_compute_queues_and_service_rounds() {
    let (mut r, mut p, mut s) = setup(&[], 8);
    s.ibs.clear();
    r.limits.max_labels = 2;
    let mut first = Vec::new();
    write(&mut first, LABEL, &[1]);
    wait(&mut first, LABEL + 4, 2);
    write(&mut first, LABEL + 8, &[3]);
    ring(&mut p, 0, &first, first.len() as u32);
    // The second queue releases the first queue's wait. A later service round
    // must keep charging the same response, rather than resetting its budget.
    let second_map = QueueMap {
        queue: 4,
        slot: 3,
        ring_va: DATA,
        rptr_va: RPTR + 4,
        doorbell_va: BELL + 4,
        ..qmap(8)
    };
    r.queue_map(1, second_map).unwrap();
    let mut second = Vec::new();
    write(&mut second, LABEL + 4, &[2]);
    p.write(1, 0x8000, &to_bytes(&second)).unwrap();
    p.write(1, BELL_OFFSET + 4, &(second.len() as u32).to_le_bytes())
        .unwrap();
    let mut c = Capture::default();
    let sum = submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
    assert_eq!(sum.labels, 2);
    assert_eq!(labels(&c).len(), 2);
    assert_eq!(read(&r, &p, LABEL, 3), [1, 2, 0]);
    assert!(r
        .queue_status(1, 3)
        .unwrap()
        .fault
        .unwrap()
        .to_string()
        .contains("budget"));
}

/// Discovery (OPGPU_DISCOVERY=1) skips a packet the ring admission refuses and
/// keeps executing the ring; ring framing faults still stop the queue.
#[test]
fn discovery_skips_refused_ring_packets_and_keeps_framing_faults() {
    for (reason, framing) in [("DRAW_INDEX_AUTO", false), ("CHAIN from the ring", true)] {
        let g = graphics(|w| eop(w, LABEL + 16, 9));
        let (mut r, mut p, s) = setup(&g, 8);
        let mut inventory = inventory::Inventory::default();
        inventory.enable_discovery();
        r.inventory = Some(inventory);
        let mut rw = Vec::new();
        write(&mut rw, LABEL, &[1]);
        let at = rw.len() as u32;
        if framing {
            jump(&mut rw, NESTED, 4, true);
        } else {
            packet(&mut rw, op::DRAW_INDEX_AUTO, &[3, 2]);
        }
        write(&mut rw, LABEL + 4, &[2]);
        let wptr = rw.len() as u32;
        ring(&mut p, 0, &rw, wptr);
        let mut c = Capture::default();
        submit_synced(&mut r, &s, &mut p, &mut Time, &mut c).unwrap();
        let st = r.queue_status(1, 3).unwrap();
        if framing {
            let fault = format!("{:?}", st.fault.expect(reason));
            assert!(fault.contains(reason), "{fault}");
            assert_eq!(st.rptr, at);
            assert_eq!(labels(&c), [(LABEL, 1), (LABEL + 16, 9)]);
            continue;
        }
        assert_eq!((st.rptr, st.fault), (wptr, None));
        assert_eq!(read(&r, &p, RPTR, 1), [wptr]);
        assert_eq!(labels(&c), [(LABEL, 1), (LABEL + 4, 2), (LABEL + 16, 9)]);
        assert!(c.logs.iter().any(|l| l.action == "discovery_skipped"));
        let summary = r.inventory.as_ref().unwrap().summary();
        assert_eq!(summary["skipped"]["total"], 1);
        let signature = &summary["skipped"]["records"][0]["signature"];
        assert!(
            signature["reason"].as_str().unwrap().contains(reason),
            "{signature}"
        );
    }
}
