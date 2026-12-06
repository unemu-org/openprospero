// SPDX-License-Identifier: BSD-2-Clause
fn blank(ctx: u32, seq: u32, mode: u32, argument: u64, dependency: u64) -> Vec<u8> {
    let mut body = Vec::new();
    for value in [ctx, 2, u32::MAX, mode] {
        body.extend(value.to_le_bytes());
    }
    body.extend(argument.to_le_bytes());
    body.extend(dependency.to_le_bytes());
    dump::message(0x31, seq, &body)
}
fn command_on_ring(ram: &GuestRam, head: u16, bytes: &[u8]) {
    let address = 0x20000 + u64::from(head) * 0x1000;
    ram.write(address, bytes).unwrap();
    post(ram, head, address, bytes.len() as u32, false);
}
fn finish(s: &mut Session<Time>, ram: &GuestRam, q: &mut Queue) {
    s.display.hold(false);
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !s.flips.is_empty() {
        assert!(std::time::Instant::now() < limit, "display did not retire");
        s.process(ram, q);
        std::thread::yield_now();
    }
}
#[test]
fn pending_flip_gates_its_context_while_another_submits_and_controls_finish() {
    let (ram, mut s, submit) = prepared();
    let seq = Header::parse(&submit).unwrap().seq;
    s.runtime.create(8).unwrap();
    s.display.hold(true);
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &blank(1, seq, 1, u64::MAX, 0));
    // An error is still an event and must follow this context's FLIP_DONE.
    let error = dump::message(
        0x41,
        seq + 1,
        &[1u32.to_le_bytes(), 4u32.to_le_bytes(), 0u32.to_le_bytes()].concat(),
    );
    command_on_ring(&ram, 1, &error);
    // The younger independent context must pass the blocked command.
    let control = dump::message(
        0x41,
        seq + 2,
        &[8u32.to_le_bytes(), 0u32.to_le_bytes(), 0u32.to_le_bytes()].concat(),
    );
    command_on_ring(&ram, 2, &control);
    // Use context 8 with an empty padded packet on a separate mapping.
    let va = 0x400000;
    ram.write(0x80000, &opgpu_pm4::header::PKT3_NOP_PAD.to_le_bytes())
        .unwrap();
    s.runtime
        .device
        .mappings
        .map(
            8,
            crate::Map {
                va,
                size: 4,
                attr: crate::GPU_READ,
                backing: 0,
                backing_offset: 0x80000,
            },
        )
        .unwrap();
    let other_submit = dump::submit_message(
        &crate::Submit {
            ctx: 8,
            queue: 0,
            submit_id: 90,
            flip_token: 0,
            flags: 0,
            ibs: vec![crate::Ib {
                va,
                dwords: 1,
                kind: 0,
            }],
        },
        seq + 3,
    );
    command_on_ring(&ram, 3, &other_submit);
    post(&ram, 4, 0x50000, 44, true);
    post(&ram, 5, 0x51000, 44, true);
    post(&ram, 6, 0x52000, 44, true);
    s.process(&ram, &mut q);
    assert!(s.flips.contains_key(&1));
    assert_eq!(s.commands.len(), 1);
    assert_eq!(u16at(&ram, 0x50006), 0x51);
    assert_eq!(u32at(&ram, 0x50010), 8);
    assert_eq!(s.diagnostics.submits, 1);
    assert_eq!(q.used_idx, 3); // independent control, submit event, submit head
    finish(&mut s, &ram, &mut q);
    assert_eq!(u16at(&ram, 0x51006), 0x52);
    assert_eq!(u32at(&ram, 0x51010), 1);
    assert_eq!(u32at(&ram, 0x51014), 2);
    assert_eq!(u32at(&ram, 0x51018), u32::MAX);
    let mut arg = [0; 8];
    ram.read(0x5101c, &mut arg).unwrap();
    assert_eq!(u64::from_le_bytes(arg), u64::MAX);
    assert_eq!(u16at(&ram, 0x52006), 0x5f);
    assert!(s.commands.is_empty());
    assert_eq!(q.used_idx, 7);
    assert_eq!(s.diagnostics.display_flips, 1);
}
#[test]
fn pending_flip_replay_runs_once_and_its_head_follows_the_event_even_without_rx() {
    let (ram, mut s, submit) = prepared();
    let seq = Header::parse(&submit).unwrap().seq;
    let bytes = blank(1, seq, 3, 44, 0);
    s.display.hold(true);
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &bytes);
    command_on_ring(&ram, 1, &bytes);
    s.process(&ram, &mut q);
    assert_eq!(s.flips.len(), 1);
    assert_eq!(s.commands.len(), 1);
    assert_eq!(q.used_idx, 0);
    finish(&mut s, &ram, &mut q);
    assert_eq!(s.pending.len(), 1);
    assert_eq!(q.used_idx, 0);
    // Short receive retains both the frame and command head.
    post(&ram, 2, 0x50000, 35, true);
    s.process(&ram, &mut q);
    assert_eq!(q.used_idx, 1);
    assert_eq!(s.pending.len(), 1);
    post(&ram, 3, 0x51000, 36, true);
    post(&ram, 4, 0x52000, 36, true);
    s.process(&ram, &mut q);
    let mut first = [0; 36];
    let mut replay = [0; 36];
    ram.read(0x51000, &mut first).unwrap();
    ram.read(0x52000, &mut replay).unwrap();
    assert_eq!(first, replay);
    assert_eq!(s.diagnostics.display_flips, 1);
    assert_eq!(s.event_seq, 1);
    assert_eq!(q.used_idx, 5);
}
#[test]
fn reset_and_drop_cancel_a_pending_flip_without_publication() {
    for reset in [true, false] {
        let (ram, mut s, submit) = prepared();
        let seq = Header::parse(&submit).unwrap().seq;
        s.display.hold(true);
        let mut q = queue(&ram);
        command_on_ring(&ram, 0, &blank(1, seq, 1, 44, 0));
        s.process(&ram, &mut q);
        assert_eq!(s.flips.len(), 1);
        if reset {
            s.reset();
            s.display.hold(false);
            s.process(&ram, &mut q);
            assert!(s.flips.is_empty());
            assert!(s.pending.is_empty());
            assert_eq!(s.event_seq, 0);
        } else {
            drop(s);
        }
        assert_eq!(q.used_idx, 0);
    }
}
#[test]
fn stop_memory_replacement_and_resume_preserve_the_flip_and_use_current_ram() {
    let (ram, mut s, submit) = prepared();
    let seq = Header::parse(&submit).unwrap().seq;
    s.display.hold(true);
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &blank(1, seq, 1, 44, 0));
    s.process(&ram, &mut q);
    s.stopped();
    s.memory_changed();
    let replacement = super::ram();
    let mut ring = vec![0; 0x4000];
    ram.read(0, &mut ring).unwrap();
    replacement.write(0, &ring).unwrap();
    let mut q = queue(&replacement);
    post(&replacement, 1, 0x50000, 36, true);
    finish(&mut s, &replacement, &mut q);
    assert_eq!(u16at(&replacement, 0x50006), 0x52);
    assert_eq!(u16at(&ram, 0x50006), 0);
    assert_eq!(s.diagnostics.display_flips, 1);
}
#[test]
fn dependent_flip_rejects_uncompleted_submit_and_destroy_waits_for_flip() {
    let (ram, mut s, submit) = prepared();
    let seq = Header::parse(&submit).unwrap().seq;
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &blank(1, seq, 1, 44, 123));
    post(&ram, 1, 0x50000, 36, true);
    s.process(&ram, &mut q);
    assert!(s.flips.is_empty());
    assert_eq!(u16at(&ram, 0x50006), 0x5f);
    s.display.hold(true);
    command_on_ring(&ram, 2, &blank(1, seq + 1, 1, 44, 0));
    command_on_ring(&ram, 3, &dump::message(0x11, seq + 2, &1u32.to_le_bytes()));
    post(&ram, 4, 0x51000, 36, true);
    s.process(&ram, &mut q);
    assert!(s.runtime.state(1).is_some());
    finish(&mut s, &ram, &mut q);
    assert_eq!(u16at(&ram, 0x51006), 0x52);
    assert!(s.runtime.state(1).is_none());
}
#[derive(Clone)]
struct DisplayTime(crate::display_scheduler::TestClock);
impl Clock for DisplayTime {
    fn elapsed_ns(&mut self) -> u128 {
        1_000_000 + self.0.elapsed().as_nanos()
    }
    fn wait_until_ns(&mut self, _: u128) -> Result<(), Fault> {
        panic!("live display must never wait on the execution clock");
    }
}
fn timed() -> (
    GuestRam,
    Session<DisplayTime>,
    crate::display_scheduler::TestClock,
    u32,
) {
    let ram = ram();
    let mut scheduler = crate::display_scheduler::Scheduler::new();
    let time = scheduler.manual_clock();
    let mut s = Session::new(DisplayTime(time.clone()));
    s.display = scheduler;
    s.runtime.create(1).unwrap();
    (ram, s, time, 1)
}
fn settle<C: Clock + Send>(s: &mut Session<C>, ram: &GuestRam, q: &mut Queue) {
    s.display.settle();
    s.process(ram, q);
}
fn tail_fixture() -> (
    GuestRam,
    Session<DisplayTime>,
    crate::display_scheduler::TestClock,
) {
    let (ram, mut s, time, _) = timed();
    s.runtime.create(8).unwrap();
    for ctx in [1, 8] {
        s.runtime
            .device
            .mappings
            .map(
                ctx,
                crate::Map {
                    va: 0x400000,
                    size: 4,
                    attr: crate::GPU_READ,
                    backing: 0,
                    backing_offset: 0x80000,
                },
            )
            .unwrap();
    }
    ram.write(0x80000, &opgpu_pm4::header::PKT3_NOP_PAD.to_le_bytes())
        .unwrap();
    (ram, s, time)
}
fn tail_submit(ctx: u32, seq: u32, id: u64, token: u64) -> Vec<u8> {
    dump::submit_message(
        &crate::Submit {
            ctx,
            queue: 0,
            submit_id: id,
            flip_token: token,
            flags: 0,
            ibs: vec![crate::Ib {
                va: 0x400000,
                dwords: 1,
                kind: 0,
            }],
        },
        seq,
    )
}
#[test]
fn flip_grace_prefers_late_policy_and_flip_without_reordering_contexts() {
    use std::time::Duration;
    let (ram, mut s, time) = tail_fixture();
    s.display.hold(true);
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &tail_submit(1, 1, 10, 7));
    command_on_ring(&ram, 1, &tail_submit(8, 2, 20, 0));
    // This destroy must stay behind context 8's deferred SUBMIT.
    command_on_ring(&ram, 2, &dump::message(0x11, 3, &8u32.to_le_bytes()));
    post(&ram, 3, 0x50000, 44, true);
    s.process(&ram, &mut q);
    assert_eq!(s.diagnostics.submits, 1);
    assert_eq!(s.commands.len(), 2);
    assert!(s.runtime.state(8).is_some());
    assert_eq!(s.poll_deadline(), Some(time.now() + FLIP_GRACE));
    // Ring re-entry with the same held head must not duplicate it.
    command_on_ring(&ram, 1, &tail_submit(8, 2, 20, 0));
    time.advance_to(Duration::from_micros(450));
    let policy = [1u32, 1, 0, 1, 2]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    command_on_ring(&ram, 4, &dump::message(0x42, 4, &policy));
    command_on_ring(&ram, 5, &blank(1, 5, 1, 44, 10));
    post(&ram, 6, 0x51000, 44, true);
    s.process(&ram, &mut q);
    assert!(s.flip_grace.is_none());
    assert!(s.flips.contains_key(&1));
    assert_eq!(s.diagnostics.other_ctx_exec_in_tail, 0);
    // The independent submit executes during pacing; its destroy follows it.
    assert_eq!(s.diagnostics.submits, 2);
    assert!(s.runtime.state(8).is_none());
    assert!(s.commands.is_empty());
    assert_eq!(u16at(&ram, 0x51006), proto::SUBMIT_COMPLETE);
    assert_eq!(u32at(&ram, 0x51010), 8);
}
#[test]
fn missing_flip_expires_once_and_other_context_progresses_at_the_grace_bound() {
    use std::time::Duration;
    let (ram, mut s, time) = tail_fixture();
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &tail_submit(1, 1, 10, 7));
    command_on_ring(&ram, 1, &tail_submit(8, 2, 20, 0));
    post(&ram, 2, 0x50000, 44, true);
    post(&ram, 3, 0x51000, 44, true);
    s.process(&ram, &mut q);
    assert_eq!(s.diagnostics.submits, 1);
    let deadline = s.poll_deadline();
    time.advance_to(Duration::from_nanos(999_999));
    s.process(&ram, &mut q);
    assert_eq!(s.diagnostics.submits, 1);
    assert_eq!(s.poll_deadline(), deadline); // re-entry never extends grace
    time.advance_to(FLIP_GRACE);
    s.process(&ram, &mut q);
    assert!(s.commands.is_empty());
    assert_eq!(s.diagnostics.submits, 2);
    assert_eq!(s.diagnostics.other_ctx_exec_in_tail, 0); // counted at the dependent FLIP
    assert_eq!(s.submit_tails[&1], (10, 1));
    assert!(s.poll_deadline().is_none());
    assert_eq!(u32at(&ram, 0x51010), 8);
    // A replay neither executes nor increments the tail counter or rearms grace.
    command_on_ring(&ram, 0, &tail_submit(1, 1, 10, 7));
    post(&ram, 2, 0x52000, 44, true);
    s.process(&ram, &mut q);
    assert_eq!(s.diagnostics.submits, 2);
    assert_eq!(s.submit_tails[&1], (10, 1));
    assert!(s.poll_deadline().is_none());
    s.display.hold(true);
    command_on_ring(&ram, 0, &blank(1, 3, 1, 44, 10));
    s.process(&ram, &mut q);
    assert_eq!(s.diagnostics.other_ctx_exec_in_tail, 1);
    assert!(!s.submit_tails.contains_key(&1));
    s.reset();
    assert!(s.submit_tails.is_empty());
}
#[test]
fn flip_preference_cannot_skip_a_same_context_submit_or_pending_delivery() {
    let (ram, mut s, _) = tail_fixture();
    s.display.hold(true);
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &tail_submit(1, 1, 10, 7));
    command_on_ring(&ram, 1, &tail_submit(8, 2, 20, 0));
    command_on_ring(&ram, 2, &tail_submit(1, 3, 11, 7));
    command_on_ring(&ram, 3, &blank(1, 4, 1, 44, 11));
    s.process(&ram, &mut q);
    assert_eq!(s.diagnostics.submits, 1);
    assert_eq!(s.commands.len(), 3); // no RX: no later command can pass events
    assert!(s.flips.is_empty());
    post(&ram, 4, 0x50000, 44, true);
    post(&ram, 5, 0x51000, 44, true);
    post(&ram, 6, 0x52000, 44, true);
    s.process(&ram, &mut q);
    assert_eq!(s.diagnostics.submits, 3);
    assert!(s.flips.contains_key(&1));
    assert_eq!(
        u64::from_le_bytes({
            let mut b = [0; 8];
            ram.read(0x51014, &mut b).unwrap();
            b
        }),
        11
    );
    assert_eq!(u32at(&ram, 0x51010), 1);
    assert_eq!(u32at(&ram, 0x52010), 8);
    assert_eq!(s.diagnostics.other_ctx_exec_in_tail, 0);
}
#[test]
fn failed_or_untokened_submit_never_delays_another_context() {
    for (token, queue_id) in [(0, 0u32), (7, 1)] {
        let (ram, mut s, _) = tail_fixture();
        let mut q = queue(&ram);
        let mut submit = tail_submit(1, 1, 10, token);
        submit[20..24].copy_from_slice(&queue_id.to_le_bytes());
        command_on_ring(&ram, 0, &submit);
        command_on_ring(&ram, 1, &tail_submit(8, 2, 20, 0));
        post(&ram, 2, 0x50000, 256, true);
        post(&ram, 3, 0x51000, 256, true);
        s.process(&ram, &mut q);
        assert!(s.commands.is_empty());
        assert!(s.poll_deadline().is_none());
        assert_eq!(u32at(&ram, 0x51010), 8);
    }
}
#[test]
fn all_live_timing_modes_complete_at_their_deadlines_without_worker_waits() {
    use std::time::Duration;
    // Independently calculated ceil(n * 1_001_000_000_000 / 60_000),
    // relative to the injected connection clock's 1 ms origin.
    let deadlines = [15_683_334, 32_366_667, 49_050_000];
    for mode in 1..=6 {
        let (ram, mut s, time, mut seq) = timed();
        let start = time.now();
        let mut q = queue(&ram);
        // Mode 3 must complete at unchanged time. Timed modes must wait through
        // the nanosecond before each next tick, including consecutive flips.
        for (i, ns) in deadlines.into_iter().enumerate() {
            command_on_ring(&ram, 0, &blank(1, seq, mode, seq as u64, 0));
            seq += 1;
            post(&ram, 1, 0x50000, 36, true);
            s.process(&ram, &mut q);
            settle(&mut s, &ram, &mut q);
            if mode != 3 {
                assert_eq!(
                    s.display.deadlines(),
                    [(1, 2, start + Duration::from_nanos(ns))]
                );
                time.advance_to(Duration::from_nanos(ns - 1));
                settle(&mut s, &ram, &mut q);
                assert_eq!(s.diagnostics.display_flips, (i * 2) as u64);
                assert_eq!(q.used_idx, (i * 4) as u16);
                time.advance_to(Duration::from_nanos(ns));
                settle(&mut s, &ram, &mut q);
            } else {
                assert_eq!(time.now(), start);
            }
            assert!(s.flips.is_empty());
            assert_eq!(u16at(&ram, 0x50006), 0x52);
            let expected = if mode == 3 { i + 1 } else { i * 2 + 1 };
            assert_eq!(s.diagnostics.display_flips, expected as u64);
            // An immediate flip between timed flips must neither wait nor
            // consume the following timed tick.
            if mode != 3 {
                command_on_ring(&ram, 0, &blank(1, seq, 3, seq as u64, 0));
                seq += 1;
                post(&ram, 1, 0x50000, 36, true);
                s.process(&ram, &mut q);
                settle(&mut s, &ram, &mut q);
                assert!(s.flips.is_empty());
                assert_eq!(s.diagnostics.display_flips, (i * 2 + 2) as u64);
            }
        }
    }
}
#[test]
fn live_ports_have_independent_deadlines_while_same_context_ports_stay_ordered() {
    use std::time::Duration;
    let (ram, mut s, time, seq) = timed();
    s.runtime.create(8).unwrap();
    let start = time.now();
    let mut q = queue(&ram);
    let mut other = blank(8, seq + 1, 1, 55, 0);
    other[20..24].copy_from_slice(&3u32.to_le_bytes());
    command_on_ring(&ram, 0, &blank(1, seq, 1, 44, 0));
    command_on_ring(&ram, 1, &other);
    let mut same = blank(1, seq + 2, 1, 66, 0);
    same[20..24].copy_from_slice(&1u32.to_le_bytes());
    command_on_ring(&ram, 2, &same);
    for head in 3..6 {
        post(&ram, head, 0x50000 + u64::from(head - 3) * 0x1000, 36, true);
    }
    s.process(&ram, &mut q);
    settle(&mut s, &ram, &mut q);
    let first = start + Duration::from_nanos(15_683_334);
    assert_eq!(s.display.deadlines(), [(1, 2, first), (8, 3, first)]);
    assert_eq!(s.commands.len(), 1);
    time.advance_to(Duration::from_nanos(15_683_333));
    settle(&mut s, &ram, &mut q);
    assert_eq!(q.used_idx, 0);
    time.advance_to(Duration::from_nanos(15_683_334));
    settle(&mut s, &ram, &mut q);
    s.display.settle();
    assert_eq!(s.diagnostics.display_flips, 2);
    assert_eq!(q.used_idx, 4);
    assert_eq!(
        s.display.deadlines(),
        [(1, 1, start + Duration::from_nanos(32_366_667))]
    );
    time.advance_to(Duration::from_nanos(32_366_666));
    settle(&mut s, &ram, &mut q);
    assert_eq!(q.used_idx, 4);
    time.advance_to(Duration::from_nanos(32_366_667));
    settle(&mut s, &ram, &mut q);
    assert_eq!(s.diagnostics.display_flips, 3);
    assert_eq!(q.used_idx, 6);
    assert_eq!(u32at(&ram, 0x52014), 1);
}

