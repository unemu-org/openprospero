// SPDX-License-Identifier: BSD-2-Clause
//! Private generations only; never store captured command bytes in the repository.
use opgpu_runtime::{
    clock::Clock,
    dump::{self, Dump, Record},
    *,
};
use opgpu_vhost::proto::{Header, Message};
use std::{cell::Cell, rc::Rc};

struct Time;
impl Clock for Time {
    fn elapsed_ns(&mut self) -> u128 {
        1_000_000
    }
}
struct Memory {
    pages: PageImages,
    interrupt: Rc<Cell<bool>>,
    writes: usize,
}
impl Backing for Memory {
    fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
        self.pages.check(id, off, len, write)
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        self.pages.read(id, off, out)
    }
    fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
        assert!(
            !self.interrupt.get(),
            "guest write after the terminal interrupt"
        );
        self.writes += 1;
        self.pages.write(id, off, data)
    }
}
struct Output {
    events: Vec<Event>,
    interrupt: Rc<Cell<bool>>,
}
impl Sink for Output {
    fn event(&mut self, e: Event) {
        if matches!(e, Event::Label { int_sel: 2, .. }) {
            assert!(!self.interrupt.replace(true));
        }
        self.events.push(e);
    }
    fn log(&mut self, _: Log) {}
}

pub fn replay(gpu: bool) {
    let Some(dir) = super::private_capture::historical("OPGPU_SETUP_R11_DIR") else {
        return;
    };
    let mut runtime = Runtime::default();
    runtime.limits = opgpu_runtime::vhost::Session::new(Time).runtime.limits;
    if gpu {
        runtime.lane.draws = Some(opgpu_runtime::draw::DrawEngine::default());
    }
    let interrupt = Rc::new(Cell::new(false));
    let mut memory = Memory {
        pages: PageImages::default(),
        interrupt: interrupt.clone(),
        writes: 0,
    };
    let mut output = Output {
        events: Vec::new(),
        interrupt: interrupt.clone(),
    };
    let mut maps = Vec::new();
    // These are separate admission snapshots. Preserve executor state across
    // 532 -> 533, and install the later captured CPU memory between submits.
    for (file, sid) in [
        ("draw-textures-04.opgpdump", 532),
        ("draw-textures-05.opgpdump", 533),
    ] {
        let dump = Dump::decode(&std::fs::read(dir.join(file)).unwrap()).unwrap();
        interrupt.set(false);
        memory.pages = PageImages::default();
        let before = output.events.len();
        let mirror_before = runtime.lane.draws.as_ref().map(|d| d.mirror_stats);
        let mut next_maps = Vec::new();
        let mut refusals_before = Default::default();
        for record in dump.records {
            match record {
                Record::Page { id, offset, bytes } => {
                    memory.pages.insert(id, offset, bytes).unwrap()
                }
                Record::Message(bytes) => {
                    let ty = Header::parse(&bytes).unwrap().ty;
                    if ty == 0x20 {
                        next_maps.push(bytes[16..].to_vec());
                    }
                    if sid == 533
                        && !matches!(
                            Message::parse(&bytes),
                            Some(Ok((_, Message::Submit { submit_id: 533, .. })))
                        )
                    {
                        continue;
                    }
                    if let Some(Ok((
                        _,
                        Message::Submit {
                            submit_id, packets, ..
                        },
                    ))) = Message::parse(&bytes)
                    {
                        if submit_id == sid {
                            assert_admission_state(&runtime, &memory, &packets, sid);
                            if let Some(engine) = &runtime.lane.draws {
                                refusals_before = engine.refusals.clone();
                            }
                        }
                    }
                    dump::execute_message(
                        &mut runtime,
                        &mut memory,
                        &bytes,
                        &mut Time,
                        &mut output,
                    )
                    .unwrap();
                }
                Record::Expected(_) => unreachable!(),
            }
        }
        if sid == 532 {
            maps = next_maps;
        } else {
            assert!(
                maps == next_maps,
                "the two snapshots must have identical MAPs"
            );
        }
        assert!(interrupt.get());
        assert_eq!(
            output.events[before..]
                .iter()
                .filter(|e| matches!(e, Event::Label { int_sel: 2, .. }))
                .count(),
            1
        );
        assert!(
            matches!(output.events.last(), Some(Event::SubmitComplete { submit_id, .. }) if *submit_id == sid)
        );
        assert!(!output.events[before..]
            .iter()
            .any(|e| matches!(e, Event::Error { .. })));
        assert_eq!(runtime.last_summary.faults, 0);
        if gpu {
            assert!(runtime.last_summary.executed_draws > 0);
            let engine = runtime.lane.draws.as_ref().unwrap();
            let old = mirror_before.unwrap();
            let now = engine.mirror_stats;
            eprintln!("mirror submit={sid} refreshed_bytes={} reused_bytes={} checked_pieces={} changed_pieces={} bounded_draws={} wide_draws={} wide_reasons_total={:?}",
                now.refreshed_bytes-old.refreshed_bytes, now.reused_bytes-old.reused_bytes,
                now.checked_pieces-old.checked_pieces, now.changed_pieces-old.changed_pieces,
                now.bounded_draws-old.bounded_draws, now.wide_draws-old.wide_draws, engine.mirror_wide_reasons);
            let mut skips = 0;
            for (&reason, &count) in &engine.refusals {
                let delta = count - refusals_before.get(reason).copied().unwrap_or(0);
                if delta > 0 {
                    assert_eq!(reason, "skipped_no_output_contract");
                }
                skips += delta;
            }
            assert_eq!(runtime.last_summary.skipped_draws, skips);
        }
        let mut label = [0; 8];
        runtime
            .device
            .mappings
            .read(&memory, 2, 0xff8000608, &mut label)
            .unwrap();
        assert_eq!(
            u64::from_le_bytes(label),
            opgpu_runtime::clock::ticks(1_000_000).unwrap()
        );
    }
    // No complete dependency dump exists for 534. Replay its exact faulting
    // root, without inventing bytes for its uncaptured preceding roots.
    let admission = std::fs::read(dir.join("fault-00-admission.bin")).unwrap();
    assert!(admission == std::fs::read(dir.join("fault-00-consumed.bin")).unwrap());
    assert_eq!(admission.len(), 1330 * 4);
    interrupt.set(false);
    runtime
        .device
        .mappings
        .write(&mut memory, 2, 0x1000000500, &admission)
        .unwrap();
    let before = output.events.len();
    let fault = runtime
        .submit(
            &Submit {
                ctx: 2,
                queue: 0,
                submit_id: 534,
                flip_token: 0,
                flags: 0,
                ibs: vec![Ib {
                    va: 0x1000000500,
                    dwords: 1330,
                    kind: 0,
                }],
            },
            &mut memory,
            &mut Time,
            &mut output,
        )
        .unwrap_err();
    assert!(matches!(fault, Fault::BadPacket { va, ref reason }
        if va == 0x1000000500 + 2680 && reason.contains("Type1")));
    assert!(!interrupt.get());
    assert!(!output.events[before..]
        .iter()
        .any(|e| matches!(e, Event::SubmitComplete { .. })));
    assert_eq!(runtime.last_summary.labels, 2);
    assert!(memory.writes > 0);
}

