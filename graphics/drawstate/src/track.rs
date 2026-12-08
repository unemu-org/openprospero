// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Walk-side glue: feed PM4 items in CP order and get a [`DrawState`] per draw.

use opgpu_pm4::{Item, Op, RegError, ShadowRegs};

use crate::state::{derive, DrawPacket, DrawState, PacketState};

/// Shadow registers plus packet-set values, advanced item by item.
#[derive(Debug, Clone, Default)]
pub struct Tracker {
    /// The register shadow.
    pub regs: ShadowRegs,
    /// `INDEX_TYPE`, `INDEX_BASE`, `INDEX_BUFFER_SIZE`, `NUM_INSTANCES`, `SET_BASE`.
    pub packets: PacketState,
}

impl Tracker {
    /// Empty shadow, no packet state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply one item. Returns the draw state when the item is a draw.
    pub fn step(&mut self, item: &Item<'_>) -> Result<Option<DrawState>, RegError> {
        self.regs.apply(item)?;
        let Item::Type3 { header, op, .. } = item else {
            return Ok(None);
        };
        match *op {
            Op::IndexType { value } => self.packets.index_type = Some(value),
            Op::IndexBase { addr } => self.packets.index_base = Some(addr),
            Op::IndexBufferSize { count } => self.packets.index_buffer_size = Some(count),
            Op::NumInstances { count } => self.packets.num_instances = Some(count),
            Op::SetBase { index: 1, addr } => self.packets.indirect_base = Some(addr),
            _ => {}
        }
        Ok(DrawPacket::from_op(*header, op).map(|d| derive(&self.regs, &self.packets, d)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regs::reg;
    use crate::state::{DrawKind, Missing};
    use opgpu_pm4::header::pkt3;
    use opgpu_pm4::opcode as op;
    use opgpu_pm4::words::to_bytes;
    use opgpu_pm4::Walker;

    #[test]
    fn packet_state_feeds_the_draw() {
        let words = [
            pkt3(op::INDEX_TYPE, 0, false),
            1,
            pkt3(op::INDEX_BASE, 1, false),
            0x1000,
            0x2,
            pkt3(op::NUM_INSTANCES, 0, false),
            4,
            pkt3(op::SET_CONTEXT_REG, 1, false),
            reg::VGT_INDX_OFFSET - 0xA000,
            7,
            pkt3(op::DRAW_INDEX_OFFSET_2, 3, true),
            600,
            6,
            12,
            0,
        ];
        let b = to_bytes(&words);
        let mut t = Tracker::new();
        let mut draws = Vec::new();
        for it in Walker::new(&b, 0) {
            if let Some(d) = t.step(&it).unwrap() {
                draws.push(d);
            }
        }
        assert_eq!(draws.len(), 1);
        let d = &draws[0];
        assert!(matches!(
            d.draw.kind,
            DrawKind::IndexOffset2 {
                offset: 6,
                max_size: 600
            }
        ));
        assert!(d.draw.predicate);
        assert_eq!(d.draw.instances, 4);
        assert_eq!(d.draw.index_bytes(), 4);
        assert_eq!(d.draw.first_index_addr(), Some(0x2_0000_1000 + 24));
        assert_eq!(d.index_offset, 7);
        assert!(!d.missing.contains(&Missing::Reg(reg::VGT_INDX_OFFSET)));
        assert!(d
            .missing
            .contains(&Missing::Reg(reg::VGT_MULTI_PRIM_IB_RESET_EN)));
        assert!(!d.missing.iter().any(|m| matches!(m, Missing::Packet(_))));
    }

    #[test]
    fn an_empty_shadow_reports_packets_and_registers() {
        let b = to_bytes(&[pkt3(op::DRAW_INDEX_2, 4, false), 3, 0x100, 0, 3, 0]);
        let mut t = Tracker::new();
        let d = Walker::new(&b, 0)
            .find_map(|it| t.step(&it).unwrap())
            .unwrap();
        assert!(d.missing.contains(&Missing::Packet("INDEX_TYPE")));
        assert!(d.missing.contains(&Missing::Packet("NUM_INSTANCES")));
        assert!(d.missing.contains(&Missing::Reg(reg::VGT_SHADER_STAGES_EN)));
        assert_eq!(Missing::Reg(reg::CB_TARGET_MASK).name(), "CB_TARGET_MASK");
        assert!(!d.is_complete());
    }

    #[test]
    fn zero_instances_normalizes_all_draw_kinds_without_changing_packet_state() {
        for instances in [0, 1, 4, u32::MAX] {
            let mut words = vec![pkt3(op::NUM_INSTANCES, 0, false), instances];
            words.extend([
                pkt3(op::DRAW_INDEX_AUTO, 1, false),
                3,
                2,
                pkt3(op::DRAW_INDEX_2, 4, false),
                6,
                0x1000,
                0,
                6,
                0,
                pkt3(op::DRAW_INDEX_OFFSET_2, 3, false),
                6,
                0,
                6,
                0,
                pkt3(op::DRAW_INDIRECT, 3, false),
                0,
                0,
                0,
                2,
                pkt3(op::DRAW_INDEX_INDIRECT, 3, false),
                0,
                0,
                0,
                0,
            ]);
            let bytes = to_bytes(&words);
            let mut tracker = Tracker::new();
            let draws: Vec<_> = Walker::new(&bytes, 0)
                .filter_map(|item| tracker.step(&item).unwrap())
                .collect();
            assert_eq!(draws.len(), 5);
            assert_eq!(tracker.packets.num_instances, Some(instances));
            for d in draws {
                assert_eq!(d.draw.instances, instances.max(1), "{:?}", d.draw.kind);
            }
        }
    }
}