#[test]
fn consecutive_flip_ticks_advance_only_their_own_port_history() {
    use std::time::Duration;
    let (ram, mut s, submit) = prepared();
    let seq = Header::parse(&submit).unwrap().seq;
    let time = s.display.manual_clock();
    let start = time.now();
    let mut q = queue(&ram);
    let mut elapsed = 0;
    // Keep the injected request clock at 1 ms while advancing scheduler time.
    // This isolates stored tick ordering from the ordinary next-wall-tick rule:
    // a new port starts at tick 1 even after another port retired tick 2.
    for (i, (port, delay)) in [
        (2u32, 15_683_334),
        (2, 32_366_667),
        (3, 15_683_334),
        (2, 49_050_000),
    ]
    .into_iter()
    .enumerate()
    {
        let mut flip = blank(1, seq + i as u32, 1, i as u64, 0);
        flip[20..24].copy_from_slice(&port.to_le_bytes());
        command_on_ring(&ram, 0, &flip);
        post(&ram, 1, 0x50000, 36, true);
        s.process(&ram, &mut q);
        settle(&mut s, &ram, &mut q);
        elapsed += delay;
        assert_eq!(
            s.display.deadlines(),
            [(1, port, start + Duration::from_nanos(elapsed))]
        );
        time.advance_to(Duration::from_nanos(elapsed - 1));
        settle(&mut s, &ram, &mut q);
        assert_eq!(s.diagnostics.display_flips, i as u64);
        time.advance_to(Duration::from_nanos(elapsed));
        settle(&mut s, &ram, &mut q);
        assert!(s.flips.is_empty());
        assert_eq!(u32at(&ram, 0x50014), port);
        assert_eq!(s.diagnostics.display_flips, (i + 1) as u64);
    }
}