fn assert_admission_state(
    runtime: &Runtime,
    memory: &Memory,
    ibs: &[opgpu_vhost::proto::Packet],
    submit: u64,
) {
    use opgpu_drawstate::state::{self, DrawPacket, PacketState};
    use opgpu_pm4::{packet::Op, Item, Walker};
    let mut regs = runtime.state(2).unwrap().regs.clone();
    let mut packets = PacketState::default();
    // The same two shared words are cleared repeatedly, and one is already
    // zero at 533 admission. This is an observed candidate signal, not proof
    // that a particular CPU thread uses it to reclaim these command bytes.
    for (address, expected) in [
        (0x1000200b00, 1),
        (0x1000200b08, if submit == 532 { 1 } else { 0 }),
    ] {
        let mut before = [0; 8];
        runtime
            .device
            .mappings
            .read(memory, 2, address, &mut before)
            .unwrap();
        assert_eq!(u64::from_le_bytes(before), expected);
    }
    let mut clears = Vec::new();
    let commands: Vec<_> = ibs
        .iter()
        .flat_map(|ib| {
            runtime
                .device
                .mappings
                .read_segments(2, ib.va, ib.dwords as usize * 4)
                .unwrap()
        })
        .collect();
    let mut targets = 0;
    for ib in ibs {
        let mut bytes = vec![0; ib.dwords as usize * 4];
        runtime
            .device
            .mappings
            .read(memory, 2, ib.va, &mut bytes)
            .unwrap();
        for item in Walker::new(&bytes, ib.va) {
            assert!(item.jump().is_none());
            regs.apply(&item).unwrap();
            if let Item::Type3 { header, op, .. } = item {
                if let Op::EndOfPipe(e) = &op {
                    if matches!(e.addr, 0x1000200b00 | 0x1000200b08) {
                        assert_eq!((e.data_sel(), e.int_sel(), e.data), (2, 0, 0));
                        clears.push(e.addr);
                    }
                }
                match op {
                    Op::IndexType { value } => packets.index_type = Some(value),
                    Op::IndexBase { addr } => packets.index_base = Some(addr),
                    Op::IndexBufferSize { count } => packets.index_buffer_size = Some(count),
                    Op::NumInstances { count } => packets.num_instances = Some(count),
                    Op::SetBase { index: 1, addr } => packets.indirect_base = Some(addr),
                    _ => {}
                }
                if let Some(draw) = DrawPacket::from_op(header, &op) {
                    for target in state::derive(&regs, &packets, draw).targets {
                        let surface = opgpu_surface::resolve::color_target(
                            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                            &target,
                        )
                        .unwrap();
                        for (id, off, len) in runtime
                            .device
                            .mappings
                            .read_segments(2, surface.base, surface.bytes as usize)
                            .unwrap()
                        {
                            assert!(
                                !commands.iter().any(|&(cid, coff, clen)| id == cid
                                    && off < coff + clen as u64
                                    && coff < off + len as u64),
                                "render target physically aliases command storage"
                            );
                        }
                        targets += 1;
                    }
                }
            }
        }
    }
    assert!(targets > 0);
    assert_eq!(
        clears,
        if submit == 532 {
            vec![0x1000200b08, 0x1000200b00, 0x1000200b08]
        } else {
            vec![0x1000200b00, 0x1000200b08, 0x1000200b00]
        }
    );
}
