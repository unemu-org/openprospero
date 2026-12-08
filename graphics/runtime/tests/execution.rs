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

#[path = "support/private_capture.rs"]
mod private_capture;
#[path = "support/setup_r11.rs"]
mod setup_r11;

#[test]
#[ignore = "requires OPGPU_SETUP_R11_DIR; preceding submits and exact damaged root, no GPU"]
fn private_setup_r11_predecessors_complete_before_damaged_submit_534() {
    setup_r11::replay(false);
}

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
fn eos(va: u64, event: u32, data_sel: u32, data: u32) -> Vec<u32> {
    packet(
        op::EVENT_WRITE_EOS,
        &[event, va as u32, (va >> 32) as u32 | (data_sel << 29), data],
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
        .device
        .mappings
        .map(1, map(IB, words.len() as u64 * 4, GPU_READ, 0x100))
        .unwrap();
    runtime
        .device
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
    r.device.mappings.read(p, ctx, va, &mut b).unwrap();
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
fn eos_cs_done_and_ps_done_publish_32_bit_fences_and_preserve_neighbors() {
    // Synthetic equivalent of the reported event=1583 (0x62f), CMD=2, data=1.
    // AMD's EOS CMD=1 is a GDS copy, unlike EOP's 32-bit immediate selector.
    for event in [0x62f, 0x630] {
        for compute in [false, true] {
            let mut words = eos(LABEL + 4, event, 2, 1);
            if compute {
                words[0] |= opgpu_pm4::header::SHADER_TYPE_COMPUTE;
            }
            words.extend(packet(
                op::WAIT_REG_MEM,
                &[
                    0x13,
                    (LABEL + 4) as u32,
                    (LABEL >> 32) as u32,
                    1,
                    u32::MAX,
                    4,
                ],
            ));
            words.extend(eop(LABEL + 16, 1, 2, 42, false));
            let (mut r, mut pages, submit) = setup(&words);
            let mut out = Capture::default();
            let sum = r
                .submit(&submit, &mut pages, &mut Time(0), &mut out)
                .unwrap();
            assert_eq!(labels(&out), [(LABEL + 4, 1, 4, 0), (LABEL + 16, 42, 4, 2)]);
            assert_eq!(sum.labels, 2);
            assert_eq!(read(&r, &pages, 1, LABEL, 4), [0xa5; 4]);
            assert_eq!(read(&r, &pages, 1, LABEL + 4, 4), 1u32.to_le_bytes());
            assert_eq!(read(&r, &pages, 1, LABEL + 8, 8), [0xa5; 8]);
            assert_eq!(out.logs[0].action, "eos");
            assert_eq!(out.logs[0].selectors, Some((2, 0)));
        }
    }
}

#[test]
fn eos_invalid_controls_selectors_lengths_and_ce_withhold_later_labels() {
    let mut cases = Vec::new();
    for selector in [0, 1, 3, 4, 5, 6, 7] {
        cases.push((eos(LABEL, 0x62f, selector, 1), 0));
    }
    for event in [0x52f, 0x614, 0x62f | (1 << 20), 0x630 | (1 << 6)] {
        cases.push((eos(LABEL, event, 2, 1), 0));
    }
    for bit in 16..29 {
        let mut words = eos(LABEL, 0x62f, 2, 1);
        words[3] |= 1 << bit;
        cases.push((words, 0));
    }
    cases.push((packet(op::EVENT_WRITE_EOS, &[0x62f; 3]), 0));
    cases.push((packet(op::EVENT_WRITE_EOS, &[0x62f; 5]), 0));
    cases.push((eos(LABEL, 0x62f, 2, 1), 1));
    for (mut words, kind) in cases {
        words.extend(eop(LABEL + 16, 1, 2, 42, false));
        let (mut r, mut pages, mut submit) = setup(&words);
        submit.ibs[0].kind = kind;
        let mut out = Capture::default();
        assert!(
            matches!(
                r.submit(&submit, &mut pages, &mut Time(0), &mut out),
                Err(Fault::BadPacket { .. })
            ),
            "{words:x?} kind={kind}"
        );
        assert!(labels(&out).is_empty());
        assert_eq!(read(&r, &pages, 1, LABEL, 64), [0xa5; 64]);
    }
}

#[test]
fn eos_checks_mapping_alignment_and_label_budget_before_publication() {
    for address in [LABEL + 1, LABEL + 64, 1 << 40, LABEL] {
        let (mut r, mut pages, submit) = setup(&eos(address, 0x62f, 2, 1));
        if address == LABEL {
            r.limits.max_labels = 0;
        }
        let mut out = Capture::default();
        assert!(r
            .submit(&submit, &mut pages, &mut Time(0), &mut out)
            .is_err());
        assert!(labels(&out).is_empty());
        assert_eq!(read(&r, &pages, 1, LABEL, 64), [0xa5; 64]);
    }
    let (mut r, mut pages, submit) = setup(&eos(LABEL, 0x62f, 2, 1));
    r.device.mappings.unmap(1, LABEL, 64).unwrap();
    r.device
        .mappings
        .map(1, map(LABEL, 64, GPU_READ, 0x5000))
        .unwrap();
    let mut out = Capture::default();
    assert!(matches!(
        r.submit(&submit, &mut pages, &mut Time(0), &mut out),
        Err(Fault::BadAddress { .. })
    ));
    assert!(labels(&out).is_empty());
    assert_eq!(read(&r, &pages, 1, LABEL, 64), [0xa5; 64]);
}

#[test]
fn eos_only_requires_four_writable_bytes_at_the_end_of_a_mapping() {
    let target = 0xab_1234_567c;
    let (mut runtime, mut pages, submit) = setup(&eos(target, 0x630, 2, 0xfeed_beef));
    runtime.device.mappings.unmap(1, LABEL, 64).unwrap();
    runtime
        .device
        .mappings
        .map(1, map(target, 4, GPU_READ | GPU_WRITE, 0x5000))
        .unwrap();
    let mut out = Capture::default();
    runtime
        .submit(&submit, &mut pages, &mut Time(0), &mut out)
        .unwrap();
    assert_eq!(labels(&out), [(target, 0xfeed_beef, 4, 0)]);
    assert_eq!(
        read(&runtime, &pages, 1, target, 4),
        0xfeed_beefu32.to_le_bytes()
    );
    let mut neighbor = [0; 4];
    pages.read(9, 0x5004, &mut neighbor).unwrap();
    assert_eq!(neighbor, [0xa5; 4]);
}

#[test]
fn eos_gds_selector_never_publishes_its_index_and_count_as_a_fence() {
    // Mesa sid.h: EOS_DATA_SEL_GDS + EOP_DATA_GDS(3, 2). The fourth
    // dword describes two GDS words, not the immediate value 0x20003.
    for event in [0x62f, 0x630] {
        let mut words = eos(LABEL, event, 1, 0x0002_0003);
        words.extend(eop(LABEL + 16, 1, 2, 42, false));
        let (mut runtime, mut pages, submit) = setup(&words);
        let mut out = Capture::default();
        let fault = runtime
            .submit(&submit, &mut pages, &mut Time(0), &mut out)
            .unwrap_err();
        assert!(
            matches!(fault, Fault::BadPacket { ref reason, .. } if reason.contains("1 requires GDS"))
        );
        assert!(labels(&out).is_empty());
        assert_failed(&out, 5);
        assert_eq!(read(&runtime, &pages, 1, LABEL, 64), [0xa5; 64]);
    }
}

#[test]
fn event_and_eos_publication_failures_withhold_all_completion() {
    struct FailedPublication(PageImages);
    impl Backing for FailedPublication {
        fn check(&self, id: u32, off: u64, n: usize, write: bool) -> Result<(), String> {
            self.0.check(id, off, n, write)
        }
        fn read(&self, id: u32, off: u64, bytes: &mut [u8]) -> Result<(), String> {
            self.0.read(id, off, bytes)
        }
        fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
            self.0.write(id, off, bytes)
        }
        fn publish(&mut self) -> Result<(), String> {
            Err("authored publication failure".into())
        }
    }
    for mut words in [
        eos(LABEL, 0x62f, 2, 1),
        packet(op::EVENT_WRITE, &[0x00100716]),
        packet(op::EVENT_WRITE, &[0x72c]),
        packet(op::EVENT_WRITE, &[0x72e]),
    ] {
        words.extend(eop(LABEL + 16, 1, 2, 42, false));
        let (mut runtime, pages, submit) = setup(&words);
        let mut backing = FailedPublication(pages);
        let mut out = Capture::default();
        assert!(runtime
            .submit(&submit, &mut backing, &mut Time(0), &mut out)
            .is_err());
        assert!(labels(&out).is_empty());
        assert_eq!(read(&runtime, &backing, 1, LABEL, 64), [0xa5; 64]);
        assert!(!out
            .events
            .iter()
            .any(|e| matches!(e, Event::SubmitComplete { .. })));
    }
}

#[test]
fn event_write_flushes_are_barriers_without_labels_or_statistics_changes() {
    for control in [
        0x407, 0x40f, 0x410, // CS/VS/PS_PARTIAL_FLUSH.
        0x006, 0x016, 0x706, 0x716, 0x00100706, 0x00100716, // Cache flush, optional INV_L2.
        0x024,      // VGT_FLUSH.
        0x02a, 0x02c, 0x02e, 0x031, // DB cache, DB meta, CB meta, CB pixel data.
        0x72c, 0x72e, // GFX7 DB/CB metadata cache-flush index (ln7).
    ] {
        let (mut r, mut pages, submit) = setup(&packet(op::EVENT_WRITE, &[control]));
        let mut out = Capture::default();
        let sum = r
            .submit(&submit, &mut pages, &mut Time(0), &mut out)
            .unwrap();
        assert_eq!(sum.barriers, 1, "{control:#x}");
        assert_eq!(sum.labels, 0);
        assert_eq!(r.state(1).unwrap().pipeline_stats_enabled, None);
        assert!(labels(&out).is_empty());
        assert_eq!(read(&r, &pages, 1, LABEL, 64), [0xa5; 64]);
        assert_eq!(out.logs[0].action, "event_write_barrier");
    }
}

#[test]
fn event_write_admitted_types_reject_every_other_index_and_control() {
    // Mesa ac_cmdbuf_event_write and gfx7.json; Linux sid.h index 7/INV_L2;
    // ln7 additionally witnesses index 7 for CB/DB metadata, with no controls.
    for (event, indices, l2_indices) in [
        (0x07, &[4][..], &[][..]),
        (0x0f, &[4][..], &[][..]),
        (0x10, &[4][..], &[][..]),
        (0x06, &[0, 7][..], &[7][..]),
        (0x16, &[0, 7][..], &[7][..]),
        (0x24, &[0][..], &[][..]),
        (0x2a, &[0][..], &[][..]),
        (0x2c, &[0, 7][..], &[][..]),
        (0x2e, &[0, 7][..], &[][..]),
        (0x31, &[0][..], &[][..]),
        (0x19, &[0][..], &[][..]),
        (0x1a, &[0][..], &[][..]),
    ] {
        for index in 0..16 {
            for reserved in [0, 1 << 20, 1 << 31] {
                let accepted = match reserved {
                    0 => indices.contains(&index),
                    0x0010_0000 => l2_indices.contains(&index),
                    _ => false,
                };
                let control = event | index << 8 | reserved;
                let mut words = packet(op::EVENT_WRITE, &[control]);
                words.extend(eop(LABEL, 1, 2, 42, false));
                let (mut runtime, mut pages, submit) = setup(&words);
                let mut out = Capture::default();
                let result = runtime.submit(&submit, &mut pages, &mut Time(0), &mut out);
                if accepted {
                    let sum = result.unwrap_or_else(|e| panic!("{control:#x}: {e:?}"));
                    assert_eq!(sum.barriers, u64::from(!matches!(event, 0x19 | 0x1a)));
                    assert_eq!(labels(&out), [(LABEL, 42, 4, 2)]);
                } else {
                    assert!(
                        matches!(result, Err(Fault::BadPacket { .. })),
                        "{control:#x}"
                    );
                    assert!(labels(&out).is_empty(), "{control:#x}");
                    assert_eq!(read(&runtime, &pages, 1, LABEL, 64), [0xa5; 64]);
                }
            }
        }
    }
}

#[test]
fn event_write_invalid_indices_controls_sampling_and_ce_stay_strict() {
    for body in [
        vec![0x007],
        vec![0x00f],
        vec![0x010], // Partial flush requires index 4.
        vec![0x406],
        vec![0x416],      // Cache flush cannot use partial-flush index.
        vec![0x00100016], // INV_L2 requires cache-flush index 7.
        vec![0x00100407],
        vec![0x80000407], // Unknown partial-flush controls.
        vec![0x62f],
        vec![0x630],
        vec![0x514],       // EOS/EOP events use their own opcodes.
        vec![0x416, 0, 0], // Sampling body is not a cache event.
        vec![0x16, 0],
        vec![0x724],
        vec![0x1e, 0, 0],
    ] {
        let mut words = packet(op::EVENT_WRITE, &body);
        words.extend(eop(LABEL, 1, 2, 42, false));
        let (mut r, mut pages, submit) = setup(&words);
        let mut out = Capture::default();
        assert!(
            matches!(
                r.submit(&submit, &mut pages, &mut Time(0), &mut out),
                Err(Fault::BadPacket { .. })
            ),
            "{body:x?}"
        );
        assert!(labels(&out).is_empty());
    }
    let (mut r, mut pages, mut submit) = setup(&packet(op::EVENT_WRITE, &[0x407]));
    submit.ibs[0].kind = 1;
    assert!(matches!(
        r.submit(&submit, &mut pages, &mut Time(0), &mut Capture::default()),
        Err(Fault::BadPacket { .. })
    ));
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
    r.device
        .mappings
        .map(1, map(LABEL, 4, GPU_READ | GPU_WRITE, 100))
        .unwrap();
    r.device
        .mappings
        .map(1, map(LABEL + 4, 12, GPU_READ | GPU_WRITE, 104))
        .unwrap();
    r.device
        .mappings
        .map(1, map(0x400000, 16, GPU_READ | GPU_WRITE, 100))
        .unwrap();
    r.device
        .mappings
        .write(&mut p, 1, LABEL, &123456u64.to_le_bytes())
        .unwrap();
    assert_eq!(read(&r, &p, 1, 0x400000, 8), 123456u64.to_le_bytes());
    assert!(r.device.mappings.read(&p, 2, LABEL, &mut [0; 8]).is_err());
    r.device.mappings.attr(1, LABEL + 4, 4, GPU_READ).unwrap();
    assert!(r
        .device
        .mappings
        .write(&mut p, 1, LABEL, &0u64.to_le_bytes())
        .is_err());
    assert_eq!(read(&r, &p, 1, LABEL, 8), 123456u64.to_le_bytes());
    r.device.mappings.attr(1, LABEL + 4, 4, GPU_WRITE).unwrap();
    assert!(r.device.mappings.read(&p, 1, LABEL, &mut [0; 8]).is_err());
    r.device
        .mappings
        .attr(1, LABEL + 4, 4, GPU_READ | GPU_WRITE)
        .unwrap();
    r.device.mappings.unmap(1, LABEL + 4, 4).unwrap();
    assert!(r
        .device
        .mappings
        .write(&mut p, 1, LABEL, &0u64.to_le_bytes())
        .is_err());
    assert_eq!(read(&r, &p, 1, 0x400000, 8), 123456u64.to_le_bytes());
    r.destroy(1).unwrap();
    r.create(1).unwrap();
    assert!(r
        .device
        .mappings
        .read(&p, 1, 0x400000, &mut [0; 4])
        .is_err());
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
        r.device.mappings.unmap(1, LABEL, 64).unwrap();
        r.device
            .mappings
            .map(1, map(LABEL, 4, GPU_READ | GPU_WRITE, 0x5000))
            .unwrap();
        r.device
            .mappings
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
    r.device
        .mappings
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
    r.device
        .mappings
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
        r.device
            .mappings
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
fn ib_gfx7_metadata_preserves_call_chain_and_constant_engine_execution() {
    // Each metadata bit independently, every VMID, and the documented cache
    // values together with VALID/TCL2_VOLATILE (Linux v6.12 cikd.h/gfx_v7_0.c).
    let mut controls = vec![0, 1 << 22, 1 << 23, 1 << 28, 1 << 29];
    controls.extend((24..28).map(|bit| 1 << bit));
    controls.extend((0..16).map(|vmid| vmid << 24));
    controls.extend((0..3).map(|policy| policy << 28 | 0x0fc0_0000));
    let target = IB + 0x1000;
    for constant in [false, true] {
        for chain in [false, true] {
            for &control in &controls {
                let callee = write(LABEL, 0x500, &[2]);
                let mut root = jump(target, callee.len() as u32, chain, constant);
                root[3] |= control;
                root.extend(write(LABEL, 0x500, &[3]));
                let (mut r, mut p, s) = setup(&root);
                p.insert(9, 0x2000, to_bytes(&callee)).unwrap();
                r.device
                    .mappings
                    .map(1, map(target, callee.len() as u64 * 4, GPU_READ, 0x2000))
                    .unwrap();
                let mut c = Capture::default();
                r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap();
                let values: Vec<_> = labels(&c).iter().map(|l| l.1).collect();
                assert_eq!(
                    values,
                    if chain { vec![2] } else { vec![2, 3] },
                    "control={control:#010x}"
                );
                assert_eq!(c.logs[1].kind, u32::from(constant));
            }
        }
    }
}

#[test]
fn ib_unsupported_fields_report_names_and_all_raw_words() {
    let mut cases = vec![
        (1, 0, 0, "SWAP"),
        (2, 0, 0, "SWAP"),
        (3, 0, 0, "SWAP"),
        (0, 0, 1 << 21, "PRE_ENA"),
        (0, 0, 3 << 28, "CACHE_POLICY"),
        (0, 0, 1 << 30, "control"),
        (0, 0, 1 << 31, "control"),
    ];
    cases.extend((8..32).map(|bit| (0, 1 << bit, 0, "address")));
    for constant in [false, true] {
        for &(swap, base_hi, control, name) in &cases {
            let mut bad = jump(IB + 0x1000, 4, false, constant);
            bad[1] |= swap;
            bad[2] = base_hi;
            bad[3] |= control;
            let mut root = write(LABEL, 0x500, &[1]);
            let at = IB + root.len() as u64 * 4;
            root.extend(&bad);
            root.extend(write(LABEL, 0x500, &[3]));
            let (mut r, mut p, s) = setup(&root);
            let mut c = Capture::default();
            let err = r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap_err();
            let Fault::BadPacket { va, reason } = err else {
                panic!("{err:?}")
            };
            assert_eq!(va, at);
            assert!(reason.contains(name), "{reason}");
            for (field, word) in [
                ("base_lo", bad[1]),
                ("base_hi", bad[2]),
                ("control", bad[3]),
            ] {
                assert!(
                    reason.contains(&format!("{field}={word:#010x}")),
                    "{reason}"
                );
            }
            assert_eq!(labels(&c), [(LABEL, 1, 4, 0)]);
            assert_failed(&c, 5);
        }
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
        packet(op::DMA_DATA, &[0, 0, 0, 0, 0, 1 << 31]),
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
fn terminal_ordinary_nop_exhausts_only_the_submitted_extent() {
    for (count, have) in [(0, 0), (1, 0), (7, 0), (7, 5), (0x3ffe, 5)] {
        let mut words = write(LABEL, 0x500, &[1]);
        words.push(pkt3(op::NOP, count, false));
        // Even valid commands in the partial NOP body must never execute.
        words.extend(write(LABEL, 0x500, &[99]).into_iter().take(have));
        let (mut runtime, mut pages, submit) = setup(&words);
        let mut sink = Capture::default();
        let sum = runtime
            .submit(&submit, &mut pages, &mut Time(0), &mut sink)
            .unwrap();
        // The mapping ends at the IB boundary, so fetching a missing body fails.
        assert_eq!(sum.nops, 1);
        assert_eq!(labels(&sink), [(LABEL, 1, 4, 0)]);
        assert_eq!(read(&runtime, &pages, 1, LABEL, 4), 1u32.to_le_bytes());
        assert_eq!(sink.logs.last().unwrap().action, "nop_ib_end");
        assert!(matches!(
            sink.events.as_slice(),
            [
                Event::Label { int_sel: 0, .. },
                Event::SubmitComplete { .. }
            ]
        ));
        assert_eq!(submit.ibs[0].dwords as usize, words.len());
    }
}

#[test]
fn truncated_non_nop_and_invalid_nop_headers_still_reject() {
    for header in [
        pkt3(op::WRITE_DATA, 3, false),
        pkt3(op::EVENT_WRITE_EOP, 4, false),
        pkt3(op::SET_CONTEXT_REG, 1, false),
        opgpu_pm4::header::pkt0(0x1000, 0), // Opcode-shaped bits in Type-0.
        pkt3(op::NOP, 0, true),
        pkt3(op::NOP, 0, false) | 4,
        pkt3(op::NOP, 0, false) | 8,
    ] {
        let (mut runtime, mut pages, submit) = setup(&[header]);
        let mut sink = Capture::default();
        assert!(matches!(
            runtime.submit(&submit, &mut pages, &mut Time(0), &mut sink),
            Err(Fault::BadPacket { va: IB, .. })
        ));
        assert_failed(&sink, 5);
        assert!(labels(&sink).is_empty());
    }
}

#[test]
fn nop_truncated_root_then_independent_root_executes_eop_interrupt() {
    for count in [0, 7, 0x3ffe] {
        let mut words = vec![pkt3(op::NOP, count, false)];
        words.extend(eop(LABEL, 2, 2, 0x1234_5678_abcd_ef01, false));
        let (mut runtime, mut pages, mut submit) = setup(&words);
        submit.ibs[0].dwords = 1;
        submit.ibs.push(Ib {
            va: IB + 4,
            dwords: 6,
            kind: 0,
        });
        let mut sink = Capture::default();
        runtime
            .submit(&submit, &mut pages, &mut Time(0), &mut sink)
            .unwrap();
        assert_eq!(labels(&sink), [(LABEL, 0x1234_5678_abcd_ef01, 8, 2)]);
        assert_eq!(
            read(&runtime, &pages, 1, LABEL, 8),
            0x1234_5678_abcd_ef01u64.to_le_bytes()
        );
        assert!(matches!(
            sink.events.as_slice(),
            [
                Event::Label { int_sel: 2, .. },
                Event::SubmitComplete { .. }
            ]
        ));
        assert_eq!(
            sink.logs.iter().map(|l| l.ib_index).collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(submit.ibs[0].dwords, 1);
    }
}

#[test]
fn live_work_budget_is_independent_of_event_capacity() {
    // One authored NOP consumes more command work than the event ring has
    // slots, yet emits no event. Only its following EOP and completion do.
    let mut words = vec![pkt3(op::NOP, 0x3ffe, false)];
    words.resize(16384, 0);
    words.extend(eop(LABEL, 2, 2, 42, false));
    assert!(words.len() > opgpu_runtime::vhost::MAX_EVENTS);
    for old_limit in [true, false] {
        let (mut runtime, mut pages, mut submit) = setup(&[pkt3(op::NOP, 0, false), 0]);
        runtime.device.mappings.unmap(1, IB, 8).unwrap();
        let mut commands = map(IB, words.len() as u64 * 4, GPU_READ, 0);
        commands.backing = 10;
        runtime.device.mappings.map(1, commands).unwrap();
        pages.insert(10, 0, to_bytes(&words)).unwrap();
        submit.ibs[0].dwords = words.len() as u32;
        runtime.limits = opgpu_runtime::vhost::Session::new(Time(0)).runtime.limits;
        assert_eq!(runtime.limits.max_dwords, 1 << 22);
        if old_limit {
            runtime.limits.max_dwords = opgpu_runtime::vhost::MAX_EVENTS as u64 - 1;
        }
        let mut out = Capture::default();
        let result = runtime.submit(&submit, &mut pages, &mut Time(1000), &mut out);
        if old_limit {
            assert!(
                matches!(result, Err(Fault::BadPacket { ref reason, .. }) if reason.contains("IB dword budget exhausted"))
            );
            assert_failed(&out, 5);
            assert!(labels(&out).is_empty());
        } else {
            let summary = result.unwrap();
            assert_eq!(summary.nops, 1);
            assert_eq!(summary.labels, 1);
            assert_eq!(out.events.len(), 2);
            assert_eq!(labels(&out), [(LABEL, 42, 8, 2)]);
            assert!(matches!(
                out.events.last(),
                Some(Event::SubmitComplete { .. })
            ));
        }
    }
}

#[test]
fn completed_predecessors_survive_a_damaged_successor_and_context_recovers() {
    let words = eop(LABEL, 2, 2, 42, false);
    let (mut runtime, mut pages, mut submit) = setup(&words);
    let mut out = Capture::default();
    for id in [1, 2] {
        submit.submit_id = id;
        runtime
            .submit(&submit, &mut pages, &mut Time(1000), &mut out)
            .unwrap();
        assert!(
            matches!(out.events.last(), Some(Event::SubmitComplete { submit_id, .. }) if *submit_id == id)
        );
    }
    let before = out.events.len();
    pages.write(9, 0x100, &0x40000000u32.to_le_bytes()).unwrap();
    submit.submit_id = 3;
    assert!(runtime
        .submit(&submit, &mut pages, &mut Time(1000), &mut out)
        .is_err());
    assert!(matches!(
        out.events[before..],
        [Event::Error { submit_id: 3, .. }]
    ));
    assert_eq!(read(&runtime, &pages, 1, LABEL, 8), 42u64.to_le_bytes());
    assert_eq!(
        out.events
            .iter()
            .filter(|e| matches!(e, Event::SubmitComplete { .. }))
            .count(),
        2
    );
    pages.write(9, 0x100, &to_bytes(&words)).unwrap();
    submit.submit_id = 4;
    runtime
        .submit(&submit, &mut pages, &mut Time(1000), &mut out)
        .unwrap();
    assert!(matches!(
        out.events.last(),
        Some(Event::SubmitComplete { submit_id: 4, .. })
    ));
}

#[test]
fn truncated_nop_in_nested_ib_returns_to_the_parent() {
    let mut words = jump(IB + 40, 1, false, false);
    words.extend(eop(LABEL, 2, 2, 42, false));
    words.push(pkt3(op::NOP, 4, false));
    let (mut runtime, mut pages, mut submit) = setup(&words);
    submit.ibs[0].dwords = 10;
    let mut sink = Capture::default();
    runtime
        .submit(&submit, &mut pages, &mut Time(0), &mut sink)
        .unwrap();
    assert_eq!(labels(&sink), [(LABEL, 42, 8, 2)]);
    assert_eq!(
        sink.logs.iter().map(|l| l.depth).collect::<Vec<_>>(),
        [0, 1, 0]
    );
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
            // No compute queue can produce the value: its own fault class.
            let fault = result.unwrap_err();
            assert!(
                matches!(
                    fault,
                    Fault::UnsatisfiedWait {
                        address: LABEL,
                        reference: 2,
                        last: Some(1),
                        ..
                    }
                ),
                "{fault:?}"
            );
            let reason = fault.to_string();
            assert!(reason.contains("no compute queue is mapped"), "{reason}");
            assert!(reason.contains(&format!("address={LABEL:#x}")));
            assert!(reason.contains("last=0x00000001"));
            assert!(reason.contains("reference=0x00000002 mask=0xffffffff function=Equal"));
            assert!(!reason.contains("skipped shader"));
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
    r.device
        .mappings
        .map(2, map(IB, 24, GPU_READ, 0x100))
        .unwrap();
    r.device
        .mappings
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
    fn write_release(&mut self, spans: &[(u32, u64, usize)], data: &[u8]) -> Result<(), String> {
        let mut p = self.0.borrow_mut();
        p.0.write_release(spans, data)?;
        p.1.push("release");
        Ok(())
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
            assert_eq!(p.1.last(), Some(&"release"));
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
        vec!["release", "label", "release", "label", "complete"]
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
            3 => {
                s.ibs.clear();
                s.flip_token = 1;
            }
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
    r.device
        .mappings
        .map(1, map(LABEL, 15, GPU_READ | GPU_WRITE, offset))
        .unwrap();
    r.device
        .mappings
        .attr(1, LABEL + 4, 4, GPU_READ | GPU_WRITE)
        .unwrap();
    r.device
        .mappings
        .write(&mut p, 1, LABEL, &12345678u64.to_le_bytes())
        .unwrap();
    assert_eq!(read(&r, &p, 1, LABEL, 8), 12345678u64.to_le_bytes());
    r.device.mappings.unmap(1, LABEL + 8, 4).unwrap();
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
            if self.stage == 2 {
                Err("injected publication failure".into())
            } else {
                Ok(())
            }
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
            assert_eq!(read(&r, &b.pages, 1, LABEL, 8), [0xa5; 8]);
        }
    }
}

#[test]
fn bad_ib_controls_permissions_and_unaligned_labels_fault() {
    let mut cases = Vec::new();
    for bit in [1, 1 << 21, 3 << 28, 1 << 30, 1 << 31] {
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
    r.device.mappings.attr(1, IB, 24, GPU_WRITE).unwrap();
    let mut c = Capture::default();
    assert!(r.submit(&s, &mut p, &mut Time(0), &mut c).is_err());
    assert_failed(&c, 4);
}

#[test]
fn fault_evidence_keeps_consumed_bytes_and_exact_fragment_layout() {
    #[derive(Default)]
    struct Evidence {
        events: Vec<Event>,
        faults: Vec<opgpu_runtime::executor::IbFault>,
    }
    impl Sink for Evidence {
        fn event(&mut self, event: Event) {
            self.events.push(event);
        }
        fn log(&mut self, _: Log) {}
        fn observe_ib_faults(&self) -> bool {
            true
        }
        fn ib_fault(&mut self, fault: opgpu_runtime::executor::IbFault) {
            self.faults.push(fault);
        }
    }
    // A packet body crosses a 16-KiB boundary between unrelated backing
    // fragments. The first valid packet must parse exactly; the final packet
    // really is truncated and must remain an ERROR without a completion.
    let words = [
        pkt3(op::NOP, 0, false),
        42,
        pkt3(op::SET_CONTEXT_REG, 2, false),
        0,
        0,
    ];
    let data = to_bytes(&words);
    let va = 0x8_003ffc;
    let mut r = Runtime::default();
    r.create(1).unwrap();
    let mut p = PageImages::default();
    p.insert(9, 0x100, data[..4].to_vec()).unwrap();
    p.insert(9, 0x900, data[4..].to_vec()).unwrap();
    r.device
        .mappings
        .map(1, map(va, 4, GPU_READ, 0x100))
        .unwrap();
    r.device
        .mappings
        .map(1, map(va + 4, (data.len() - 4) as u64, GPU_READ, 0x900))
        .unwrap();
    let submit = Submit {
        ctx: 1,
        queue: 0,
        submit_id: 88,
        flip_token: 0,
        flags: 0,
        ibs: vec![Ib {
            va,
            dwords: words.len() as u32,
            kind: 0,
        }],
    };
    let mut sink = Evidence::default();
    let error = r
        .submit(&submit, &mut p, &mut Time(0), &mut sink)
        .unwrap_err();
    assert!(
        matches!(error, Fault::BadPacket { ref reason, .. } if reason.contains("need: 3, have: 2"))
    );
    assert_eq!(sink.faults.len(), 1);
    let fault = &sink.faults[0];
    assert_eq!(fault.packet_offset, 8);
    assert_eq!(fault.consumed, data);
    assert_eq!(fault.reread.as_ref().unwrap(), &data);
    assert_eq!(fault.segments, [(9, 0x100, 4), (9, 0x900, 16)]);
    assert_eq!(r.last_summary.nops, 1);
    assert!(matches!(sink.events.as_slice(), [Event::Error { .. }]));
}

struct Recycling {
    pages: PageImages,
    replacement: Vec<u8>,
    reads: RefCell<Vec<(u32, u64, usize)>>,
    segments: Vec<(u32, u64, usize)>,
    recycled: bool,
    acquired_before_release: bool,
}
impl Backing for Recycling {
    fn check(&self, id: u32, off: u64, n: usize, write: bool) -> Result<(), String> {
        self.pages.check(id, off, n, write)
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        self.reads.borrow_mut().push((id, off, out.len()));
        self.pages.read(id, off, out)
    }
    fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
        self.pages.write(id, off, data)?;
        if !self.recycled && off == 0x5000 {
            self.acquired_before_release = self
                .segments
                .iter()
                .all(|segment| self.reads.borrow().contains(segment));
            // Guest CPU recycling triggered by the visible release label:
            // bypass the GPU write path, exactly as shared guest RAM does.
            let mut at = 0;
            for &(id, off, len) in &self.segments {
                self.pages.write(id, off, &self.replacement[at..at + len])?;
                at += len;
            }
            self.recycled = true;
        }
        Ok(())
    }
}

#[test]
fn root_commands_are_owned_before_labels_release_the_guest_producer() {
    let later = 0x8_000900;
    let mut words = vec![PKT2_NOP_PAD; 1314];
    // A packet crosses the same 1,792/3,464-byte split as the captured fault.
    words[446..450].copy_from_slice(&packet(op::NOP, &[1, 2, 3]));
    words[10..16].copy_from_slice(&eop(later + 32, 4, 0, 0, false));
    words[1308..].copy_from_slice(&eop(LABEL + 8, 2, 2, 0xaa, false));
    let original = to_bytes(&words);
    let mut replacement = original.clone();
    replacement[5232..].copy_from_slice(&to_bytes(&[PKT2_NOP_PAD; 6]));
    replacement[5244..5248].copy_from_slice(&pkt3(op::SET_CONTEXT_REG, 2, false).to_le_bytes());
    let (mut r, mut pages, mut submit) = setup(&eop(LABEL, 1, 0, 1, false));
    pages.insert(9, 0x10000, original[..1792].to_vec()).unwrap();
    pages.insert(9, 0xe700, original[1792..].to_vec()).unwrap();
    r.device
        .mappings
        .map(1, map(later, 1792, GPU_READ | GPU_WRITE, 0x10000))
        .unwrap();
    r.device
        .mappings
        .map(1, map(later + 1792, 3464, GPU_READ | GPU_WRITE, 0xe700))
        .unwrap();
    submit.ibs.push(Ib {
        va: later,
        dwords: 1314,
        kind: 0,
    });
    let mut backing = Recycling {
        pages,
        replacement,
        segments: vec![(9, 0x10000, 1792), (9, 0xe700, 3464)],
        reads: RefCell::new(Vec::new()),
        recycled: false,
        acquired_before_release: false,
    };
    let mut out = Capture::default();
    let summary = r
        .submit(&submit, &mut backing, &mut Time(1000), &mut out)
        .unwrap();
    assert!(backing.recycled && backing.acquired_before_release);
    assert_eq!(summary.labels, 3);
    assert_eq!(
        labels(&out).iter().map(|l| l.0).collect::<Vec<_>>(),
        [LABEL, later + 32, LABEL + 8]
    );
    assert_eq!(labels(&out).last().unwrap().1, 0xaa);
    assert!(matches!(
        out.events.last(),
        Some(Event::SubmitComplete { .. })
    ));
    let current = read(&r, &backing, 1, later, original.len());
    assert_ne!(current, original);
    assert!(opgpu_pm4::Walker::new(&current, later).any(|i| i.is_terminal()));
}

#[test]
fn ordered_gpu_writes_patch_future_root_commands_through_physical_aliases() {
    let later = IB + 0x1000;
    let alias = later + 0x1000;
    let first = write(alias + 16, 0x500, &[0xaa, 0xbb]);
    let second = write(LABEL, 0x500, &[1, 2]);
    let (mut r, mut pages, mut submit) = setup(&first);
    let bytes = to_bytes(&second);
    pages.insert(9, 0x10000, bytes[..20].to_vec()).unwrap();
    pages.insert(9, 0xe700, bytes[20..].to_vec()).unwrap();
    for va in [later, alias] {
        r.device
            .mappings
            .map(1, map(va, 20, GPU_READ | GPU_WRITE, 0x10000))
            .unwrap();
        r.device
            .mappings
            .map(1, map(va + 20, 4, GPU_READ | GPU_WRITE, 0xe700))
            .unwrap();
    }
    submit.ibs.push(Ib {
        va: later,
        dwords: second.len() as u32,
        kind: 0,
    });
    let mut out = Capture::default();
    r.submit(&submit, &mut pages, &mut Time(0), &mut out)
        .unwrap();
    assert_eq!(
        labels(&out).iter().map(|l| (l.0, l.1)).collect::<Vec<_>>(),
        [
            (alias + 16, 0xaa),
            (alias + 20, 0xbb),
            (LABEL, 0xaa),
            (LABEL + 4, 0xbb)
        ]
    );
}

#[test]
fn root_acquisition_faults_keep_the_ordered_completed_prefix() {
    for budget in [false, true] {
        let (mut r, mut pages, mut submit) = setup(&write(LABEL, 0x500, &[7]));
        if budget {
            r.limits.max_dwords = 5;
        }
        submit.ibs.push(Ib {
            va: IB + 0x10000,
            dwords: 1,
            kind: 0,
        });
        let mut out = Capture::default();
        let error = r
            .submit(&submit, &mut pages, &mut Time(0), &mut out)
            .unwrap_err();
        assert_eq!(error.code(), if budget { 5 } else { 4 });
        assert_eq!(labels(&out), [(LABEL, 7, 4, 0)]);
        assert!(matches!(out.events.last(), Some(Event::Error { .. })));
        assert!(!out
            .events
            .iter()
            .any(|e| matches!(e, Event::SubmitComplete { .. })));
    }
}

#[test]
fn label_budget_precedes_stores_and_preserves_the_completed_prefix() {
    let mut words = write(LABEL, 0x500, &[1, 2]);
    words.extend(eop(LABEL + 8, 2, 2, 99, false));
    for limit in [0, 1, 2, 3] {
        let (mut runtime, mut pages, submit) = setup(&words);
        runtime.limits.max_labels = limit;
        let mut sink = Capture::default();
        let result = runtime.submit(&submit, &mut pages, &mut Time(0), &mut sink);
        assert_eq!(labels(&sink).len() as u64, limit);
        for word in 0..2 {
            let expected = if word < limit {
                (word as u32 + 1).to_le_bytes()
            } else {
                [0xa5; 4]
            };
            assert_eq!(read(&runtime, &pages, 1, LABEL + word * 4, 4), expected);
        }
        if limit < 3 {
            assert!(
                matches!(result, Err(Fault::BadPacket { ref reason, .. }) if reason == "LABEL event budget exhausted")
            );
            assert_failed(&sink, 5);
            assert_eq!(read(&runtime, &pages, 1, LABEL + 8, 8), [0xa5; 8]);
            assert!(!sink
                .events
                .iter()
                .any(|e| matches!(e, Event::Label { int_sel: 2, .. })));
        } else {
            assert!(result.is_ok());
            assert_eq!(labels(&sink).last(), Some(&(LABEL + 8, 99, 8, 2)));
            assert!(matches!(
                sink.events.last(),
                Some(Event::SubmitComplete { .. })
            ));
        }
    }
}

#[test]
#[ignore = "requires OPGPU_IB_FAULT_DIR; actual captured recycling regression, no GPU"]
fn private_fault_copies_reproduce_recycling_without_segment_reordering() {
    use opgpu_pm4::{packet::Op, Item, Walker};
    let Some(directory) = private_capture::historical("OPGPU_IB_FAULT_DIR") else {
        return;
    };
    let manifest = std::fs::read_to_string(directory.join("ib-faults.jsonl")).unwrap();
    let first = manifest.lines().next().unwrap();
    let number = |key: &str| {
        first
            .split(&format!("\"{key}\":"))
            .nth(1)
            .unwrap()
            .trim_start()
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    let va = number("va");
    let count = number("dwords") as usize;
    let admission = std::fs::read(directory.join("fault-00-admission.bin")).unwrap();
    let consumed = std::fs::read(directory.join("fault-00-consumed.bin")).unwrap();
    let reread = std::fs::read(directory.join("fault-00-reread.bin")).unwrap();
    assert_eq!(admission.len(), count * 4);
    assert_eq!(consumed.len(), admission.len());
    assert_eq!(reread.len(), admission.len());
    assert!(!Walker::new(&admission, va).any(|i| i.is_terminal()));
    assert!(Walker::new(&consumed, va).any(|i| i.is_terminal()));
    // The fault-time delta must be explained by the runtime's own executed
    // timestamp EOP, rather than treating a different hash as a CPU write.
    let timestamp_ranges: Vec<_> = Walker::new(&consumed, va)
        .filter_map(|i| match i {
            Item::Type3 {
                op: Op::EndOfPipe(e),
                ..
            } if e.data_sel() == 4 => Some(e.addr..e.addr + 8),
            _ => None,
        })
        .collect();
    let changes: Vec<_> = consumed
        .iter()
        .zip(&reread)
        .enumerate()
        .filter_map(|(i, (a, b))| (a != b).then_some(va + i as u64))
        .collect();
    assert!(!changes.is_empty());
    assert!(changes
        .iter()
        .all(|at| timestamp_ranges.iter().any(|range| range.contains(at))));
    let values: Vec<u64> = first
        .split("\"segments\":")
        .nth(1)
        .unwrap()
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!(values.len() % 3, 0);
    let segments: Vec<_> = values
        .as_chunks::<3>()
        .0
        .iter()
        .map(|v| (v[0] as u32, v[1], v[2] as usize))
        .collect();
    assert_eq!(segments.iter().map(|s| s.2).sum::<usize>(), admission.len());
    let (mut runtime, mut pages, mut submit) = setup(&eop(LABEL, 1, 0, 1, false));
    let mut at = 0;
    for &(id, off, len) in &segments {
        pages
            .insert(id, off, admission[at..at + len].to_vec())
            .unwrap();
        runtime
            .device
            .mappings
            .map(
                1,
                Map {
                    va: va + at as u64,
                    size: len as u64,
                    attr: GPU_READ | GPU_WRITE,
                    backing: id,
                    backing_offset: off,
                },
            )
            .unwrap();
        at += len;
    }
    submit.ibs.push(Ib {
        va,
        dwords: count as u32,
        kind: 0,
    });
    let mut backing = Recycling {
        pages,
        replacement: consumed,
        segments,
        reads: RefCell::new(Vec::new()),
        recycled: false,
        acquired_before_release: false,
    };
    let mut out = Capture::default();
    let summary = runtime
        .submit(&submit, &mut backing, &mut Time(1000), &mut out)
        .unwrap();
    assert!(backing.acquired_before_release && backing.recycled);
    assert!(summary.skipped_draws > 0);
    assert!(matches!(
        out.events.last(),
        Some(Event::SubmitComplete { .. })
    ));
    // Admitting the already recycled bytes must still produce the original
    // fault, rather than being padded, retried or reported as completed.
    // Reset them first: the successful old stream's final timestamp also wrote
    // into this shared command allocation, after the synthetic CPU recycle.
    let mut at = 0;
    for &(id, off, len) in &backing.segments {
        backing
            .pages
            .write(id, off, &backing.replacement[at..at + len])
            .unwrap();
        at += len;
    }
    let mut bad_output = Capture::default();
    let bad = runtime
        .submit(&submit, &mut backing, &mut Time(1000), &mut bad_output)
        .unwrap_err();
    assert!(matches!(bad,Fault::BadPacket {va:at,..} if at==va+number("packet_offset")));
    assert!(!bad_output
        .events
        .iter()
        .any(|e| matches!(e, Event::SubmitComplete { .. })));
    eprintln!("private root recycling: admission_bytes={} timestamp_changed_bytes={} completed_labels={} skipped_draws={}",admission.len(),changes.len(),summary.labels,summary.skipped_draws);
}

#[test]
#[ignore = "requires OPGPU_SETUP_FAULT_DIR; submit-657 timestamp-overwrite evidence, hashes only, no GPU"]
fn private_setup_fault_is_an_overwritten_header_not_a_register_window() {
    use opgpu_pm4::{packet::Op, Item, Walker};
    let Some(directory) = private_capture::historical("OPGPU_SETUP_FAULT_DIR") else {
        return;
    };
    let admission = std::fs::read(directory.join("fault-00-admission.bin")).unwrap();
    let consumed = std::fs::read(directory.join("fault-00-consumed.bin")).unwrap();
    let reread = std::fs::read(directory.join("fault-00-reread.bin")).unwrap();
    let hash = |bytes: &[u8]| {
        bytes.iter().fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
        })
    };
    assert_eq!(admission.len(), 670 * 4);
    assert_eq!(hash(&admission), 0xdd8ef19553e2ada5);
    assert_eq!(consumed, admission);
    assert_eq!(hash(&reread), 0x61da6b953846fc1e);
    let va = 0x10_0000_0500;
    let items: Vec<_> = Walker::new(&admission, va).collect();
    assert!(items
        .iter()
        .any(|i| matches!(i, Item::Type0 { va: at, header, values }
        if *at == va + 2164 && header.type0_base() == 1 && values.len() == 1)));
    assert!(items.iter().any(
        |i| matches!(i, Item::Type3 { va: at, op: Op::Nop { .. }, header }
        if *at == va + 2156 && header.count() == 0)
    ));
    assert!(items.iter().any(Item::is_terminal));
    // The eight-byte replacement straddles a NOP's one-word payload and
    // the next header. Its magnitude is consistent with the synthetic clock.
    let stamp = u64::from_le_bytes(admission[2160..2168].try_into().unwrap());
    assert_eq!(stamp >> 32, 1);
    assert!((183..184).contains(&(stamp / clock::HZ as u64)));
    // Parse-only counterfactual: restore the standard header seen at this
    // position in the earlier dependency capture. Never retry execution this way.
    let mut counterfactual = admission.clone();
    counterfactual[2164..2168].copy_from_slice(&pkt3(op::SET_SH_REG, 4, false).to_le_bytes());
    let mut regs = opgpu_pm4::ShadowRegs::with_ps4_clear_state();
    for item in Walker::new(&counterfactual, va) {
        assert!(!item.is_terminal());
        regs.apply(&item).unwrap();
    }
    // The fault-time reread differs only in the self-timestamp already
    // executed by this root. It is not another unexplained storage rewrite.
    let delta: Vec<_> = consumed
        .iter()
        .zip(&reread)
        .enumerate()
        .filter_map(|(i, (a, b))| (a != b).then_some(i))
        .collect();
    assert!(!delta.is_empty());
    assert!(delta.iter().all(|i| (32..40).contains(i)));
    let mut runtime = Runtime::default();
    runtime.create(1).unwrap();
    runtime
        .device
        .mappings
        .map(
            1,
            Map {
                va,
                size: admission.len() as u64,
                attr: GPU_READ | GPU_WRITE,
                backing: 9,
                backing_offset: 0,
            },
        )
        .unwrap();
    let mut pages = PageImages::default();
    pages.insert(9, 0, admission).unwrap();
    let mut output = Capture::default();
    let error = runtime
        .submit(
            &Submit {
                ctx: 1,
                queue: 0,
                submit_id: 657,
                flip_token: 0,
                flags: 0,
                ibs: vec![Ib {
                    va,
                    dwords: 670,
                    kind: 0,
                }],
            },
            &mut pages,
            &mut Time(0),
            &mut output,
        )
        .unwrap_err();
    assert!(matches!(error, Fault::BadPacket { va: at, ref reason }
        if at == va + 2164 && reason.contains("dword 0x1")));
    assert_eq!(labels(&output).len(), 1);
    assert!(!output
        .events
        .iter()
        .any(|e| matches!(e, Event::SubmitComplete { .. })));
    exercise_completion_recycle(counterfactual.clone(), 2160, true);
    exercise_completion_recycle(counterfactual, 2160, false);
    eprintln!("setup fault admission/consumed fnv1a64={:016x}, offset=2164; one header correction suffices for parse only", hash(&consumed));
}

#[test]
#[ignore = "requires OPGPU_SETUP_PROVENANCE_DIR; captured prior-submit timestamp origin and root-size change, hashes only, no GPU"]
fn private_setup_provenance_names_the_previous_short_ib_timestamp() {
    let Some(dir) = private_capture::historical("OPGPU_SETUP_PROVENANCE_DIR") else {
        return;
    };
    let number = |line: &str, key: &str| -> u64 {
        line.split(&format!("\"{key}\":"))
            .nth(1)
            .unwrap()
            .trim_start()
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    let bytes = std::fs::read(dir.join("fault-00-admission.bin")).unwrap();
    let consumed = std::fs::read(dir.join("fault-00-consumed.bin")).unwrap();
    assert_eq!(bytes, consumed);
    let hash = bytes.iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    });
    assert_eq!(hash, 0x57ea2c609f0f5161);
    let fault = std::fs::read_to_string(dir.join("ib-faults.jsonl")).unwrap();
    let fault = fault.lines().next().unwrap();
    assert_eq!(number(fault, "submit_id"), 498);
    let va = number(fault, "va");
    assert_eq!(number(fault, "dwords"), 670);
    assert_eq!(number(fault, "packet_offset"), 2164);
    let provenance = std::fs::read_to_string(dir.join("ib-write-provenance.jsonl")).unwrap();
    let origin = provenance
        .lines()
        .find(|line| {
            number(line, "ib_offset") == 2160 && line.contains("\"matches_admission\":true")
        })
        .unwrap();
    assert_eq!(number(origin, "writer_submit"), 497);
    assert_eq!(number(origin, "writer_ctx"), number(fault, "ctx"));
    assert_eq!(number(origin, "destination"), va + 2160);
    assert_eq!(number(origin, "packet_va"), va + 2168);
    assert_eq!(number(origin, "width"), 8);
    assert_eq!(
        number(origin, "value"),
        u64::from_le_bytes(bytes[2160..2168].try_into().unwrap())
    );
    let catalogue = std::fs::read_to_string(dir.join("captures.jsonl")).unwrap();
    assert!(catalogue
        .lines()
        .any(|line| number(line, "submit_id") == 497
            && number(line, "address") == va
            && number(line, "size") == 2192));
    assert!(catalogue
        .lines()
        .any(|line| number(line, "submit_id") == 498
            && number(line, "address") == va
            && number(line, "size") == bytes.len() as u64));
    let mut next = bytes.clone();
    // Test-only reconstruction of the public SET_SH_REG header proved above.
    // Production still rejects the captured, already-corrupted stream.
    next[2164..2168].copy_from_slice(&pkt3(op::SET_SH_REG, 4, false).to_le_bytes());
    exercise_completion_recycle(next.clone(), 2160, true);
    exercise_completion_recycle(next, 2160, false);
    eprintln!("private setup origin: prior submit=497, 2192-byte IB, timestamp at byte 2160; next submit=498, 2680-byte IB, header fault at 2164; fnv1a64={hash:016x}");
}

// The next IB header begins in the high dword of the old IB's timestamp.
// A producer polling the low dword is allowed to reuse it immediately. The
// negative control deterministically models the former byte-wise RAM store.
fn exercise_completion_recycle(mut next: Vec<u8>, offset: usize, broken: bool) {
    struct Publisher {
        pages: PageImages,
        next: Vec<u8>,
        offset: u64,
        broken: bool,
        published: bool,
    }
    impl Backing for Publisher {
        fn check(&self, id: u32, off: u64, n: usize, w: bool) -> Result<(), String> {
            self.pages.check(id, off, n, w)
        }
        fn read(&self, id: u32, off: u64, b: &mut [u8]) -> Result<(), String> {
            self.pages.read(id, off, b)
        }
        fn write(&mut self, id: u32, off: u64, b: &[u8]) -> Result<(), String> {
            self.pages.write(id, off, b)
        }
        fn write_release(&mut self, spans: &[(u32, u64, usize)], b: &[u8]) -> Result<(), String> {
            assert_eq!(spans, [(9, self.offset, 8)]);
            let prefix = if self.broken { 4 } else { 8 };
            self.pages.write(9, self.offset, &b[..prefix])?;
            // The CPU sees completion and builds its longer generation.
            self.pages.write(9, 0x10000, &self.next)?;
            if self.broken {
                self.pages.write(9, self.offset + 4, &b[4..])?;
            }
            self.published = true;
            Ok(())
        }
    }
    assert!(offset.is_multiple_of(8));
    next[offset + 4..offset + 8].copy_from_slice(&pkt3(op::SET_SH_REG, 4, false).to_le_bytes());
    let expected = next.clone();
    let mut old = vec![PKT2_NOP_PAD; offset / 4 + 2];
    old.extend(eop(IB + offset as u64, 4, 2, 0, false));
    let mut runtime = Runtime::default();
    runtime.create(1).unwrap();
    runtime
        .device
        .mappings
        .map(1, map(IB, next.len() as u64, GPU_READ | GPU_WRITE, 0x10000))
        .unwrap();
    let mut pages = PageImages::default();
    let mut initial = vec![0; next.len()];
    initial[..old.len() * 4].copy_from_slice(&to_bytes(&old));
    pages.insert(9, 0x10000, initial).unwrap();
    let mut backing = Publisher {
        pages,
        next,
        offset: 0x10000 + offset as u64,
        broken,
        published: false,
    };
    let mut output = Capture::default();
    // A timestamp with nonzero high bits reproduces the low-register Type0.
    let ns = (2u128 << 32) * 1_000_000_000 / clock::HZ + 1;
    runtime
        .submit(
            &Submit {
                ctx: 1,
                queue: 0,
                submit_id: 1,
                flip_token: 0,
                flags: 0,
                ibs: vec![Ib {
                    va: IB,
                    dwords: old.len() as u32,
                    kind: 0,
                }],
            },
            &mut backing,
            &mut Time(ns),
            &mut output,
        )
        .unwrap();
    assert!(backing.published);
    assert!(matches!(
        output.events.last(),
        Some(Event::SubmitComplete { .. })
    ));
    let got = read(&runtime, &backing.pages, 1, IB, expected.len());
    if broken {
        assert_ne!(
            &got[offset + 4..offset + 8],
            &expected[offset + 4..offset + 8]
        );
    } else {
        assert_eq!(
            got, expected,
            "old timestamp wrote after producer observed completion"
        );
        let mut regs = opgpu_pm4::ShadowRegs::with_ps4_clear_state();
        for item in opgpu_pm4::Walker::new(&got, IB) {
            assert!(!item.is_terminal());
            regs.apply(&item).unwrap();
        }
    }
}

#[test]
fn completion_scalar_precedes_immediate_command_storage_reuse() {
    let mut next = vec![PKT2_NOP_PAD; 670];
    next[541..547].copy_from_slice(&[pkt3(op::SET_SH_REG, 4, false), 0x14, 0, 0, 0, 0]);
    for broken in [true, false] {
        exercise_completion_recycle(to_bytes(&next), 2160, broken);
    }
}

#[test]
#[ignore = "requires OPGPU_SETUP_R4_DIR; admission/consumed/reread generation evidence, bounded NOP exhaustion and recovery; no GPU"]
fn private_setup_r4_truncated_nop_precedes_execution_and_context_recovers() {
    use opgpu_pm4::{header::PKT3_NOP_PAD, Item, Walker};
    let Some(directory) = private_capture::historical("OPGPU_SETUP_R4_DIR") else {
        return;
    };
    for n in 0..2 {
        let a = std::fs::read(directory.join(format!("fault-{n:02}-admission.bin"))).unwrap();
        let c = std::fs::read(directory.join(format!("fault-{n:02}-consumed.bin"))).unwrap();
        let now = std::fs::read(directory.join(format!("fault-{n:02}-reread.bin"))).unwrap();
        assert_eq!(a.len(), 670 * 4);
        assert_eq!(a.len(), c.len());
        assert_eq!(a.len(), now.len());
        // The final command bytes are stable across all three phases. A changed
        // whole-buffer hash alone cannot establish CPU recycling at this tail.
        assert_eq!(&a[2600..], &c[2600..]);
        assert_eq!(&a[2600..], &now[2600..]);
        assert!(
            matches!(Walker::new(&a, IB).last(), Some(Item::Truncated { va, need: 1, have: 0, .. }) if va == IB + 2676)
        );
        for bytes in [&a, &c] {
            let words: Vec<_> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| u32::from_le_bytes(*b))
                .collect();
            let (mut runtime, mut pages, mut submit) = setup(&words);
            let va = 0x1000100900;
            runtime
                .device
                .mappings
                .map(1, map(va, bytes.len() as u64, GPU_READ | GPU_WRITE, 0x100))
                .unwrap();
            submit.ibs[0].va = va;
            let mut out = Capture::default();
            runtime
                .submit(&submit, &mut pages, &mut Time(1000), &mut out)
                .unwrap();
            assert!(matches!(
                out.events.last(),
                Some(Event::SubmitComplete { .. })
            ));
            assert_eq!(out.logs.last().unwrap().action, "nop_ib_end");
            assert!(!out
                .events
                .iter()
                .any(|e| matches!(e, Event::Label { int_sel: 2, .. })));
            assert_eq!(submit.ibs[0].dwords, 670);
            pages.write(9, 0x100, &to_bytes(&[PKT3_NOP_PAD])).unwrap();
            submit.ibs[0].dwords = 1;
            submit.submit_id += 1;
            runtime
                .submit(&submit, &mut pages, &mut Time(1000), &mut out)
                .unwrap();
            assert!(matches!(
                out.events.last(),
                Some(Event::SubmitComplete { .. })
            ));
        }
    }
}

#[test]
#[ignore = "requires OPGPU_SETUP_R5_DIR; compare complete previous admissions with the malformed replacement tail; no GPU"]
fn private_setup_r5_generations_reject_replaced_truncated_tail() {
    use opgpu_pm4::{Item, Walker};
    let Some(directory) = private_capture::historical("OPGPU_SETUP_R5_DIR") else {
        return;
    };
    let va = 0x1000100900;
    let mut same_length_predecessors = 0;
    for generation in 0..8 {
        let bytes =
            std::fs::read(directory.join(format!("fault-00-generation-{generation:03}.bin")))
                .unwrap();
        let items: Vec<_> = Walker::new(&bytes, va).collect();
        assert!(!items.iter().any(Item::is_terminal));
        if bytes.len() == 670 * 4 {
            same_length_predecessors += 1;
            assert!(matches!(
                items.last(),
                Some(Item::Type3 {
                    op: opgpu_pm4::packet::Op::EndOfPipe(_),
                    ..
                })
            ));
        }
    }
    assert!(same_length_predecessors > 0);
    let admission = std::fs::read(directory.join("fault-00-admission.bin")).unwrap();
    let consumed = std::fs::read(directory.join("fault-00-consumed.bin")).unwrap();
    let reread = std::fs::read(directory.join("fault-00-reread.bin")).unwrap();
    assert_eq!(admission, consumed);
    assert_eq!(&admission[2612..], &reread[2612..]);
    let items: Vec<_> = Walker::new(&admission, va).collect();
    assert!(
        matches!(items.last(), Some(Item::Truncated { va: at, need: 1, have: 0, .. }) if *at == va + 2676)
    );
    assert!(items
        .iter()
        .filter(|i| i.va() >= va + 2612)
        .any(|i| matches!(i, Item::Type3 { header, .. } if header.opcode() == op::SET_SH_REG)));
}

#[test]
#[ignore = "requires OPGPU_SETUP_R7_DIR; short and complete longer generations already alias at admission; walker still reports the truncated extent"]
fn private_setup_r7_short_descriptor_already_names_the_longer_generation() {
    use opgpu_pm4::{Item, Walker};
    let Some(dir) = private_capture::historical("OPGPU_SETUP_R7_DIR") else {
        return;
    };
    let short = std::fs::read(dir.join("fault-00-admission.bin")).unwrap();
    let longer = std::fs::read(dir.join("fault-00-generation-009.bin")).unwrap();
    let following = std::fs::read(dir.join("fault-00-following-000.bin")).unwrap();
    assert_eq!(short.len(), 670 * 4);
    assert_eq!(longer.len(), 1330 * 4);
    assert_eq!(short, longer[..short.len()]);
    assert_eq!(&short[2612..], &following[2612..short.len()]);
    let va = 0x1000100900;
    assert!(
        matches!(Walker::new(&short, va).last(), Some(Item::Truncated { va: at, need: 1, have: 0, .. }) if at == va + 2676)
    );
    for complete in [&longer, &following] {
        let packets: Vec<_> = Walker::new(complete, va).collect();
        assert!(!packets.iter().any(Item::is_terminal));
        assert!(packets.iter().any(|i| matches!(
            i,
            Item::Type3 {
                op: opgpu_pm4::packet::Op::EndOfPipe(_),
                ..
            }
        ) && i.va() >= va + short.len() as u64));
    }
}

#[test]
#[ignore = "requires OPGPU_SETUP_R8_DIR; inspect the complete pre-execution MAP dump, no GPU or capture bytes in git"]
fn private_setup_r8_descriptor_extent_and_next_root_interrupt() {
    use opgpu_pm4::{packet::Op, Item, Walker};
    let Some(dir) = private_capture::historical("OPGPU_SETUP_R8_DIR") else {
        return;
    };
    let dump =
        Dump::decode(&std::fs::read(dir.join("draw-textures-04.opgpdump")).unwrap()).unwrap();
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    let mut submit = None;
    for rec in dump.records {
        match rec {
            Record::Page { id, offset, bytes } => pages.insert(id, offset, bytes).unwrap(),
            Record::Message(bytes) => {
                if u16::from_le_bytes(bytes[6..8].try_into().unwrap()) == 0x30 {
                    // Keep the actual submitted descriptors. The earlier state
                    // seed is a separate, synthetic submit with ID zero.
                    let id = u64::from_le_bytes(bytes[24..32].try_into().unwrap());
                    if id != 0 {
                        let count = u32::from_le_bytes(bytes[44..48].try_into().unwrap());
                        let ibs = bytes[48..]
                            .chunks_exact(16)
                            .map(|b| Ib {
                                va: u64::from_le_bytes(b[..8].try_into().unwrap()),
                                dwords: u32::from_le_bytes(b[8..12].try_into().unwrap()),
                                kind: u32::from_le_bytes(b[12..].try_into().unwrap()),
                            })
                            .collect::<Vec<_>>();
                        assert_eq!(ibs.len(), count as usize);
                        submit = Some((id, ibs));
                    }
                } else {
                    dump::execute_message(
                        &mut runtime,
                        &mut pages,
                        &bytes,
                        &mut Time(1000),
                        &mut Capture::default(),
                    )
                    .unwrap();
                }
            }
            Record::Expected(_) => panic!("unexpected expected-event record"),
        }
    }
    let (id, ibs) = submit.unwrap();
    assert_eq!(id, 524);
    assert_eq!(ibs.len(), 12);
    let ib = ibs[5];
    assert_eq!((ib.va, ib.dwords, ib.kind), (0x1000100900, 670, 0));
    let short = read(&runtime, &pages, 2, ib.va, 670 * 4);
    assert_eq!(
        short,
        std::fs::read(dir.join("fault-00-admission.bin")).unwrap()
    );
    assert_eq!(
        short,
        std::fs::read(dir.join("fault-00-consumed.bin")).unwrap()
    );
    assert!(matches!(Walker::new(&short, ib.va).last(),
        Some(Item::Truncated { va, need: 1, have: 0, .. }) if va == ib.va + 2676));
    let complete = read(&runtime, &pages, 2, ib.va, 1330 * 4);
    let packets = Walker::new(&complete, ib.va).collect::<Vec<_>>();
    assert!(!packets.iter().any(Item::is_terminal));
    assert!(packets.iter().any(|p| matches!(
        p,
        Item::Type3 {
            op: Op::EndOfPipe(_),
            ..
        }
    ) && p.va() >= ib.va + 2680));
    let following = std::fs::read(dir.join("fault-00-following-000.bin")).unwrap();
    assert_eq!(&complete[2612..2680], &following[2612..2680]);
    let mut interrupt_roots = Vec::new();
    for (index, ib) in ibs.iter().enumerate() {
        assert_eq!(ib.kind, 0);
        let bytes = read(&runtime, &pages, 2, ib.va, ib.dwords as usize * 4);
        for p in Walker::new(&bytes, ib.va) {
            assert!(
                p.jump().is_none(),
                "no chain, call or patched indirect size in these roots"
            );
            if let Item::Type3 {
                op: Op::EndOfPipe(e),
                ..
            } = p
            {
                if e.int_sel() == 2 {
                    interrupt_roots.push(index);
                }
            }
        }
    }
    assert_eq!(interrupt_roots, [11]);
    let completion_va = 0xff8000608;
    let completion_before = read(&runtime, &pages, 2, completion_va, 8);
    let mut sink = Capture::default();
    let job = Submit {
        ctx: 2,
        queue: 0,
        submit_id: id,
        flip_token: 0,
        flags: 0,
        ibs,
    };
    // The short root exhausts at its NOP; only the independent root 11
    // supplies completion. The longer same-address generation is never fetched.
    runtime
        .submit(&job, &mut pages, &mut Time(1000), &mut sink)
        .unwrap();
    assert!(matches!(
        sink.events.last(),
        Some(Event::SubmitComplete { submit_id: 524, .. })
    ));
    assert_eq!(
        sink.events
            .iter()
            .filter(|e| matches!(e, Event::Label { int_sel: 2, .. }))
            .count(),
        1
    );
    assert_ne!(
        read(&runtime, &pages, 2, completion_va, 8),
        completion_before
    );
    assert_eq!(job.ibs[5].dwords, 670);
}

#[test]
fn submitted_non_nop_extent_is_not_grown_from_a_longer_same_address_descriptor() {
    let mut words = eop(LABEL, 1, 0, 1, false);
    let short_dw = words.len() as u32 + 1;
    words.extend(packet(op::SET_CONTEXT_REG, &[0x10, 0]));
    words.extend(eop(LABEL + 8, 1, 2, 2, false));
    let (mut runtime, mut pages, mut submit) = setup(&words);
    let complete = submit.ibs[0];
    submit.ibs[0].dwords = short_dw;
    submit.ibs.push(complete);
    let mut sink = Capture::default();
    assert!(
        matches!(runtime.submit(&submit, &mut pages, &mut Time(1000), &mut sink),
        Err(Fault::BadPacket { va, .. }) if va == IB + (short_dw as u64 - 1) * 4)
    );
    assert_eq!(
        labels(&sink).iter().map(|l| (l.0, l.1)).collect::<Vec<_>>(),
        [(LABEL, 1)]
    );
    assert!(matches!(sink.events.last(), Some(Event::Error { .. })));
    assert!(!sink
        .events
        .iter()
        .any(|e| matches!(e, Event::SubmitComplete { .. })));
    // Changing the descriptor in the next request is effective. It never
    // retroactively extends the retired request or supplies its withheld EOP.
    submit.submit_id += 1;
    submit.ibs = vec![complete];
    sink.events.clear();
    runtime
        .submit(&submit, &mut pages, &mut Time(1000), &mut sink)
        .unwrap();
    assert_eq!(labels(&sink).last().unwrap().0, LABEL + 8);
    assert!(matches!(
        sink.events.last(),
        Some(Event::SubmitComplete { .. })
    ));
}

#[test]
#[ignore = "requires OPGPU_SETUP_R10_DIR; actual submit 564 crosses the former live work/event limit, no GPU"]
fn private_setup_r10_submit_564_exceeds_old_live_limit_without_a_loop() {
    use opgpu_pm4::{Item, Walker};
    use opgpu_vhost::proto::Message;
    let Some(dir) = private_capture::historical("OPGPU_SETUP_R10_DIR") else {
        return;
    };
    let dump =
        Dump::decode(&std::fs::read(dir.join("draw-textures-05.opgpdump")).unwrap()).unwrap();
    let ibs = dump
        .records
        .iter()
        .find_map(|r| match r {
            Record::Message(b) => match Message::parse(b) {
                Some(Ok((
                    _,
                    Message::Submit {
                        submit_id: 564,
                        packets,
                        ..
                    },
                ))) => Some(packets),
                _ => None,
            },
            _ => None,
        })
        .unwrap();
    assert_eq!(ibs.len(), 24);
    assert_eq!(
        ibs.iter().map(|ib| u64::from(ib.dwords)).sum::<u64>(),
        16_493
    );
    assert_eq!((ibs[1].va, ibs[1].dwords), (0xff8000000, 256));
    assert_eq!((ibs[22].va, ibs[22].dwords), (0xff8000000, 256));
    for old_limit in [true, false] {
        let mut runtime = Runtime::default();
        runtime.limits = opgpu_runtime::vhost::Session::new(Time(0)).runtime.limits;
        assert_eq!(runtime.limits.max_dwords, 1 << 22);
        if old_limit {
            runtime.limits.max_dwords = opgpu_runtime::vhost::MAX_EVENTS as u64 - 1;
        }
        let mut pages = PageImages::default();
        let mut sink = Capture::default();
        let result = dump.replay(&mut runtime, &mut pages, &mut Time(1_000_000), &mut sink);
        if old_limit {
            assert!(
                matches!(result, Err(Fault::BadPacket { va: 0xff8000000, ref reason }) if reason.contains("IB dword budget exhausted"))
            );
            assert!(
                matches!(sink.events.last(), Some(Event::Error { submit_id: 564, fault, .. }) if fault.code() == 5)
            );
            assert!(!sink
                .events
                .iter()
                .any(|e| matches!(e, Event::SubmitComplete { submit_id: 564, .. })));
            assert_eq!(runtime.last_summary.labels, 80);
            assert!(!sink
                .events
                .iter()
                .any(|e| matches!(e, Event::Label { int_sel: 2, .. })));
        } else {
            result.unwrap();
            assert_eq!(runtime.last_summary.labels, 81);
            assert_eq!(runtime.last_summary.faults, 0);
            assert_eq!(labels(&sink).iter().filter(|l| l.3 == 2).count(), 1);
            assert_eq!(
                labels(&sink).last(),
                Some(&(0xff8000608, clock::ticks(1_000_000).unwrap(), 8, 2))
            );
            assert!(matches!(
                sink.events.last(),
                Some(Event::SubmitComplete {
                    ctx: 2,
                    submit_id: 564
                })
            ));
        }
        for ib in &ibs {
            let bytes = read(&runtime, &pages, 2, ib.va, ib.dwords as usize * 4);
            for item in Walker::new(&bytes, ib.va) {
                assert!(
                    item.jump().is_none(),
                    "no indirect calls/chains in the actual admitted roots"
                );
                assert!(!matches!(
                    item,
                    Item::Truncated { .. } | Item::TrailingBytes { .. }
                ));
            }
        }
    }
}

#[test]
#[ignore = "requires OPGPU_SETUP_R10_DIR; submit 565 already contains submit 564's stale timestamp at admission, no GPU"]
fn private_setup_r10_submit_565_is_corrupt_at_admission_after_564() {
    use opgpu_pm4::{Header, PacketType, Walker};
    let Some(dir) = private_capture::historical("OPGPU_SETUP_R10_DIR") else {
        return;
    };
    let admission = std::fs::read(dir.join("fault-00-admission.bin")).unwrap();
    let consumed = std::fs::read(dir.join("fault-00-consumed.bin")).unwrap();
    let reread = std::fs::read(dir.join("fault-00-reread.bin")).unwrap();
    assert_eq!(admission.len(), 1576 * 4);
    assert!(admission == std::fs::read(dir.join("fault-00-generation-009.bin")).unwrap());
    // Only the early timestamp changes before consumption; the bad tail was
    // already admitted. A later CPU reread is diagnostic, never replacement PM4.
    assert!(admission[..32] == consumed[..32]);
    assert!(admission[40..] == consumed[40..]);
    let number = |row: &str, key: &str| -> u64 {
        row.split(&format!("\"{key}\":"))
            .nth(1)
            .unwrap()
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    let provenance = std::fs::read_to_string(dir.join("ib-write-provenance.jsonl")).unwrap();
    let origin = provenance
        .lines()
        .find(|row| number(row, "ib_offset") == 5288 && row.contains("\"matches_admission\":true"))
        .unwrap();
    assert_eq!(number(origin, "writer_submit"), 564);
    assert_eq!(number(origin, "packet_va"), 0x1000000500 + 5296);
    assert_eq!(number(origin, "width"), 8);
    let timestamp = number(origin, "value");
    assert_eq!(
        u64::from_le_bytes(admission[5288..5296].try_into().unwrap()),
        timestamp
    );
    let bad = Header(u32::from_le_bytes(
        admission[5292..5296].try_into().unwrap(),
    ));
    assert_eq!(bad.packet_type(), PacketType::Type0);
    assert_eq!(bad.type0_base(), 1);
    let restored = Header(u32::from_le_bytes(reread[5288..5292].try_into().unwrap()));
    assert_eq!(restored.packet_type(), PacketType::Type3);
    assert_eq!(restored.opcode(), op::NOP);
    assert!(!Walker::new(&reread, 0x1000000500).any(|i| i.is_terminal()));
    let dump =
        Dump::decode(&std::fs::read(dir.join("draw-textures-06.opgpdump")).unwrap()).unwrap();
    let mut runtime = Runtime::default();
    runtime.limits = opgpu_runtime::vhost::Session::new(Time(0)).runtime.limits;
    let mut pages = PageImages::default();
    let mut sink = Capture::default();
    assert!(
        matches!(dump.replay(&mut runtime, &mut pages, &mut Time(1_000_000), &mut sink),
        Err(Fault::BadPacket { va, .. }) if va == 0x1000000500 + 5292)
    );
    assert!(
        matches!(sink.events.last(), Some(Event::Error { submit_id: 565, fault, .. }) if fault.code() == 5)
    );
    assert!(!sink
        .events
        .iter()
        .any(|e| matches!(e, Event::SubmitComplete { submit_id: 565, .. })));
    assert!(!sink
        .events
        .iter()
        .any(|e| matches!(e, Event::Label { int_sel: 2, .. })));
}

// op-xe1.23: public CIK layouts with the owner's measured packet words.
fn add_ib(r: &mut Runtime, p: &mut PageImages, s: &mut Submit, kind: u32, words: &[u32]) {
    let index = s.ibs.len() as u64;
    let va = IB + index * 0x10000;
    let offset = 0x10000 + index * 0x10000;
    p.insert(9, offset, to_bytes(words)).unwrap();
    r.device
        .mappings
        .map(1, map(va, words.len() as u64 * 4, GPU_READ, offset))
        .unwrap();
    s.ibs.push(Ib {
        va,
        dwords: words.len() as u32,
        kind,
    });
}

#[test]
fn measured_load_const_ram_write_dump_and_draw_preamble_reach_eop() {
    let mut ce = packet(op::LOAD_CONST_RAM, &[0xe0000c00, 0xf, 0x100, 0]);
    ce.extend(packet(op::WRITE_CONST_RAM, &[4, 0x12345678]));
    ce.extend(packet(
        op::DUMP_CONST_RAM,
        &[0, 8, LABEL as u32, (LABEL >> 32) as u32],
    ));
    ce.extend(packet(op::INCREMENT_CE_COUNTER, &[1]));
    let (mut r, mut p, mut s) = setup(&ce);
    s.ibs[0].kind = 1;
    let source: Vec<u32> = (0..256).map(|i| 0xdead0000 + i).collect();
    p.insert(9, 0x8000, to_bytes(&source)).unwrap();
    r.device
        .mappings
        .map(1, map(0xfe0000c00, 1024, GPU_READ, 0x8000))
        .unwrap();
    let mut de = packet(op::WAIT_ON_CE_COUNTER, &[1]);
    de.extend(packet(op::DRAW_PREAMBLE, &[1, 0xff, 0]));
    de.extend(packet(op::INCREMENT_DE_COUNTER, &[0]));
    de.extend(eop(LABEL + 32, 1, 2, 42, false));
    add_ib(&mut r, &mut p, &mut s, 0, &de);
    let mut c = Capture::default();
    let sum = r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap();
    let mut expected = source[..8].to_vec();
    expected[1] = 0x12345678;
    assert_eq!(read(&r, &p, 1, LABEL, 32), to_bytes(&expected));
    let state = r.state(1).unwrap();
    assert_eq!(state.regs.get(0xc242), Some(1));
    assert_eq!(state.regs.get(0xa2aa), Some(0xff));
    assert_eq!(state.regs.get(0xa2d6), Some(0));
    assert_eq!(
        (state.ce.credits, state.ce.compare_count, state.ce.de_count),
        (0, 1, 1)
    );
    assert_eq!(sum.skipped_draws, 0);
    assert_eq!(labels(&c), vec![(LABEL + 32, 42, 4, 2)]);
    assert!(matches!(
        c.events.last(),
        Some(Event::SubmitComplete { .. })
    ));
}

#[test]
fn ce_de_waits_yield_both_ways_and_protect_the_reused_constant_slot() {
    struct CountedWaits {
        pages: PageImages,
        boundaries: std::cell::Cell<usize>,
    }
    impl Backing for CountedWaits {
        fn cpu_memory_wait(&self) {
            self.boundaries.set(self.boundaries.get() + 1);
        }
        fn check(&self, id: u32, off: u64, n: usize, write: bool) -> Result<(), String> {
            self.pages.check(id, off, n, write)
        }
        fn read(&self, id: u32, off: u64, bytes: &mut [u8]) -> Result<(), String> {
            self.pages.read(id, off, bytes)
        }
        fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
            self.pages.write(id, off, bytes)
        }
    }
    let mut ce = Vec::new();
    for value in [11, 22, 33] {
        ce.extend(packet(op::WAIT_ON_DE_COUNTER_DIFF, &[1]));
        ce.extend(packet(op::WRITE_CONST_RAM, &[0, value]));
        ce.extend(packet(
            op::DUMP_CONST_RAM,
            &[0, 1, LABEL as u32, (LABEL >> 32) as u32],
        ));
        ce.extend(packet(op::INCREMENT_CE_COUNTER, &[0]));
    }
    let mut de = Vec::new();
    for (i, value) in [11, 22, 33].into_iter().enumerate() {
        de.extend(packet(op::WAIT_ON_CE_COUNTER, &[0]));
        // A skipped wait would either expose the next CE write too early or
        // observe the old value. WAIT_REG_MEM makes the ordering observable.
        de.extend(packet(
            op::WAIT_REG_MEM,
            &[0x13, LABEL as u32, (LABEL >> 32) as u32, value, !0, 0],
        ));
        de.extend(write(LABEL + 4 + i as u64 * 4, 0x500, &[value]));
        de.extend(packet(op::INCREMENT_DE_COUNTER, &[0]));
    }
    for ce_first in [true, false] {
        let (first, second, kind) = if ce_first {
            (&ce, &de, 1)
        } else {
            (&de, &ce, 0)
        };
        let (mut r, mut p, mut s) = setup(first);
        s.ibs[0].kind = kind;
        add_ib(&mut r, &mut p, &mut s, 1 - kind, second);
        let mut c = Capture::default();
        let mut p = CountedWaits {
            pages: p,
            boundaries: std::cell::Cell::new(0),
        };
        r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap();
        // Only the three memory waits observe possible CPU responses.
        // CE dumps, labels and CE/DE counter waits are GPU-to-CPU/GPU ordering.
        assert_eq!(p.boundaries.get(), 3);
        assert_eq!(read(&r, &p, 1, LABEL, 16), to_bytes(&[33, 11, 22, 33]));
        assert_eq!(r.state(1).unwrap().ce.de_count, 3);
    }
}

#[test]
fn counter_deadlock_never_writes_the_following_eop() {
    for diff in [0, 1] {
        let ce = packet(op::WAIT_ON_DE_COUNTER_DIFF, &[diff]);
        let mut de = packet(op::WAIT_ON_CE_COUNTER, &[0]);
        de.extend(eop(LABEL, 1, 2, 1, false));
        let (mut r, mut p, mut s) = setup(&ce);
        s.ibs[0].kind = 1;
        add_ib(&mut r, &mut p, &mut s, 0, &de);
        let mut c = Capture::default();
        assert!(r.submit(&s, &mut p, &mut Time(0), &mut c).is_err());
        assert!(labels(&c).is_empty());
        assert_failed(&c, 5);
        assert!(c.logs.iter().any(|l| l.action == "fault"));
    }
}

#[test]
fn constant_ram_bounds_alignment_unwritten_data_and_engine_checks() {
    let cases = [
        packet(op::WRITE_CONST_RAM, &[0xc000, 1]),
        packet(op::WRITE_CONST_RAM, &[2, 1]),
        packet(op::WRITE_CONST_RAM, &[0xbffc, 1, 2]),
        packet(op::LOAD_CONST_RAM, &[0xe0000c04, 0xf, 0x100, 0]),
        packet(op::LOAD_CONST_RAM, &[0xe0000c00, 0xf, 7, 0]),
        packet(op::LOAD_CONST_RAM, &[0xe0000c00, 0xf, 8, 4]),
        packet(
            op::DUMP_CONST_RAM,
            &[0, 1, LABEL as u32, (LABEL >> 32) as u32],
        ),
        packet(
            op::DUMP_CONST_RAM,
            &[1 << 31, 1, LABEL as u32, (LABEL >> 32) as u32],
        ),
        packet(op::INCREMENT_CE_COUNTER, &[2]),
        packet(op::INCREMENT_DE_COUNTER, &[0]),
        packet(op::WAIT_ON_CE_COUNTER, &[0]),
        packet(op::DRAW_PREAMBLE, &[1, 255, 0]),
    ];
    for words in cases {
        let (mut r, mut p, mut s) = setup(&words);
        s.ibs[0].kind = 1;
        let mut c = Capture::default();
        assert!(
            r.submit(&s, &mut p, &mut Time(0), &mut c).is_err(),
            "{words:x?}"
        );
        assert_failed(&c, 5);
        assert!(labels(&c).is_empty());
    }
    // The last dword of Liverpool's 48 KiB RAM is valid, and is context-local.
    let mut words = packet(op::WRITE_CONST_RAM, &[0xbffc, 0xfeedbeef]);
    words.extend(packet(
        op::DUMP_CONST_RAM,
        &[0xbffc, 1, LABEL as u32, (LABEL >> 32) as u32],
    ));
    let (mut r, mut p, mut s) = setup(&words);
    s.ibs[0].kind = 1;
    r.submit(&s, &mut p, &mut Time(0), &mut Capture::default())
        .unwrap();
    assert_eq!(read(&r, &p, 1, LABEL, 4), to_bytes(&[0xfeedbeef]));
}

// Corrected owner-supplied packet bodies; all have header 0xc0055000.
const MEASURED_DMA: [[u32; 6]; 6] = [
    [0x60000000, 0x03400000, 8, 0x3022c, 0, 0x2820005c],
    [0x60000000, 0x03400100, 8, 0x3022c, 0, 0x28200064],
    [0x60000000, 0x0366f700, 8, 0x3022c, 0, 0x282000ac],
    [0x60000000, 0x0366f800, 8, 0x3022c, 0, 0x282000c4],
    [0x60000000, 0x04c47f00, 8, 0x3022c, 0, 0x28200064],
    [0x60000000, 0x31ae5900, 8, 0x3022c, 0, 0x282000b4],
];
const SYNTHETIC_DMA_MEMORY: [u32; 6] = [0x60000000, 0x03400000, 8, 0x3022c, 0, 0x0403333c];

#[test]
fn synthetic_dma_memory_form_requires_the_entire_mapped_destination() {
    let n = 0x3333c;
    for mapped in [false, true] {
        let mut words = packet(op::DMA_DATA, &SYNTHETIC_DMA_MEMORY);
        words.extend(eop(LABEL, 1, 2, 7, false));
        let (mut r, mut p, s) = setup(&words);
        let data: Vec<u8> = (0..n).map(|i| (i % 251) as u8).collect();
        p.insert(9, 0x100000, data.clone()).unwrap();
        p.insert(9, 0x200000, vec![0xa5; n]).unwrap();
        r.device
            .mappings
            .map(1, map(0x803400000, n as u64, GPU_READ, 0x100000))
            .unwrap();
        if mapped {
            // Deliberately fragment the destination: translation must cover both.
            r.device
                .mappings
                .map(1, map(0x3022c, 100, GPU_WRITE | GPU_READ, 0x200000))
                .unwrap();
            r.device
                .mappings
                .map(
                    1,
                    map(
                        0x3022c + 100,
                        n as u64 - 100,
                        GPU_WRITE | GPU_READ,
                        0x200000 + 100,
                    ),
                )
                .unwrap();
        }
        let mut c = Capture::default();
        let result = r.submit(&s, &mut p, &mut Time(0), &mut c);
        if mapped {
            result.unwrap();
            assert_eq!(read(&r, &p, 1, 0x3022c, n), data);
            assert_eq!(labels(&c), vec![(LABEL, 7, 4, 2)]);
        } else {
            assert!(matches!(result, Err(Fault::BadAddress { .. })));
            assert!(labels(&c).is_empty());
        }
    }
}

#[test]
fn dma_copy_fill_fixed_addresses_and_explicit_read_tags_sink() {
    for (control, command) in [
        (0x60000000, 16),
        (0xe0300001, 16 | (1 << 30)),
        (0, 16),
        (0, 16 | (1 << 28)),
        (0, 16 | (1 << 29)),
        (0x40000000, 16),
    ] {
        let mut body = [
            control,
            LABEL as u32,
            (LABEL >> 32) as u32,
            (LABEL + 32) as u32,
            (LABEL >> 32) as u32,
            command,
        ];
        if control == 0x40000000 {
            body[1] = 0x12345678;
            body[2] = 0;
        }
        let (mut r, mut p, s) = setup(&packet(op::DMA_DATA, &body));
        r.device
            .mappings
            .write(&mut p, 1, LABEL, &to_bytes(&[1, 2, 3, 4]))
            .unwrap();
        let summary = r
            .submit(&s, &mut p, &mut Time(0), &mut Capture::default())
            .unwrap();
        assert_eq!(summary.dma_fill, u64::from(control == 0x40000000));
        assert_eq!(summary.dma_memory, u64::from(control != 0x40000000));
        assert_eq!(summary.dma_read_tags, 0);
        assert_eq!(summary.dma_zero, 0);
        let len = if command & (1 << 29) != 0 { 4 } else { 16 };
        let expected = if control == 0x40000000 {
            to_bytes(&[0x12345678; 4])
        } else if command & (1 << 28) != 0 {
            to_bytes(&[1; 4])
        } else if command & (1 << 29) != 0 {
            to_bytes(&[4])
        } else {
            to_bytes(&[1, 2, 3, 4])
        };
        assert_eq!(read(&r, &p, 1, LABEL + 32, len), expected[..len]);
        assert_eq!(
            read(&r, &p, 1, LABEL + 32 + len as u64, 32 - len),
            vec![0xa5; 32 - len]
        );
    }
    // Synthetic size/permission boundary cases for the same register sink.
    let mut body = MEASURED_DMA[0];
    body[5] = (1 << 27) | (1 << 29) | 64;
    body[1] = LABEL as u32;
    body[2] = (LABEL >> 32) as u32;
    for size in [64, 68] {
        body[5] = (1 << 27) | (1 << 29) | size;
        let (mut r, mut p, s) = setup(&packet(op::DMA_DATA, &body));
        let result = r.submit(&s, &mut p, &mut Time(0), &mut Capture::default());
        assert_eq!(result.is_ok(), size == 64);
        let summary = r.last_summary;
        assert_eq!(summary.dma_read_tags, 1);
        assert_eq!(
            (summary.dma_memory, summary.dma_fill, summary.dma_zero),
            (0, 0, 0)
        );
        assert_eq!(read(&r, &p, 1, LABEL, 64), vec![0xa5; 64]);
    }
}

#[test]
fn dma_unsupported_forms_and_unmapped_ranges_keep_strict_faults() {
    for (control, command, dst) in [
        (1 << 29, 4, LABEL),                     // GDS source
        (1 << 20, 4, LABEL),                     // GDS destination
        (0, (1 << 26) | 4, LABEL),               // register source
        (0, (1 << 27) | 4, 0x3022c),             // incrementing register sink
        (0, (1 << 27) | (1 << 29) | 4, 0x30230), // unknown register
        (0, (1 << 22) | 4, LABEL),               // byte swap
        (2, 4, LABEL),                           // reserved control
        (0, 4, 0xdead0000),                      // unmapped memory
    ] {
        let body = [
            control,
            LABEL as u32,
            (LABEL >> 32) as u32,
            dst as u32,
            (dst >> 32) as u32,
            command,
        ];
        let mut words = packet(op::DMA_DATA, &body);
        words.extend(eop(LABEL, 1, 2, 99, false));
        let (mut r, mut p, s) = setup(&words);
        let mut c = Capture::default();
        assert!(r.submit(&s, &mut p, &mut Time(0), &mut c).is_err());
        assert!(labels(&c).is_empty());
        assert_eq!(read(&r, &p, 1, LABEL, 64), vec![0xa5; 64]);
    }
}

#[test]
fn nested_ce_wait_resumes_at_the_same_packet_with_one_budget_charge() {
    let child_va = IB + 0x1000;
    let mut child = packet(op::INCREMENT_CE_COUNTER, &[1]);
    child.extend(packet(op::WAIT_ON_DE_COUNTER_DIFF, &[1]));
    child.extend(packet(op::WRITE_CONST_RAM, &[0, 73]));
    let mut ce = jump(child_va, child.len() as u32, false, true);
    ce.extend(packet(
        op::DUMP_CONST_RAM,
        &[0, 1, LABEL as u32, (LABEL >> 32) as u32],
    ));
    let mut de = packet(op::WAIT_ON_CE_COUNTER, &[0]);
    de.extend(packet(op::INCREMENT_DE_COUNTER, &[0]));
    let (mut r, mut p, mut s) = setup(&ce);
    s.ibs[0].kind = 1;
    p.insert(9, 0x8000, to_bytes(&child)).unwrap();
    r.device
        .mappings
        .map(1, map(child_va, child.len() as u64 * 4, GPU_READ, 0x8000))
        .unwrap();
    add_ib(&mut r, &mut p, &mut s, 0, &de);
    r.limits.max_dwords = (ce.len() + de.len() + child.len()) as u64;
    let mut c = Capture::default();
    let sum = r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap();
    assert_eq!(read(&r, &p, 1, LABEL, 4), to_bytes(&[73]));
    assert_eq!(sum.packets, 7);
    let waits: Vec<_> = c
        .logs
        .iter()
        .filter(|l| l.opcode == Some(op::WAIT_ON_DE_COUNTER_DIFF))
        .collect();
    assert_eq!(waits.len(), 1);
    assert_eq!(
        (waits[0].kind, waits[0].depth, waits[0].packet_va),
        (1, 1, child_va + 8)
    );
}

#[test]
fn ce_ram_persists_per_context_and_load_dump_use_mapped_permissions() {
    let words = packet(op::WRITE_CONST_RAM, &[0, 99]);
    let (mut r, mut p, mut s) = setup(&words);
    s.ibs[0].kind = 1;
    r.submit(&s, &mut p, &mut Time(0), &mut Capture::default())
        .unwrap();
    let dump = packet(
        op::DUMP_CONST_RAM,
        &[0, 1, LABEL as u32, (LABEL >> 32) as u32],
    );
    add_ib(&mut r, &mut p, &mut s, 1, &dump);
    s.ibs.remove(0);
    r.submit(&s, &mut p, &mut Time(0), &mut Capture::default())
        .unwrap();
    assert_eq!(read(&r, &p, 1, LABEL, 4), to_bytes(&[99]));
    r.create(2).unwrap();
    for mapping in r.device.mappings.entries(1).unwrap().to_vec() {
        r.device.mappings.map(2, mapping).unwrap();
    }
    s.ctx = 2;
    assert!(matches!(
        r.submit(&s, &mut p, &mut Time(0), &mut Capture::default()),
        Err(Fault::BadPacket { .. })
    ));
    // A valid RAM range still needs a mapped writable destination.
    s.ctx = 1;
    r.device.mappings.attr(1, LABEL, 64, GPU_READ).unwrap();
    assert!(matches!(
        r.submit(&s, &mut p, &mut Time(0), &mut Capture::default()),
        Err(Fault::BadAddress { .. })
    ));

    let load = packet(
        op::LOAD_CONST_RAM,
        &[LABEL as u32, (LABEL >> 32) as u32, 24, 0],
    );
    let (mut r, mut p, mut s) = setup(&load);
    s.ibs[0].kind = 1;
    // LABEL is aligned to 32 but only has 64 bytes, fewer than the requested 96.
    assert!(matches!(
        r.submit(&s, &mut p, &mut Time(0), &mut Capture::default()),
        Err(Fault::BadAddress { .. })
    ));
}

#[test]
fn all_corrected_measured_dma_read_tags_packets_reach_eop_only_with_readable_source() {
    for body in MEASURED_DMA {
        let n = (body[5] & 0x1fffff) as usize;
        let source = (u64::from(body[2]) << 32) | u64::from(body[1]);
        for scenario in 0..3 {
            let mut words = packet(op::DMA_DATA, &body);
            assert_eq!(words[0], 0xc0055000);
            words.extend(eop(LABEL, 1, 2, 7, false));
            let (mut r, mut p, s) = setup(&words);
            let data: Vec<_> = (0..n).map(|i| (i % 251) as u8).collect();
            p.insert(9, 0x100000, data.clone()).unwrap();
            // Split the source to exercise full MAP translation. No memory MAP
            // at the destination register exists or is needed.
            r.device
                .mappings
                .map(
                    1,
                    map(
                        source,
                        (n - 4) as u64,
                        if scenario == 2 { GPU_WRITE } else { GPU_READ },
                        0x100000,
                    ),
                )
                .unwrap();
            if scenario != 1 {
                r.device
                    .mappings
                    .map(
                        1,
                        map(source + n as u64 - 4, 4, GPU_READ, 0x100000 + n as u64 - 4),
                    )
                    .unwrap();
            }
            let mut c = Capture::default();
            let result = r.submit(&s, &mut p, &mut Time(0), &mut c);
            let summary = r.last_summary;
            assert_eq!(summary.dma_read_tags, 1);
            assert_eq!(
                (summary.dma_memory, summary.dma_fill, summary.dma_zero),
                (0, 0, 0)
            );
            if scenario == 0 {
                result.unwrap();
                assert_eq!(read(&r, &p, 1, source, n), data);
                assert_eq!(labels(&c), [(LABEL, 7, 4, 2)]);
                assert_eq!(c.logs[0].action, "dma_data");
            } else {
                assert!(matches!(result, Err(Fault::BadAddress { .. })));
                assert!(labels(&c).is_empty());
            }
        }
    }
}

#[test]
fn public_clear_predication_and_pipeline_stat_controls_update_state_without_labels() {
    // Public Mesa ac_emit_cp_set_predication GFX7 clear, and gfx7.json
    // V_028A90_PIPELINESTAT_START/STOP. No private capture body is used here.
    let mut words = packet(op::SET_PREDICATION, &[0, 0]);
    words.extend(packet(op::EVENT_WRITE, &[0x19]));
    let (mut r, mut p, s) = setup(&words);
    let mut c = Capture::default();
    r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap();
    assert_eq!(r.state(1).unwrap().predication, Some(false));
    assert_eq!(r.state(1).unwrap().pipeline_stats_enabled, Some(true));
    assert!(labels(&c).is_empty());
    let mut stop = packet(op::EVENT_WRITE, &[0x1a]);
    stop.extend(eop(LABEL, 1, 2, 44, false));
    let mut next = Submit {
        ibs: s.ibs.clone(),
        ..s
    };
    add_ib(&mut r, &mut p, &mut next, 0, &stop);
    next.ibs.remove(0);
    r.submit(&next, &mut p, &mut Time(0), &mut c).unwrap();
    assert_eq!(r.state(1).unwrap().pipeline_stats_enabled, Some(false));
    assert_eq!(labels(&c), [(LABEL, 44, 4, 2)]);
}

#[test]
fn active_predication_statistics_sampling_reserved_and_wrong_engine_forms_stay_strict() {
    for mut words in [
        packet(op::SET_PREDICATION, &[0, 1 << 16]), // ZPASS active predicate.
        packet(op::SET_PREDICATION, &[0, 1 << 19]), // Reserved predicate control.
        packet(op::SET_PREDICATION, &[0, 0, 0]),    // Wrong GFX7 length.
        packet(op::EVENT_WRITE, &[0x1e | (2 << 8), 0, 0]), // SAMPLE_PIPELINESTAT.
        packet(op::EVENT_WRITE, &[0x1a | (1 << 31)]), // Unsupported controls retained.
        packet(op::EVENT_WRITE, &[0x1a | (1 << 8)]), // Wrong index.
        packet(op::EVENT_WRITE, &[0x1a, 0]),        // Wrong non-sample length.
        packet(op::EVENT_WRITE, &[0]),              // Unknown event.
    ] {
        words.extend(eop(LABEL, 1, 2, 99, false));
        let (mut r, mut p, s) = setup(&words);
        let mut c = Capture::default();
        assert!(matches!(
            r.submit(&s, &mut p, &mut Time(0), &mut c),
            Err(Fault::BadPacket { .. })
        ));
        assert!(labels(&c).is_empty());
    }
    for words in [
        packet(op::SET_PREDICATION, &[0, 0]),
        packet(op::EVENT_WRITE, &[0x1a]),
    ] {
        let (mut r, mut p, mut s) = setup(&words);
        s.ibs[0].kind = 1;
        assert!(matches!(
            r.submit(&s, &mut p, &mut Time(0), &mut Capture::default()),
            Err(Fault::BadPacket { .. })
        ));
    }
}

#[test]
fn liverpool_ram_upper_region_load_write_dump_and_exact_end_are_checked() {
    // Liverpool 48 KiB fact: public liverpool.h constants_heap, with transfers
    // specified by AMD PAL PM4CMDCONSTRAMLOAD/DUMP and BuildWriteConstRam.
    let source = 0x800000000u64;
    let size = opgpu_runtime::executor::CE_RAM_BYTES;
    let mut words = packet(
        op::LOAD_CONST_RAM,
        &[source as u32, (source >> 32) as u32, size as u32 / 4, 0],
    );
    words.extend(packet(op::WRITE_CONST_RAM, &[0x8000, 0x11223344]));
    words.extend(packet(
        op::DUMP_CONST_RAM,
        &[0x8000, 1, LABEL as u32, (LABEL >> 32) as u32],
    ));
    words.extend(packet(
        op::DUMP_CONST_RAM,
        &[
            size as u32 - 32,
            8,
            (LABEL + 4) as u32,
            (LABEL >> 32) as u32,
        ],
    ));
    let (mut r, mut p, mut s) = setup(&words);
    s.ibs[0].kind = 1;
    let data: Vec<_> = (0..size).map(|i| (i % 251) as u8).collect();
    p.insert(9, 0x100000, data.clone()).unwrap();
    r.device
        .mappings
        .map(1, map(source, size as u64, GPU_READ, 0x100000))
        .unwrap();
    r.submit(&s, &mut p, &mut Time(0), &mut Capture::default())
        .unwrap();
    assert_eq!(read(&r, &p, 1, LABEL, 4), to_bytes(&[0x11223344]));
    assert_eq!(read(&r, &p, 1, LABEL + 4, 32), data[size - 32..]);
    // One extra aligned transfer would extend past the device RAM limit.
    let too_far = packet(
        op::LOAD_CONST_RAM,
        &[source as u32, (source >> 32) as u32, 16, size as u32 - 32],
    );
    add_ib(&mut r, &mut p, &mut s, 1, &too_far);
    s.ibs.remove(0);
    assert!(matches!(
        r.submit(&s, &mut p, &mut Time(0), &mut Capture::default()),
        Err(Fault::BadPacket { .. })
    ));
}

#[test]
fn dma_zero_byte_forms_count_only_zero_and_preserve_synchronization() {
    for (control, command, dst) in [
        (0, 0, 0xdead0000),
        (0x40000000, 0, 0xdead0000),
        (0, (1 << 27) | (1 << 29), 0x3022c),
    ] {
        let mut words = packet(op::DMA_DATA, &[control, 0, 0, dst, 0, command]);
        words.extend(eop(LABEL, 1, 2, 7, false));
        let (mut r, mut p, s) = setup(&words);
        let mut c = Capture::default();
        let summary = r.submit(&s, &mut p, &mut Time(0), &mut c).unwrap();
        assert_eq!(summary.dma_zero, 1);
        assert_eq!(
            (summary.dma_read_tags, summary.dma_memory, summary.dma_fill),
            (0, 0, 0)
        );
        assert_eq!(summary.labels, 1);
        assert_eq!(labels(&c), [(LABEL, 7, 4, 2)]);
    }
}

#[test]
fn only_completed_memory_waits_acquire_cpu_freshness() {
    use std::cell::Cell;
    struct Handoff {
        pages: PageImages,
        boundaries: Cell<usize>,
        polls: Cell<usize>,
    }
    impl Backing for Handoff {
        fn cpu_memory_wait(&self) {
            let n = self.boundaries.get();
            // WAIT's notification must follow its successful poll, including
            // when earlier labels released memory to the CPU.
            assert_eq!(n, 0);
            assert_eq!(self.polls.get(), 2);
            self.boundaries.set(n + 1);
        }
        fn check(&self, id: u32, off: u64, n: usize, write: bool) -> Result<(), String> {
            self.pages.check(id, off, n, write)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            if off == 0x5008 && out.len() == 4 {
                // The authored CPU waits for EOP, updates its payload, then
                // release-stores the flag. Model the second poll observing it.
                assert_eq!(self.boundaries.get(), 0);
                let mut label = [0; 4];
                self.pages.read(9, 0x5000, &mut label)?;
                assert_eq!(u32::from_le_bytes(label), 9);
                self.polls.set(self.polls.get() + 1);
                out.copy_from_slice(&u32::from(self.polls.get() == 2).to_le_bytes());
                return Ok(());
            }
            self.pages.read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
            self.pages.write(id, off, bytes)
        }
    }
    let mut words = eop(LABEL, 1, 0, 9, false);
    words.extend(eop(LABEL + 4, 1, 0, 10, true));
    words.extend(write(LABEL + 12, 0x500, &[11]));
    words.extend(packet(
        op::WAIT_REG_MEM,
        &[
            0x13,
            (LABEL + 8) as u32,
            ((LABEL + 8) >> 32) as u32,
            1,
            !0,
            10,
        ],
    ));
    words.extend(packet(op::SURFACE_SYNC, &[0; 4]));
    words.extend(packet(op::ACQUIRE_MEM, &[0; 6]));
    words.extend(packet(op::PFP_SYNC_ME, &[0]));
    let (mut runtime, pages, submit) = setup(&words);
    let mut backing = Handoff {
        pages,
        boundaries: Cell::new(0),
        polls: Cell::new(0),
    };
    runtime
        .submit(&submit, &mut backing, &mut Time(0), &mut Capture::default())
        .unwrap();
    assert_eq!(backing.boundaries.get(), 1);
}

#[test]
fn memory_wait_acquires_after_first_success_but_not_timeout_or_constant_condition() {
    struct Waits {
        pages: PageImages,
        acquires: std::cell::Cell<usize>,
    }
    impl Backing for Waits {
        fn cpu_memory_wait(&self) {
            self.acquires.set(self.acquires.get() + 1);
        }
        fn check(&self, id: u32, off: u64, n: usize, write: bool) -> Result<(), String> {
            self.pages.check(id, off, n, write)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.pages.read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
            self.pages.write(id, off, bytes)
        }
    }
    for (control, reference, mask, ok, acquires) in [
        (0x13, 1, !0, true, 1),  // first poll observes a CPU release
        (0x13, 2, !0, false, 0), // timeout is not an acquire
        (0x10, 2, !0, true, 0),  // ALWAYS has no memory dependency
        (0x13, 0, 0, true, 0),   // mask eliminates the memory dependency
        (0x03, 1, !0, false, 0), // register waits remain unsupported
    ] {
        let words = packet(
            op::WAIT_REG_MEM,
            &[
                control,
                LABEL as u32,
                (LABEL >> 32) as u32,
                reference,
                mask,
                0,
            ],
        );
        let (mut runtime, mut pages, submit) = setup(&words);
        pages.write(9, 0x5000, &1u32.to_le_bytes()).unwrap();
        let mut backing = Waits {
            pages,
            acquires: std::cell::Cell::new(0),
        };
        runtime.limits.wait_polls = 2;
        assert_eq!(
            runtime
                .submit(&submit, &mut backing, &mut Time(0), &mut Capture::default())
                .is_ok(),
            ok
        );
        assert_eq!(backing.acquires.get(), acquires);
    }
}

#[test]
fn unimplemented_cpu_memory_dependencies_remain_strict_faults() {
    // These can synchronize or select control flow on real hardware. They must
    // use cpu_memory_wait after their observation if support is added later.
    for (opcode, body) in [
        (0x22, vec![0; 4]),  // COND_EXEC
        (0x23, vec![0; 1]),  // PRED_EXEC
        (0x39, vec![0; 3]),  // MEM_SEMAPHORE
        (0x45, vec![0; 8]),  // COND_WRITE
        (0x59, vec![0; 1]),  // REWIND
        (0x1e, vec![0; 8]),  // ATOMIC_MEM (including looping compare)
        (0x3f, vec![0; 13]), // conditional INDIRECT_BUFFER form
        (op::SET_PREDICATION, vec![0, 1 << 16]),
    ] {
        let mut words = packet(opcode, &body);
        words.extend(eop(LABEL, 1, 0, 42, false));
        let (mut runtime, mut pages, submit) = setup(&words);
        let mut capture = Capture::default();
        assert!(
            runtime
                .submit(&submit, &mut pages, &mut Time(0), &mut capture)
                .is_err(),
            "opcode={opcode:#x}"
        );
        assert!(labels(&capture).is_empty());
    }
}

#[test]
fn cpu_written_nested_ib_is_fetched_after_its_memory_wait() {
    struct LateCommands {
        pages: RefCell<PageImages>,
        replacement: Vec<u8>,
        acquired: std::cell::Cell<bool>,
    }
    impl Backing for LateCommands {
        fn cpu_memory_wait(&self) {
            self.acquired.set(true);
        }
        fn check(&self, id: u32, off: u64, n: usize, write: bool) -> Result<(), String> {
            self.pages.borrow().check(id, off, n, write)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            if off == 0x5000 && out.len() == 4 {
                // After submission the CPU writes nested commands then releases
                // the waited-on flag. Neither store uses the GPU write hooks.
                let mut pages = self.pages.borrow_mut();
                pages.write(9, 0x2000, &self.replacement)?;
                pages.write(9, 0x5000, &1u32.to_le_bytes())?;
            }
            if off == 0x2000 {
                assert!(self.acquired.get(), "nested fetch preceded CPU acquire");
            }
            self.pages.borrow().read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
            self.pages.borrow_mut().write(id, off, bytes)
        }
    }
    let nested = IB + 0x1000;
    let replacement = write(LABEL + 4, 0x500, &[42]);
    let mut words = packet(
        op::WAIT_REG_MEM,
        &[0x13, LABEL as u32, (LABEL >> 32) as u32, 1, !0, 0],
    );
    words.extend(jump(nested, replacement.len() as u32, false, false));
    let (mut runtime, mut pages, submit) = setup(&words);
    pages
        .insert(9, 0x2000, to_bytes(&write(LABEL + 4, 0x500, &[17])))
        .unwrap();
    runtime
        .device
        .mappings
        .map(
            1,
            map(nested, replacement.len() as u64 * 4, GPU_READ, 0x2000),
        )
        .unwrap();
    let mut backing = LateCommands {
        pages: RefCell::new(pages),
        replacement: to_bytes(&replacement),
        acquired: std::cell::Cell::new(false),
    };
    let mut capture = Capture::default();
    runtime
        .submit(&submit, &mut backing, &mut Time(0), &mut capture)
        .unwrap();
    assert_eq!(labels(&capture), vec![(LABEL + 4, 42, 4, 0)]);
}

#[test]
fn cp_publications_and_gpu_barriers_do_not_acquire_cpu_freshness() {
    use std::cell::Cell;
    struct CpuProducer {
        pages: PageImages,
        waits: Cell<usize>,
    }
    impl Backing for CpuProducer {
        fn cpu_memory_wait(&self) {
            self.waits.set(self.waits.get() + 1);
        }
        fn check(&self, id: u32, off: u64, n: usize, write: bool) -> Result<(), String> {
            self.pages.check(id, off, n, write)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.pages.read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
            self.pages.write(id, off, bytes)?;
            // CPU polls the publication and responds without a GPU acquire.
            self.pages.write(9, 0x9000, &44u32.to_le_bytes())
        }
    }
    let dma = |control, src: u64, command| {
        packet(
            op::DMA_DATA,
            &[
                control,
                src as u32,
                (src >> 32) as u32,
                LABEL as u32,
                (LABEL >> 32) as u32,
                command,
            ],
        )
    };
    let mut dump = packet(op::WRITE_CONST_RAM, &[0, 9]);
    dump.extend(packet(
        op::DUMP_CONST_RAM,
        &[0, 1, LABEL as u32, (LABEL >> 32) as u32],
    ));
    let mut read_tags = MEASURED_DMA[0];
    read_tags[1] = LABEL as u32;
    read_tags[2] = (LABEL >> 32) as u32;
    read_tags[5] = (1 << 27) | (1 << 29) | 4;
    for (name, mut words, kind, publishes) in [
        ("write_data", write(LABEL, 0x500, &[9]), 0, true),
        ("eop", eop(LABEL, 1, 0, 9, false), 0, true),
        ("eos", eos(LABEL, 0x62f, 2, 9), 0, true),
        ("release", eop(LABEL, 2, 0, 9, true), 0, true),
        ("dma_copy", dma(0, LABEL + 16, 4), 0, true),
        ("dma_fill", dma(0x40000000, 9, 4), 0, true),
        ("dma_fixed", dma(0, LABEL + 16, 8 | (1 << 29)), 0, true),
        ("dump_const_ram", dump, 1, true),
        ("zero_dma", dma(0, LABEL + 16, 0), 0, false),
        ("read_tags", packet(op::DMA_DATA, &read_tags), 0, false),
    ] {
        if kind == 0 {
            words.extend(packet(op::ACQUIRE_MEM, &[0; 6]));
            words.extend(packet(op::SURFACE_SYNC, &[0; 4]));
            words.extend(packet(op::EVENT_WRITE, &[0x00100716]));
            words.extend(packet(op::EVENT_WRITE, &[0x407]));
        } else {
            words.extend(packet(op::WAIT_ON_DE_COUNTER_DIFF, &[1]));
        }
        let (mut runtime, mut pages, mut submit) = setup(&words);
        submit.ibs[0].kind = kind;
        pages
            .insert(9, 0x9000, 17u32.to_le_bytes().to_vec())
            .unwrap();
        let mut backing = CpuProducer {
            pages,
            waits: Cell::new(0),
        };
        runtime
            .submit(&submit, &mut backing, &mut Time(0), &mut Capture::default())
            .unwrap();
        assert_eq!(
            backing.waits.get(),
            0,
            "publication/barrier must not acquire CPU freshness: {name}"
        );
        let mut bytes = [0; 4];
        backing.pages.read(9, 0x9000, &mut bytes).unwrap();
        assert_eq!(
            u32::from_le_bytes(bytes),
            if publishes { 44 } else { 17 },
            "{name}"
        );
    }
}

#[test]
fn unimplemented_pm4_memory_writers_fault_before_publication() {
    // COPY_DATA/atomics remain unknown strict faults. EOS GDS copies need a
    // GDS storage model and must never manufacture scalar fence values.
    for words in [
        packet(0x40, &[0x500, LABEL as u32, (LABEL >> 32) as u32, 9, 0]),
        packet(
            0x1e,
            &[0, LABEL as u32, (LABEL >> 32) as u32, 9, 0, 0, 0, 0],
        ),
        packet(0x1d, &[0; 4]),
        packet(
            op::EVENT_WRITE_EOS,
            &[0x62f, LABEL as u32, (LABEL >> 32) as u32 | (1 << 29), 9],
        ),
    ] {
        let (mut runtime, mut pages, submit) = setup(&words);
        let mut capture = Capture::default();
        assert!(runtime
            .submit(&submit, &mut pages, &mut Time(0), &mut capture)
            .is_err());
        assert_eq!(read(&runtime, &pages, 1, LABEL, 64), vec![0xa5; 64]);
        assert!(labels(&capture).is_empty());
    }
}

fn discovery(runtime: &mut Runtime) {
    let mut inventory = inventory::Inventory::default();
    inventory.enable_discovery();
    runtime.inventory = Some(inventory);
}

#[test]
fn discovery_refused_dispatch_continues_state_labels_wait_eos_eop_and_completion() {
    let mut refused = packet(op::DISPATCH_DIRECT, &[1, 1, 1, 1]);
    refused[0] |= 1; // Predicate is an admission refusal, not a memory fault.
    let words = [
        refused,
        packet(op::NUM_INSTANCES, &[7]),
        write(LABEL, 0x500, &[0x1234]),
        packet(
            op::WAIT_REG_MEM,
            &[0x13, LABEL as u32, (LABEL >> 32) as u32, 0x1234, !0, 0],
        ),
        packet(
            op::EVENT_WRITE_EOS,
            &[
                0x62f,
                (LABEL + 4) as u32,
                ((LABEL + 4) >> 32) as u32 | (2 << 29),
                0x5678,
            ],
        ),
        eop(LABEL + 8, 2, 0, 0x123456789, false),
    ]
    .concat();
    for enabled in [false, true] {
        let (mut runtime, mut pages, submit) = setup(&words);
        if enabled {
            discovery(&mut runtime);
        }
        let mut capture = Capture::default();
        let result = runtime.submit(&submit, &mut pages, &mut Time(0), &mut capture);
        if enabled {
            assert_eq!(result.unwrap().skipped_dispatches, 1);
            assert_eq!(read(&runtime, &pages, 1, LABEL, 4), 0x1234u32.to_le_bytes());
            assert_eq!(
                read(&runtime, &pages, 1, LABEL + 4, 4),
                0x5678u32.to_le_bytes()
            );
            assert_eq!(
                read(&runtime, &pages, 1, LABEL + 8, 8),
                0x123456789u64.to_le_bytes()
            );
            assert_eq!(runtime.state(1).unwrap().instances, Some(7));
            assert!(capture
                .events
                .iter()
                .any(|e| matches!(e, Event::SubmitComplete { .. })));
            let summary = runtime.inventory.as_ref().unwrap().summary();
            assert_eq!(summary["skipped"]["total"], 1);
            assert_eq!(summary["published_labels"], 3);
        } else {
            assert!(matches!(result, Err(Fault::BadPacket { .. })));
            assert_eq!(read(&runtime, &pages, 1, LABEL, 16), vec![0xa5; 16]);
            assert!(labels(&capture).is_empty());
        }
    }
}

#[test]
fn discovery_deduplicates_across_packets_and_submits_with_ordered_shader_detail() {
    let code = 0x800000u64;
    let words = [
        packet(op::SET_SH_REG, &[0x20c, (code >> 8) as u32, 0]),
        packet(op::SET_SH_REG, &[0x212, 0, 0]),
        packet(op::DISPATCH_DIRECT, &[1, 1, 1, 1]),
        packet(op::DISPATCH_DIRECT, &[1, 1, 1, 1]),
        write(LABEL, 0x500, &[9]),
    ]
    .concat();
    let (mut runtime, mut pages, submit) = setup(&words);
    pages.insert(9, 0x6000, to_bytes(&[0xbf810000])).unwrap(); // authored s_endpgm
    runtime
        .device
        .mappings
        .map(1, map(code, 4, GPU_READ, 0x6000))
        .unwrap();
    discovery(&mut runtime);
    for _ in 0..2 {
        runtime
            .submit(&submit, &mut pages, &mut Time(0), &mut Capture::default())
            .unwrap();
    }
    let summary = runtime.inventory.as_ref().unwrap().summary();
    let records = summary["skipped"]["records"].as_array().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["count"], 4);
    let signature = &records[0]["signature"];
    assert_eq!(signature["operation"], "dispatch");
    assert!(signature["registers"]
        .as_array()
        .unwrap()
        .contains(&serde_json::json!([0x2e0c, code >> 8])));
    assert!(signature["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["kind"] == "shader_instruction"
            && r["shader_address"] == code
            && r["offset_dw"] == 0));
}