fn bound(ctx: u32, seq: u32, index: u32, mode: u32) -> Vec<u8> {
    let mut body = Vec::new();
    for value in [ctx, 0, index, mode] {
        body.extend(value.to_le_bytes());
    }
    body.extend(55u64.to_le_bytes());
    body.extend(0u64.to_le_bytes());
    body.extend(0x800000u64.to_le_bytes());
    body.extend(16u32.to_le_bytes());
    body.extend(0u32.to_le_bytes());
    dump::message(0x31, seq, &body)
}
fn labelled() -> (GuestRam, Session<Time>, u32) {
    let (ram, mut s, submit) = prepared();
    let seq = Header::parse(&submit).unwrap().seq;
    s.runtime
        .device
        .mappings
        .map(
            1,
            crate::Map {
                va: 0x800000,
                size: 128,
                attr: crate::GPU_READ | crate::GPU_WRITE,
                backing: 0,
                backing_offset: 0x80000,
            },
        )
        .unwrap();
    for index in [0, 1] {
        s.runtime
            .register(
                1,
                crate::display::Registration {
                    videoout: 0,
                    index,
                    va: 0x900000,
                    width: 1,
                    height: 1,
                    pitch: 64,
                    format: crate::scanout::BGRA8_SRGB,
                    tiling: 0,
                },
            )
            .unwrap();
    }
    assert_eq!(s.command(&ram, &bound(1, seq, 0, 3)).len(), 1);
    ram.write(0x80000, &u64::MAX.to_le_bytes()).unwrap();
    (ram, s, seq + 1)
}
#[test]
fn pending_label_rotation_is_cancelled_by_reset_and_rebound_on_memory_replacement() {
    for reset in [false, true] {
        let (ram, mut s, seq) = labelled();
        s.display.hold(true);
        let mut q = queue(&ram);
        command_on_ring(&ram, 0, &bound(1, seq, 1, 1));
        s.process(&ram, &mut q);
        assert_eq!(u32at(&ram, 0x80000), u32::MAX);
        if reset {
            s.reset();
            s.display.hold(false);
            s.process(&ram, &mut q);
            assert_eq!(u32at(&ram, 0x80000), u32::MAX);
            assert_eq!(s.event_seq, 0);
        } else {
            s.stopped();
            s.memory_changed();
            let replacement = super::ram();
            let mut bytes = vec![0; 0x100000];
            ram.read(0, &mut bytes).unwrap();
            replacement.write(0, &bytes).unwrap();
            let mut q = queue(&replacement);
            post(&replacement, 1, 0x50000, 36, true);
            finish(&mut s, &replacement, &mut q);
            assert_eq!(u32at(&ram, 0x80000), u32::MAX);
            assert_eq!(u32at(&replacement, 0x80000), 0);
            assert_eq!(u32at(&replacement, 0x80004), 0);
            assert_eq!(u16at(&replacement, 0x50006), 0x52);
            assert_eq!(s.runtime.flip_label_stats().released, 1);
        }
    }
}

