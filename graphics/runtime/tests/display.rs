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
    }
}
#[test]
fn tick_pacing_modes_blank_and_negative_repeated_arguments() {
    let mut r = Runtime::default();
    r.create(7).unwrap();
    r.register(7, reg(1, 0)).unwrap();
    let mut t = Time::default();
    let mut e = Events::default();
    for mode in [1, 2, 4, 5, 6] {
        r.flip(7, flip(1, 0, mode, u64::MAX, 0), &mut t, &mut e)
            .unwrap();
    }
    assert_eq!(
        t.waits,
        vec![16_683_334, 33_366_667, 50_050_000, 66_733_334, 83_416_667]
    );
    r.flip(7, flip(1, u32::MAX, 3, u64::MAX, 0), &mut t, &mut e)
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
        assert!(r.flip(ctx, f, &mut t, &mut e).is_err());
    }
    assert!(e.0.is_empty());
    assert!(t.waits.is_empty());
    r.destroy(1).unwrap();
    r.create(1).unwrap();
    assert!(r.flip(1, flip(0, 0, 1, 0, 0), &mut t, &mut e).is_err());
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
    r.flip(ctx, flip(1, 0, 1, 123, id), &mut t, &mut e).unwrap();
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
        .flip(ctx, flip(1, u32::MAX, 1, 0, id), &mut t, &mut e)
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
        .flip(2, flip(0, 0, 3, 1, 1), &mut clock, &mut events)
        .is_err());
    opgpu_runtime::Backing::write(&mut pages, 9, 0, &to_bytes(&[PKT3_NOP_PAD])).unwrap();
    submit.submit_id = 2;
    runtime
        .submit(&submit, &mut pages, &mut clock, &mut events)
        .unwrap();
    runtime
        .flip(2, flip(0, 0, 3, 2, 2), &mut clock, &mut events)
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
