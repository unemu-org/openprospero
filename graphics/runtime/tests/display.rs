// SPDX-License-Identifier: BSD-2-Clause
use opgpu_runtime::{
    clock::Clock,
    display::{Flip, Registration},
    dump, fixture, Event, Fault, Log, PageImages, Runtime, Sink,
};
#[derive(Default)]
struct Time {
    ns: u128,
    waits: Vec<u128>,
}
impl Clock for Time {
    fn elapsed_ns(&mut self) -> u128 {
        self.ns
    }
    fn wait_until_ns(&mut self, n: u128) -> Result<(), Fault> {
        self.waits.push(n);
        self.ns = n;
        Ok(())
    }
}
#[derive(Default)]
struct Events(Vec<Event>);
impl Sink for Events {
    fn event(&mut self, e: Event) {
        self.0.push(e);
    }
    fn log(&mut self, _: Log) {}
}
fn reg(port: u32, index: u32) -> Registration {
    Registration {
        videoout: port,
        index,
        va: 0x200000000,
        width: 1920,
        height: 1080,
        pitch: 1920,
        format: 0x80000000,
        tiling: 0,
    }
}
fn flip(port: u32, index: u32, mode: u32, argument: u64, submit_id: u64) -> Flip {
    Flip {
        videoout: port,
        index,
        mode,
        argument,
        submit_id,
        labels: None,
    }
}
#[test]
fn tick_pacing_modes_blank_and_negative_repeated_arguments() {
    let mut r = Runtime::default();
    let mut p = PageImages::default();
    r.create(7).unwrap();
    r.register(7, reg(1, 0)).unwrap();
    let mut t = Time::default();
    let mut e = Events::default();
    for mode in [1, 2, 4, 5, 6] {
        r.flip(7, flip(1, 0, mode, u64::MAX, 0), &mut p, &mut t, &mut e)
            .unwrap();
    }
    assert_eq!(
        t.waits,
        vec![16_683_334, 33_366_667, 50_050_000, 66_733_334, 83_416_667]
    );
    r.flip(7, flip(1, u32::MAX, 3, u64::MAX, 0), &mut p, &mut t, &mut e)
        .unwrap();
    assert_eq!(t.waits.len(), 5);
    assert_eq!(
        e.0.last(),
        Some(&Event::FlipDone {
            ctx: 7,
            videoout: 1,
            buffer_index: u32::MAX,
            flip_arg: u64::MAX
        })
    );
}
#[test]
fn registration_context_port_and_dependency_isolation() {
    let mut r = Runtime::default();
    let mut p = PageImages::default();
    r.create(1).unwrap();
    r.create(2).unwrap();
    r.register(1, reg(0, 0)).unwrap();
    let mut t = Time::default();
    let mut e = Events::default();
    for (ctx, f) in [
        (2, flip(0, 0, 1, 0, 0)),
        (1, flip(1, 0, 1, 0, 0)),
        (1, flip(0, 1, 1, 0, 0)),
        (1, flip(0, 0, 0, 0, 0)),
        (1, flip(0, 0, 7, 0, 0)),
        (1, flip(0, 0, 1, 0, 1)),
    ] {
        assert!(r.flip(ctx, f, &mut p, &mut t, &mut e).is_err());
    }
    assert!(e.0.is_empty());
    assert!(t.waits.is_empty());
    r.destroy(1).unwrap();
    r.create(1).unwrap();
    assert!(r
        .flip(1, flip(0, 0, 1, 0, 0), &mut p, &mut t, &mut e)
        .is_err());
}
#[test]
fn write_label_complete_then_dependent_flip_and_no_label_reset() {
    let mut r = Runtime::default();
    let mut p = PageImages::default();
    let mut t = Time::default();
    let mut e = Events::default();
    fixture::synthetic()
        .replay(&mut r, &mut p, &mut t, &mut e)
        .unwrap();
    // Fixture context 7; six writes include the interrupting timestamp label.
    let (ctx, id) = match e.0.last().unwrap() {
        Event::SubmitComplete { ctx, submit_id } => (*ctx, *submit_id),
        _ => panic!(),
    };
    r.register(ctx, reg(1, 0)).unwrap();
    r.flip(ctx, flip(1, 0, 1, 123, id), &mut p, &mut t, &mut e)
        .unwrap();
    assert!(matches!(e.0[e.0.len() - 2], Event::SubmitComplete { .. }));
    assert!(e.0[..e.0.len() - 2]
        .iter()
        .all(|x| matches!(x, Event::Label { .. })));
    let frame = dump::event_message(e.0.last().unwrap(), 9);
    assert_eq!(frame.len(), 36);
    assert_eq!(&frame[6..8], &0x52u16.to_le_bytes());
    assert_eq!(&frame[28..36], &123u64.to_le_bytes());
    // Destroying/exec cannot carry a completed dependency into a new image.
    r.destroy(ctx).unwrap();
    r.create(ctx).unwrap();
    assert!(r
        .flip(ctx, flip(1, u32::MAX, 1, 0, id), &mut p, &mut t, &mut e)
        .is_err());
}
#[test]
fn exact_display_wire_lengths_and_error_has_no_completion() {
    let mut r = Runtime::default();
    r.create(1).unwrap();
    let mut p = PageImages::default();
    let mut t = Time::default();
    let mut e = Events::default();
    let mut b = 1u32.to_le_bytes().to_vec();
    b.extend(0u32.to_le_bytes());
    b.extend(u32::MAX.to_le_bytes());
    b.extend(1u32.to_le_bytes());
    b.extend(9u64.to_le_bytes());
    b.extend(0u64.to_le_bytes());
    let frame = dump::message(0x31, 8, &b);
    let mut long = frame.clone();
    long.push(0);
    assert!(dump::execute_message(&mut r, &mut p, &long, &mut t, &mut e).is_err());
    assert!(e.0.is_empty());
    dump::execute_message(&mut r, &mut p, &frame, &mut t, &mut e).unwrap();
    assert_eq!(
        e.0,
        vec![Event::FlipDone {
            ctx: 1,
            videoout: 0,
            buffer_index: u32::MAX,
            flip_arg: 9
        }]
    );
}