#[test]
fn discovery_refused_draw_and_unknown_packet_continue_without_a_gpu_device() {
    let words = [
        packet(op::NUM_INSTANCES, &[1]),
        packet(op::DRAW_INDEX_AUTO, &[3, 2]),
        packet(0xfe, &[0]),
        write(LABEL, 0x500, &[9]),
    ]
    .concat();
    let (mut runtime, mut pages, submit) = setup(&words);
    runtime.lane.draws = Some(draw::DrawEngine::default());
    discovery(&mut runtime);
    runtime
        .submit(&submit, &mut pages, &mut Time(0), &mut Capture::default())
        .unwrap();
    assert_eq!(read(&runtime, &pages, 1, LABEL, 4), 9u32.to_le_bytes());
    let summary = runtime.inventory.as_ref().unwrap().summary();
    assert_eq!(summary["skipped"]["total"], 2);
    assert!(summary["skipped"]["records"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["signature"]["operation"] == "draw"));
}

#[test]
fn discovery_skips_refused_eos_and_event_write_forms_but_keeps_admitted_ones() {
    // EOS data_sel=1 needs GDS; EVENT_WRITE 0x3f is outside the admitted
    // event table. The scalar EOS and the CS partial flush still execute.
    let words = [
        eos(LABEL, 0x62f, 1, 0x0002_0003),
        packet(op::EVENT_WRITE, &[0x3f]),
        packet(op::EVENT_WRITE, &[0x407]),
        eos(LABEL + 4, 0x630, 2, 0x5678),
        write(LABEL, 0x500, &[9]),
    ]
    .concat();
    for enabled in [false, true] {
        let (mut runtime, mut pages, submit) = setup(&words);
        if enabled {
            discovery(&mut runtime);
        }
        let mut capture = Capture::default();
        let result = runtime.submit(&submit, &mut pages, &mut Time(0), &mut capture);
        if !enabled {
            assert!(matches!(result, Err(Fault::BadPacket { .. })));
            assert!(labels(&capture).is_empty());
            continue;
        }
        result.unwrap();
        assert_eq!(read(&runtime, &pages, 1, LABEL, 4), 9u32.to_le_bytes());
        assert_eq!(
            read(&runtime, &pages, 1, LABEL + 4, 4),
            0x5678u32.to_le_bytes()
        );
        let actions: Vec<_> = capture.logs.iter().map(|l| l.action).collect();
        assert_eq!(
            actions,
            [
                "discovery_skipped",
                "discovery_skipped",
                "event_write_barrier",
                "eos",
                "write_data"
            ]
        );
        let summary = runtime.inventory.as_ref().unwrap().summary();
        assert_eq!(summary["skipped"]["total"], 2);
    }
}