#[test]
fn focus_change_during_pending_flip_uses_current_selection_and_keeps_completion() {
    use crate::scanout::Presenter;
    use std::{sync::mpsc, time::Duration};
    let (ram, mut s, seq) = labelled();
    s.runtime.create(8).unwrap();
    let (tx, rx) = mpsc::sync_channel(2);
    s.presenter = Some(Presenter::new(None, Duration::ZERO, Some(tx.into())).unwrap());
    // Initially the pending blank is hidden. A different context selects it
    // during pacing, so the scheduler must observe the updated selection.
    s.runtime.scanout_policy(1, 2, 1, 8, 0).unwrap();
    s.display.hold(true);
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &blank(1, seq, 1, 55, 0));
    let mut policy = Vec::new();
    for value in [8u32, 0, 0, 1, 2] {
        policy.extend(value.to_le_bytes());
    }
    command_on_ring(&ram, 1, &dump::message(0x42, seq + 1, &policy));
    post(&ram, 2, 0x50000, 36, true);
    s.process(&ram, &mut q);
    finish(&mut s, &ram, &mut q);
    let frame = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(frame.ctx, 1);
    assert_eq!(frame.registration.videoout, 2);
    assert_eq!(frame.registration.index, u32::MAX);
    assert_eq!(u16at(&ram, 0x50006), 0x52);
}

