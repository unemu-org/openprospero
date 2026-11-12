// SPDX-License-Identifier: BSD-2-Clause
//! Shared CPU capture walk; private command/shader bytes never enter test output.
use opgpu_runtime::{clock::Clock, Event, Log, PageImages, Runtime, Sink};
struct Time;
impl Clock for Time {
    fn elapsed_ns(&mut self) -> u128 {
        1_000_000
    }
}
#[derive(Default)]
struct Output;
impl Sink for Output {
    fn event(&mut self, _: Event) {}
    fn log(&mut self, _: Log) {}
}

/// Derive every draw's effective state, retaining packet state across the seed
/// and original submit. Private fixture bytes never appear in test output.
pub fn rectangle_capture_states(
    dump: &opgpu_runtime::dump::Dump,
) -> (Runtime, PageImages, Vec<opgpu_drawstate::state::DrawState>) {
    let (runtime, pages, snapshots) = rectangle_capture_snapshots(dump);
    let states = snapshots
        .iter()
        .map(|(regs, packets, draw)| opgpu_drawstate::state::derive(regs, packets, *draw))
        .collect();
    (runtime, pages, states)
}

pub fn rectangle_capture_snapshots(
    dump: &opgpu_runtime::dump::Dump,
) -> (
    Runtime,
    PageImages,
    Vec<(
        opgpu_pm4::ShadowRegs,
        opgpu_drawstate::state::PacketState,
        opgpu_drawstate::state::DrawPacket,
    )>,
) {
    use opgpu_drawstate::state::{DrawPacket, PacketState};
    use opgpu_pm4::{packet::Op, Item, Walker};
    use opgpu_runtime::dump::{Dump, Record};
    let mut runtime = Runtime::default();
    let mut pages = PageImages::default();
    let mut states = Vec::new();
    for record in &dump.records {
        if let Record::Message(bytes) = record {
            if let Some(Ok((
                _,
                opgpu_vhost::proto::Message::Submit {
                    ctx, packets: ibs, ..
                },
            ))) = opgpu_vhost::proto::Message::parse(bytes)
            {
                let s = runtime.state(ctx).unwrap();
                let mut regs = s.regs.clone();
                let mut packets = PacketState {
                    num_instances: s.instances,
                    index_base: s.index_base,
                    index_type: s.index_type,
                    index_buffer_size: s.index_buffer_size,
                    ..Default::default()
                };
                for ib in ibs {
                    let mut code = vec![0; ib.dwords as usize * 4];
                    runtime
                        .device
                        .mappings
                        .read(&pages, ctx, ib.va, &mut code)
                        .unwrap();
                    for item in Walker::new(&code, ib.va) {
                        if matches!(item, Item::Truncated { header, .. } if header.packet_type() == opgpu_pm4::PacketType::Type3
                            && header.opcode() == opgpu_pm4::opcode::NOP && !header.predicate()
                            && header.reserved_bits() == 0 && !header.reset_filter_cam())
                        {
                            break;
                        }
                        regs.apply(&item).unwrap();
                        if let Item::Type3 { header, ref op, .. } = item {
                            match op {
                                Op::NumInstances { count } => packets.num_instances = Some(*count),
                                Op::IndexType { value } => packets.index_type = Some(*value),
                                Op::IndexBase { addr } => packets.index_base = Some(*addr),
                                Op::IndexBufferSize { count } => {
                                    packets.index_buffer_size = Some(*count)
                                }
                                Op::Jump(_) => {
                                    panic!("rectangle capture contains an unsupported nested IB")
                                }
                                _ => (),
                            }
                            if let Some(draw) = DrawPacket::from_op(header, op) {
                                states.push((regs.clone(), packets, draw));
                            }
                        }
                    }
                }
            }
        }
        Dump {
            records: vec![record.clone()],
        }
        .replay(&mut runtime, &mut pages, &mut Time, &mut Output::default())
        .unwrap();
    }
    (runtime, pages, states)
}