#[test]
fn discovery_never_swallows_memory_faults_or_capacity_overflows() {
    let prefix = packet(0xfe, &[0]);
    for (name, tail) in [
        ("unmapped_write", write(0xdead0000, 0x500, &[1])),
        ("unmapped_ib", jump(0xdead0000, 4, false, false)),
        (
            "wait_timeout",
            packet(
                op::WAIT_REG_MEM,
                &[0x13, LABEL as u32, (LABEL >> 32) as u32, 1, !0, 0],
            ),
        ),
        ("unwritable_write", write(IB, 0x500, &[1])),
        (
            "unmapped_read",
            packet(op::WAIT_REG_MEM, &[0x13, 0xdead0000, 0, 1, !0, 0]),
        ),
        (
            "ce_overflow",
            packet(
                op::WRITE_CONST_RAM,
                &[(executor::CE_RAM_BYTES - 4) as u32, 1, 2],
            ),
        ),
        ("label_overflow", write(LABEL, 0x500, &[1])),
        ("dword_overflow", write(LABEL, 0x500, &[1])),
    ] {
        let (mut runtime, mut pages, submit) =
            setup(&[prefix.clone(), tail, write(LABEL + 4, 0x500, &[99])].concat());
        discovery(&mut runtime);
        if name == "label_overflow" {
            runtime.limits.max_labels = 0;
        }
        if name == "dword_overflow" {
            runtime.limits.max_dwords = 1;
        }
        let mut capture = Capture::default();
        let fault = runtime
            .submit(&submit, &mut pages, &mut Time(0), &mut capture)
            .unwrap_err();
        if name.starts_with("unmapped_") || name == "unwritable_write" {
            assert!(matches!(fault, Fault::BadAddress { .. }), "{name}: {fault}");
        } else if name == "wait_timeout" {
            // Unsatisfied waits are their own fault class (S35 batch 11).
            assert!(
                matches!(fault, Fault::UnsatisfiedWait { .. }),
                "{name}: {fault}"
            );
        } else {
            assert!(matches!(fault, Fault::BadPacket { .. }), "{name}: {fault}");
        }
        assert_eq!(
            runtime.inventory.as_ref().unwrap().summary()["skipped"]["total"],
            if name == "dword_overflow" { 0 } else { 1 },
            "{name}"
        );
        assert_eq!(
            read(&runtime, &pages, 1, LABEL + 4, 4),
            vec![0xa5; 4],
            "{name}"
        );
        assert!(
            !capture
                .events
                .iter()
                .any(|e| matches!(e, Event::SubmitComplete { .. })),
            "{name}"
        );
    }
}