#[test]
fn async_flip_lifecycle_keeps_identity_across_worker_and_display_threads() {
    const CHILD: &str = "OPGPU_TEST_ASYNC_DISPLAY_TRACE";
    if std::env::var_os(CHILD).is_some() {
        let (ram, mut s, submit) = prepared();
        let seq = Header::parse(&submit).unwrap().seq;
        s.display.hold(true);
        let mut q = queue(&ram);
        command_on_ring(&ram, 0, &blank(1, seq, 1, 55, 0));
        post(&ram, 1, 0x50000, 36, true);
        s.process(&ram, &mut q);
        finish(&mut s, &ram, &mut q);
        println!("async_display_trace request_seq={seq}");
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "vhost::tests::display_scheduler_tests::async_flip_lifecycle_keeps_identity_across_worker_and_display_threads", "--nocapture"])
        .env(CHILD, "1").env("OPGPU_PROFILE_LIFECYCLE", "1").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let seq = stdout
        .lines()
        .find_map(|l| l.strip_prefix("async_display_trace request_seq="))
        .unwrap();
    let lines: Vec<_> = stdout
        .lines()
        .filter(|l| {
            l.starts_with("opgpu: lifecycle=") && l.contains(&format!("request_seq={seq} "))
        })
        .collect();
    let position = |phase: &str| {
        lines
            .iter()
            .position(|l| l.contains(&format!("lifecycle={phase} ")))
            .unwrap()
    };
    for phases in [
        ["ingress", "execution_start"],
        ["execution_start", "flip_ready"],
        ["flip_ready", "flip_deadline"],
        ["flip_deadline", "execution_end"],
        ["execution_end", "display_wait"],
        ["display_wait", "flip_completion"],
        ["flip_completion", "event_ready"],
        ["event_ready", "event_delivery"],
    ] {
        assert!(position(phases[0]) < position(phases[1]), "{stdout}");
    }
    assert!(lines
        .iter()
        .all(|l| l.contains("ctx=1 ") && l.contains("submit=0 ")));
}