#[test]
fn malformed_submit_reports_error_and_same_context_can_submit_and_flip_again() {
    use opgpu_pm4::{
        header::{pkt3, PKT3_NOP_PAD},
        opcode,
        words::to_bytes,
    };
    use opgpu_runtime::{Ib, Map, Submit, GPU_READ, GPU_WRITE};
    let mut runtime = Runtime::default();
    runtime.create(2).unwrap();
    runtime.register(2, reg(0, 0)).unwrap();
    let mut pages = PageImages::default();
    let va = 0x200000;
    pages
        .insert(9, 0, to_bytes(&[pkt3(opcode::WRITE_DATA, 3, false)]))
        .unwrap();
    runtime
        .device
        .mappings
        .map(
            2,
            Map {
                va,
                size: 4,
                attr: GPU_READ | GPU_WRITE,
                backing: 9,
                backing_offset: 0,
            },
        )
        .unwrap();
    let mut submit = Submit {
        ctx: 2,
        queue: 0,
        submit_id: 1,
        flip_token: 0,
        flags: 0,
        ibs: vec![Ib {
            va,
            dwords: 1,
            kind: 0,
        }],
    };
    let mut clock = Time::default();
    let mut events = Events::default();
    assert!(matches!(
        runtime.submit(&submit, &mut pages, &mut clock, &mut events),
        Err(Fault::BadPacket { .. })
    ));
    assert!(matches!(
        events.0.as_slice(),
        [Event::Error {
            ctx: 2,
            submit_id: 1,
            ..
        }]
    ));
    assert!(runtime.state(2).is_some());
    assert!(runtime
        .flip(2, flip(0, 0, 3, 1, 1), &mut pages, &mut clock, &mut events)
        .is_err());
    opgpu_runtime::Backing::write(&mut pages, 9, 0, &to_bytes(&[PKT3_NOP_PAD])).unwrap();
    submit.submit_id = 2;
    runtime
        .submit(&submit, &mut pages, &mut clock, &mut events)
        .unwrap();
    runtime
        .flip(2, flip(0, 0, 3, 2, 2), &mut pages, &mut clock, &mut events)
        .unwrap();
    assert!(matches!(
        events.0.as_slice(),
        [
            Event::Error { .. },
            Event::SubmitComplete {
                ctx: 2,
                submit_id: 2
            },
            Event::FlipDone {
                ctx: 2,
                buffer_index: 0,
                flip_arg: 2,
                ..
            }
        ]
    ));
}