#[test]
fn discovery_refused_indirect_buffer_skips_call_and_preserves_caller_suffix() {
    let mut refused = jump(0xdead0000, 4, false, false);
    refused[3] |= 1 << 21; // PRE_ENA remains unsupported; never authorize target read.
    let (mut runtime, mut pages, submit) = setup(&[refused, write(LABEL, 0x500, &[9])].concat());
    discovery(&mut runtime);
    runtime
        .submit(&submit, &mut pages, &mut Time(0), &mut Capture::default())
        .unwrap();
    assert_eq!(read(&runtime, &pages, 1, LABEL, 4), 9u32.to_le_bytes());
}

#[test]
fn discovery_vmid_ib_still_requires_the_submit_context_mapping() {
    let mut ib = jump(0xdead0000, 4, false, false);
    ib[3] |= 0x0180_0000;
    let (mut runtime, mut pages, submit) = setup(&[ib, write(LABEL, 0x500, &[9])].concat());
    discovery(&mut runtime);
    // VMID is ignored metadata; it cannot bypass MAP permission/address faults.
    let error = runtime
        .submit(&submit, &mut pages, &mut Time(0), &mut Capture::default())
        .unwrap_err();
    assert!(matches!(error, Fault::BadAddress { .. }));
    assert_eq!(read(&runtime, &pages, 1, LABEL, 4), vec![0xa5; 4]);
}