#[test]
fn dependent_flip_done_precedes_every_label_and_completion_of_the_next_submit() {
    let (ram, mut s, mut submit) = prepared();
    let seq = Header::parse(&submit).unwrap().seq + 1;
    let id = u64::from_le_bytes(submit[24..32].try_into().unwrap());
    assert_eq!(s.command(&ram, &submit).len(), 7);
    s.display.hold(true);
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &blank(1, seq, 1, 55, id));
    submit[12..16].copy_from_slice(&(seq + 1).to_le_bytes());
    submit[24..32].copy_from_slice(&(id + 1).to_le_bytes());
    command_on_ring(&ram, 1, &submit);
    for head in 2..8 {
        post(&ram, head, 0x50000 + u64::from(head - 2) * 0x1000, 44, true);
    }
    s.process(&ram, &mut q);
    assert!(s.flips.contains_key(&1));
    assert_eq!(s.diagnostics.submits, 1);
    assert_eq!(q.used_idx, 0);
    finish(&mut s, &ram, &mut q);
    assert_eq!(u16at(&ram, 0x50006), 0x52);
    for address in [0x51000, 0x52000, 0x53000, 0x54000, 0x55000] {
        assert_eq!(u16at(&ram, address + 6), 0x50);
    }
    assert_eq!(s.pending.len(), 2);
    post(&ram, 2, 0x56000, 44, true);
    post(&ram, 3, 0x57000, 36, true);
    s.process(&ram, &mut q);
    assert_eq!(u16at(&ram, 0x56006), 0x50);
    assert_eq!(u16at(&ram, 0x57006), 0x51);
    for i in 0..8 {
        assert_eq!(u32at(&ram, 0x5000c + i * 0x1000), 8 + i as u32);
    }
    assert_eq!(s.diagnostics.submits, 2);
    assert_eq!(q.used_idx, 10);
}

#[test]
fn pending_flip_duplicate_retains_its_result_after_history_eviction() {
    let (ram, mut s, submit) = prepared();
    let seq = Header::parse(&submit).unwrap().seq;
    let flip = blank(1, seq, 3, u64::MAX, 0);
    s.display.hold(true);
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &flip);
    command_on_ring(&ram, 1, &flip);
    s.process(&ram, &mut q);
    assert_eq!(s.flips.len(), 1);
    assert_eq!(s.commands.len(), 1);
    assert!(s.command(&ram, &flip).is_empty());
    for i in 0..64 {
        command_on_ring(&ram, 2, &dump::create_message(100 + i, 1, seq + 1 + i));
        s.process(&ram, &mut q);
        assert!(s.runtime.state(100 + i).is_some());
    }
    assert_eq!(s.history.len(), 65); // 64 completed and one pinned reservation
    assert_eq!(q.used_idx, 64);
    finish(&mut s, &ram, &mut q);
    assert!(s.history.iter().all(|old| old.seq != seq));
    assert_eq!(s.commands.len(), 1); // Original FLIP_DONE awaits an RX.
    post(&ram, 3, 0x50000, 36, true);
    post(&ram, 4, 0x51000, 36, true);
    s.process(&ram, &mut q);
    let mut first = [0; 36];
    let mut duplicate = [0; 36];
    ram.read(0x50000, &mut first).unwrap();
    ram.read(0x51000, &mut duplicate).unwrap();
    assert_eq!(Header::parse(&first).unwrap().ty, 0x52);
    assert_eq!(first, duplicate);
    assert_eq!(s.event_seq, 1);
    assert_eq!(s.diagnostics.display_flips, 1);
    assert_eq!(q.used_idx, 68);
    assert!(s.commands.is_empty());
}