// Label bindings travel with FLIP, independent of surface registration/MAP kind.
const LABEL_BASE: u64 = 0x20000a0;
fn bound_flip(port: u32, index: u32, base: u64) -> Flip {
    Flip {
        labels: Some(opgpu_runtime::display::LabelBinding { base, slots: 16 }),
        ..flip(port, index, 3, 0, 0)
    }
}
fn label_map(r: &mut Runtime, p: &mut PageImages, ctx: u32, base: u64, backing: u32) {
    use opgpu_runtime::{Map, GPU_READ, GPU_WRITE};
    p.insert(backing, 0, vec![0; 128]).unwrap();
    r.device
        .mappings
        .map(
            ctx,
            Map {
                va: base,
                size: 128,
                attr: GPU_READ | GPU_WRITE,
                backing,
                backing_offset: 0,
            },
        )
        .unwrap();
}
fn put_label(p: &mut PageImages, backing: u32, index: u32, value: u64) {
    opgpu_runtime::Backing::write(p, backing, u64::from(index) * 8, &value.to_le_bytes()).unwrap();
}
fn get_label(p: &PageImages, backing: u32, index: u32) -> u64 {
    let mut bytes = [0; 8];
    opgpu_runtime::Backing::read(p, backing, u64::from(index) * 8, &mut bytes).unwrap();
    u64::from_le_bytes(bytes)
}
#[test]
fn two_and_three_buffer_rotation_releases_only_other_previously_flipped_slots() {
    for sequence in [&[0, 15, 0, 15][..], &[0, 1, 15, 0, 1, 15][..]] {
        let mut r = Runtime::default();
        r.create(7).unwrap();
        let mut p = PageImages::default();
        label_map(&mut r, &mut p, 7, LABEL_BASE, 10);
        for index in [0, 1, 15] {
            r.register(7, reg(1, index)).unwrap();
        }
        // Even a registered buffer is untouched until this port flips it.
        put_label(&mut p, 10, 1, 0xfeedfacecafebeef);
        put_label(&mut p, 10, 14, 0x123456789abcdef0);
        let mut seen = Vec::new();
        let mut expected_releases = 0;
        let mut e = Events::default();
        for &index in sequence {
            // Full width publication makes a partial (32-bit) clear detectable.
            put_label(&mut p, 10, index, 0x1234567800000001);
            r.flip(
                7,
                bound_flip(1, index, LABEL_BASE),
                &mut p,
                &mut Time::default(),
                &mut e,
            )
            .unwrap();
            assert_eq!(get_label(&p, 10, index), 0x1234567800000001);
            for &other in &seen {
                if other != index {
                    assert_eq!(get_label(&p, 10, other), 0);
                    expected_releases += 1;
                }
            }
            if !seen.contains(&index) {
                seen.push(index);
            }
            assert_eq!(get_label(&p, 10, 14), 0x123456789abcdef0);
            if !seen.contains(&1) {
                assert_eq!(get_label(&p, 10, 1), 0xfeedfacecafebeef);
            }
            assert!(
                matches!(e.0.last(), Some(Event::FlipDone { buffer_index, .. }) if *buffer_index == index)
            );
        }
        assert_eq!(
            r.flip_label_stats(),
            opgpu_runtime::display::LabelStats {
                released: expected_releases,
                skipped: 0,
            }
        );
    }
}
#[test]
fn flip_label_bindings_isolate_ports_and_processes_even_at_the_same_va() {
    let mut r = Runtime::default();
    let mut p = PageImages::default();
    for ctx in [7, 8] {
        r.create(ctx).unwrap();
        label_map(&mut r, &mut p, ctx, LABEL_BASE, ctx);
        for port in [0, 1] {
            for index in [0, 1] {
                r.register(ctx, reg(port, index)).unwrap();
            }
        }
    }
    label_map(&mut r, &mut p, 7, LABEL_BASE + 0x1000, 9);
    let mut t = Time::default();
    let mut e = Events::default();
    for (ctx, port, base, backing) in [
        (7, 0, LABEL_BASE, 7),
        (7, 1, LABEL_BASE + 0x1000, 9),
        (8, 0, LABEL_BASE, 8),
    ] {
        put_label(&mut p, backing, 0, 1);
        r.flip(ctx, bound_flip(port, 0, base), &mut p, &mut t, &mut e)
            .unwrap();
    }
    put_label(&mut p, 7, 1, 1);
    r.flip(7, bound_flip(0, 1, LABEL_BASE), &mut p, &mut t, &mut e)
        .unwrap();
    assert_eq!(get_label(&p, 7, 0), 0);
    assert_eq!(get_label(&p, 9, 0), 1);
    assert_eq!(get_label(&p, 8, 0), 1);
    // Flipping the other port also cannot clear the first port's current label.
    r.flip(
        7,
        bound_flip(1, 1, LABEL_BASE + 0x1000),
        &mut p,
        &mut t,
        &mut e,
    )
    .unwrap();
    assert_eq!(get_label(&p, 9, 0), 0);
    assert_eq!(get_label(&p, 7, 1), 1);
    assert_eq!(get_label(&p, 8, 0), 1);
}
#[test]
fn unavailable_revoked_and_protected_labels_are_counted_without_fault_or_partial_store() {
    use opgpu_runtime::{Map, GPU_READ, GPU_WRITE};
    // Revocation, protection, a partial slot, and an unavailable backing each
    // refuse the entire scalar; FlipDone still occurs, with no Error or Label.
    for case in 0..5 {
        let mut r = Runtime::default();
        r.create(7).unwrap();
        let mut p = PageImages::default();
        label_map(&mut r, &mut p, 7, LABEL_BASE, 10);
        r.register(7, reg(0, 0)).unwrap();
        r.register(7, reg(0, 1)).unwrap();
        put_label(&mut p, 10, 0, 0x1234567800000001);
        let mut e = Events::default();
        let mut t = Time::default();
        r.flip(7, bound_flip(0, 0, LABEL_BASE), &mut p, &mut t, &mut e)
            .unwrap();
        match case {
            0 => r.device.mappings.unmap(7, LABEL_BASE, 128).unwrap(),
            1 => r.device.mappings.attr(7, LABEL_BASE, 8, GPU_READ).unwrap(),
            2 => r.device.mappings.unmap(7, LABEL_BASE + 4, 4).unwrap(),
            3 => {
                r.device.mappings.unmap(7, LABEL_BASE, 128).unwrap();
                r.device
                    .mappings
                    .map(
                        7,
                        Map {
                            va: LABEL_BASE,
                            size: 128,
                            attr: GPU_READ | GPU_WRITE,
                            backing: 99,
                            backing_offset: 0,
                        },
                    )
                    .unwrap();
            }
            // No GPU_WRITE on the high half must not clear the low half.
            _ => r
                .device
                .mappings
                .attr(7, LABEL_BASE + 4, 4, GPU_READ)
                .unwrap(),
        }
        r.flip(7, bound_flip(0, 1, LABEL_BASE), &mut p, &mut t, &mut e)
            .unwrap();
        assert_eq!(get_label(&p, 10, 0), 0x1234567800000001);
        assert_eq!(
            r.flip_label_stats(),
            opgpu_runtime::display::LabelStats {
                released: 0,
                skipped: 1
            }
        );
        assert_eq!(e.0.len(), 2);
        assert!(e.0.iter().all(|e| matches!(e, Event::FlipDone { .. })));
    }
}
#[test]
fn label_publications_retire_with_binding_buffer_and_context() {
    for retirement in 0..3 {
        let mut r = Runtime::default();
        r.create(7).unwrap();
        let mut p = PageImages::default();
        label_map(&mut r, &mut p, 7, LABEL_BASE, 10);
        label_map(&mut r, &mut p, 7, LABEL_BASE + 0x1000, 11);
        r.register(7, reg(0, 0)).unwrap();
        r.register(7, reg(0, 1)).unwrap();
        let mut e = Events::default();
        let mut t = Time::default();
        r.flip(7, bound_flip(0, 0, LABEL_BASE), &mut p, &mut t, &mut e)
            .unwrap();
        put_label(&mut p, 10, 0, 1);
        put_label(&mut p, 11, 0, 1);
        let base = match retirement {
            0 => LABEL_BASE + 0x1000,
            1 => {
                r.unregister(7, 0, 0).unwrap();
                LABEL_BASE
            }
            _ => {
                r.destroy(7).unwrap();
                r.create(7).unwrap();
                r.device
                    .mappings
                    .map(
                        7,
                        opgpu_runtime::Map {
                            va: LABEL_BASE,
                            size: 128,
                            attr: opgpu_runtime::GPU_WRITE,
                            backing: 10,
                            backing_offset: 0,
                        },
                    )
                    .unwrap();
                r.register(7, reg(0, 1)).unwrap();
                LABEL_BASE
            }
        };
        r.flip(7, bound_flip(0, 1, base), &mut p, &mut t, &mut e)
            .unwrap();
        assert_eq!(get_label(&p, 10, 0), 1);
        assert_eq!(get_label(&p, 11, 0), 1);
        assert_eq!(r.flip_label_stats().released, 0);
    }
}
#[test]
fn flip_wire_optional_label_tail_and_malformed_bindings() {
    let mut r = Runtime::default();
    r.create(7).unwrap();
    r.register(7, reg(1, 0)).unwrap();
    r.register(7, reg(1, 15)).unwrap();
    let mut p = PageImages::default();
    label_map(&mut r, &mut p, 7, LABEL_BASE, 10);
    let mut e = Events::default();
    let mut t = Time::default();
    let body = |index: u32, base: u64, slots: u32, reserved: u32| {
        let mut b = Vec::new();
        for v in [7u32, 1, index, 3] {
            b.extend(v.to_le_bytes());
        }
        b.extend(0u64.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        b.extend(base.to_le_bytes());
        b.extend(slots.to_le_bytes());
        b.extend(reserved.to_le_bytes());
        b
    };
    for (base, slots, reserved) in [
        (LABEL_BASE, 17, 0),
        (LABEL_BASE + 1, 16, 0),
        (LABEL_BASE, 0, 0),
        (0, 16, 0),
        (LABEL_BASE, 16, 1),
        (u64::MAX - 7, 16, 0),
        (LABEL_BASE, 15, 0),
    ] {
        let b = body(15, base, slots, reserved);
        assert!(
            dump::execute_message(&mut r, &mut p, &dump::message(0x31, 1, &b), &mut t, &mut e)
                .is_err()
        );
    }
    let b = body(0, LABEL_BASE, 16, 0);
    for len in [33, 36, 40, 44, 47] {
        assert!(dump::execute_message(
            &mut r,
            &mut p,
            &dump::message(0x31, 1, &b[..len]),
            &mut t,
            &mut e
        )
        .is_err());
    }
    assert!(e.0.is_empty());
    put_label(&mut p, 10, 0, 1);
    for index in [0, 15] {
        let b = body(index, LABEL_BASE, 16, 0);
        dump::execute_message(&mut r, &mut p, &dump::message(0x31, 1, &b), &mut t, &mut e).unwrap();
    }
    assert_eq!(get_label(&p, 10, 0), 0);
    assert_eq!(r.flip_label_stats().released, 1);
    // Old messages and explicit absent bindings stay valid and do no stores.
    put_label(&mut p, 10, 0, 1);
    for b in [
        body(15, 0, 0, 0),
        body(15, LABEL_BASE, 16, 0)[..32].to_vec(),
    ] {
        dump::execute_message(&mut r, &mut p, &dump::message(0x31, 1, &b), &mut t, &mut e).unwrap();
        assert_eq!(get_label(&p, 10, 0), 1);
    }
}