#[test]
fn malformed_create_does_not_reserve_the_corrected_request_in_the_same_poll() {
    for body in [
        vec![0; 8],
        vec![0; 16],
        [99u32, 1234, 1]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect(),
    ] {
        let (ram, mut s, submit) = prepared();
        let seq = Header::parse(&submit).unwrap().seq;
        let mut q = queue(&ram);
        command_on_ring(&ram, 0, &dump::message(0x10, seq, &body));
        command_on_ring(&ram, 1, &dump::create_message(99, 1234, seq));
        post(&ram, 2, 0x50000, 36, true);
        s.process(&ram, &mut q);
        assert_eq!(u16at(&ram, 0x50006), 0x5f);
        assert_eq!(u32at(&ram, 0x5001c), proto::E_BAD_MESSAGE);
        assert!(s.runtime.state(99).is_some());
        assert_eq!(s.pids.get(&99), Some(&1234));
        assert_eq!(q.used_idx, 3);
        assert!(s.commands.is_empty());
    }
}

#[test]
fn rejected_reservation_resolves_already_waiting_duplicates_without_cache_eviction() {
    let (ram, mut s, submit) = prepared();
    let seq = Header::parse(&submit).unwrap().seq;
    // Full structural framing, but an invalid port at execution.
    let body: Vec<_> = [1u32, 4, 0]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let invalid = dump::message(0x41, seq, &body);
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &invalid);
    command_on_ring(&ram, 1, &invalid);
    post(&ram, 2, 0x50000, 36, true);
    post(&ram, 3, 0x51000, 36, true);
    let history_len = s.history.len();
    s.process(&ram, &mut q);
    assert!(s.commands.is_empty());
    assert_eq!(s.history.len(), history_len);
    assert!(s.runtime.state(99).is_none());
    assert_eq!(u32at(&ram, 0x5001c), proto::E_BAD_MESSAGE);
    assert_eq!(u32at(&ram, 0x5101c), proto::E_BAD_MESSAGE);
    assert_eq!(q.used_idx, 4);
}

#[test]
fn deadline_released_between_policy_invalidation_and_job_update_cannot_present_old_selection() {
    use crate::scanout::Presenter;
    use std::{sync::mpsc, time::Duration};
    let (ram, mut s, time, seq) = timed();
    s.runtime.create(8).unwrap();
    s.runtime.scanout_policy(1, 2, 1, 1, 2).unwrap();
    let (tx, rx) = mpsc::sync_channel(2);
    s.presenter = Some(Presenter::new(None, Duration::ZERO, Some(tx.into())).unwrap());
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &blank(1, seq, 1, 55, 0));
    post(&ram, 2, 0x50000, 36, true);
    s.process(&ram, &mut q);
    settle(&mut s, &ram, &mut q);
    assert_eq!(s.flips.len(), 1);
    // The deadline becomes ready exactly after the new policy's presenter
    // generation is installed and before waiting jobs get their new permission.
    s.policy_interleave = Some(Box::new(move || {
        assert!(
            time.gate_locked(),
            "policy transition must hold presentation gate"
        );
        time.advance_to(Duration::from_nanos(15_683_334));
    }));
    let policy: Vec<_> = [8u32, 0, 0, 8, 0]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    command_on_ring(&ram, 1, &dump::message(0x42, seq + 1, &policy));
    s.process(&ram, &mut q);
    settle(&mut s, &ram, &mut q);
    assert!(s.flips.is_empty());
    assert_eq!(s.diagnostics.display_flips, 1);
    assert_eq!(u16at(&ram, 0x50006), 0x52);
    assert!(rx.try_recv().is_err(), "hidden flip must not reach scanout");
    // Scanout still works for the newly selected port.
    let mut selected = blank(8, seq + 2, 3, 66, 0);
    selected[20..24].copy_from_slice(&0u32.to_le_bytes());
    command_on_ring(&ram, 0, &selected);
    post(&ram, 2, 0x51000, 36, true);
    s.process(&ram, &mut q);
    settle(&mut s, &ram, &mut q);
    assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap().ctx, 8);
    assert_eq!(u16at(&ram, 0x51006), 0x52);
}

#[test]
fn guest_fifo_fault_keeps_prefix_cancels_dependency_and_allows_later_submit() {
    use opgpu_pm4::{header::pkt3, opcode};
    let eop = |value| {
        [
            pkt3(opcode::EVENT_WRITE_EOP, 4, false),
            0x514,
            0x500000,
            1 << 29,
            value,
            0,
        ]
    };
    let mut words = eop(41).to_vec();
    words.extend([pkt3(0xff, 0, false), 0]);
    words.extend(eop(99));
    let (ram, mut s, submit) = event_budget_fixture(&words);
    let events = s.command(&ram, &submit);
    assert_eq!(
        events
            .iter()
            .map(|e| Header::parse(e).unwrap().ty)
            .collect::<Vec<_>>(),
        [0x50, 0x5f]
    );
    assert_eq!(u32at(&ram, 0x8000), 41);
    let rejected = s.command(&ram, &blank(1, 2, 3, 55, 1));
    assert_eq!(Header::parse(&rejected[0]).unwrap().ty, 0x5f);
    assert!(s.flips.is_empty());
    // Retrying the failed sequence must replay its prefix events without
    // executing either its stores or the unexecuted suffix again.
    ram.write(0x8000, &77u32.to_le_bytes()).unwrap();
    assert_eq!(s.command(&ram, &submit), events);
    assert_eq!(u32at(&ram, 0x8000), 77);
    ram.write(0x10000, &opgpu_pm4::words::to_bytes(&eop(99)))
        .unwrap();
    let mut next = submit;
    next[12..16].copy_from_slice(&3u32.to_le_bytes());
    next[24..32].copy_from_slice(&2u64.to_le_bytes());
    next[56..60].copy_from_slice(&6u32.to_le_bytes());
    let completed = s.command(&ram, &next);
    assert_eq!(Header::parse(completed.last().unwrap()).unwrap().ty, 0x51);
    assert_eq!(u32at(&ram, 0x8000), 99);
}

#[test]
fn guest_fifo_acquires_younger_root_after_preceding_submit_and_flip() {
    use opgpu_pm4::{header::pkt3, opcode};
    // Submit 1 writes the immediate word of submit 2's root. Guest admission
    // must retain descriptors/authority without snapshotting these bytes.
    let words = [
        pkt3(opcode::EVENT_WRITE_EOP, 4, false),
        0x514,
        0x400028,
        1 << 29,
        73,
        0,
        pkt3(opcode::EVENT_WRITE_EOP, 4, false),
        0x514,
        0x500000,
        1 << 29,
        9,
        0,
    ];
    let (ram, mut s, mut first) = event_budget_fixture(&words);
    first[56..60].copy_from_slice(&6u32.to_le_bytes());
    let mut next = first.clone();
    next[12..16].copy_from_slice(&3u32.to_le_bytes());
    next[24..32].copy_from_slice(&2u64.to_le_bytes());
    next[48..56].copy_from_slice(&0x400018u64.to_le_bytes());
    let completed = s.command(&ram, &first);
    assert_eq!(Header::parse(completed.last().unwrap()).unwrap().ty, 0x51);
    assert_eq!(u32at(&ram, 0x10028), 73);
    s.display.hold(true);
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &blank(1, 2, 1, 55, 1));
    post(&ram, 1, 0x50000, 36, true);
    s.process(&ram, &mut q);
    assert!(s.flips.contains_key(&1));
    finish(&mut s, &ram, &mut q);
    assert_eq!(u16at(&ram, 0x50006), 0x52);
    let completed = s.command(&ram, &next);
    assert_eq!(Header::parse(completed.last().unwrap()).unwrap().ty, 0x51);
    assert_eq!(u32at(&ram, 0x8000), 73);
}

#[test]
fn guest_fifo_composite_display_wait_yields_to_independent_submit() {
    let (ram, mut s, mut submit) = event_budget_fixture(&[opgpu_pm4::header::PKT3_NOP_PAD]);
    let completed = s.command(&ram, &submit);
    assert_eq!(Header::parse(completed.last().unwrap()).unwrap().ty, 0x51);
    s.runtime.create(8).unwrap();
    s.runtime
        .device
        .mappings
        .map(
            8,
            crate::Map {
                va: 0x400000,
                size: 4,
                attr: crate::GPU_READ,
                backing: 0,
                backing_offset: 0x10000,
            },
        )
        .unwrap();
    s.display.hold(true);
    let mut q = queue(&ram);
    command_on_ring(&ram, 0, &blank(1, 2, 1, 901, 1));
    submit[12..16].copy_from_slice(&3u32.to_le_bytes());
    submit[24..32].copy_from_slice(&2u64.to_le_bytes());
    command_on_ring(&ram, 1, &submit); // same context remains suspended
    submit[12..16].copy_from_slice(&4u32.to_le_bytes());
    submit[16..20].copy_from_slice(&8u32.to_le_bytes());
    command_on_ring(&ram, 2, &submit);
    post(&ram, 3, 0x50000, 44, true);
    post(&ram, 4, 0x51000, 44, true);
    post(&ram, 5, 0x52000, 44, true);
    s.process(&ram, &mut q);
    assert!(s.flips.contains_key(&1));
    assert_eq!(s.commands.len(), 1);
    assert_eq!(u16at(&ram, 0x50006), 0x51);
    assert_eq!(u32at(&ram, 0x50010), 8);
    assert_eq!(q.used_idx, 2); // independent SUBMIT_COMPLETE + command head
    finish(&mut s, &ram, &mut q);
    assert_eq!(u16at(&ram, 0x51006), 0x52);
    assert_eq!(u32at(&ram, 0x51010), 1);
    assert_eq!(u16at(&ram, 0x52006), 0x51);
    assert_eq!(u32at(&ram, 0x52010), 1);
    assert!(s.commands.is_empty());
}
