// SPDX-License-Identifier: BSD-2-Clause
//! Authored round-1 fallbacks. Portable to the base production implementation.
use super::*;
use opgpu_drawstate::regs::reg;
use opgpu_pm4::{header::pkt3, opcode};
use opgpu_runtime::{Ib, Map, Submit, GPU_READ};
fn context(words: &mut Vec<u32>, r: u32, value: u32) {
    words.extend([pkt3(opcode::SET_CONTEXT_REG, 1, false), r - 0xa000, value]);
}
fn acquire(words: &mut Vec<u32>) {
    words.extend([pkt3(opcode::ACQUIRE_MEM, 5, false), 0, 0, 0, 0, 0, 0]);
}
// A is importable; overlapping B includes a still-retained future root in its
// new tail. Only B's writable import is refused; its CPU LOAD must complete A.
pub(super) fn colour_cpu_load() -> Dump {
    let mut dump = fixture::fixture();
    page_mut(&mut dump, 2).resize(32768, 17);
    page_mut(&mut dump, 2)[32764..32768].copy_from_slice(&0x80000000u32.to_le_bytes());
    for record in &mut dump.records {
        if let Record::Message(m) = record {
            if m[6..8] == 0x20u16.to_le_bytes() && m[40..44] == 2u32.to_le_bytes() {
                m[28..36].copy_from_slice(&32768u64.to_le_bytes());
            }
        }
    }
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        let draw = words[at - 3..at].to_vec();
        let mut extra = vec![];
        acquire(&mut extra);
        context(&mut extra, reg::CB_COLOR0_PITCH, 15);
        context(&mut extra, reg::CB_COLOR0_SLICE, 127);
        context(&mut extra, reg::CB_BLEND0_CONTROL, 0x40000101); // ONE + ONE
        extra.extend(draw);
        words.splice(at..at, extra);
    });
    let Record::Message(message) = dump.records.pop().unwrap() else {
        panic!("submit")
    };
    let Some(Ok((
        _,
        opgpu_vhost::proto::Message::Submit {
            ctx,
            queue,
            submit_id,
            flip_token,
            packets,
        },
    ))) = opgpu_vhost::proto::Message::parse(&message)
    else {
        panic!("submit")
    };
    let mut ibs: Vec<_> = packets
        .iter()
        .map(|p| Ib {
            va: p.va,
            dwords: p.dwords,
            kind: p.kind,
        })
        .collect();
    ibs.push(Ib {
        va: fixture::TARGET + 32764,
        dwords: 1,
        kind: 0,
    });
    dump.records.push(Record::Message(dump::submit_message(
        &Submit {
            ctx,
            queue,
            submit_id,
            flip_token,
            flags: 0,
            ibs,
        },
        3,
    )));
    dump
}
// The second PS reads four GPU-produced payload bytes via a partial-page alias.
// Its metadata and code remain independent; copying the mirror requires a cut
// after depth preparation. LESS must still reject the .75 fragment against .5.
pub(super) fn copied_payload_with_depth() -> Dump {
    let mut dump = super::super::draw_coverage::depth_fault_prefix_fixtures(false)[1].clone();
    // d32_only_fixture masks CB. This case needs a real colour producer,
    // otherwise the payload alias is independent and no copied-payload cut exists.
    edit_register(&mut dump, reg::CB_TARGET_MASK, 15);
    let alias = 0x2_1000_0004u64;
    page_mut(&mut dump, 0)[768..772].copy_from_slice(&0x7e0002f2u32.to_le_bytes());
    page_mut(&mut dump, 0)[772..776].copy_from_slice(&0x7e020280u32.to_le_bytes());
    edit_fixture_ib(&mut dump, |words| {
        let first = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        let mut barrier = vec![];
        acquire(&mut barrier);
        words.splice(first..first, barrier);
        let second = words
            .iter()
            .rposition(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let mut extra = vec![];
        context(&mut extra, reg::DB_DEPTH_CONTROL, 0x12);
        for (r, value) in [
            (reg::SPI_SHADER_USER_DATA_PS_0, alias as u32),
            (reg::SPI_SHADER_USER_DATA_PS_0 + 1, (alias >> 32) as u32),
        ] {
            extra.extend([pkt3(opcode::SET_SH_REG, 1, false), r - 0x2c00, value]);
        }
        words.splice(second..second, extra);
    });
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &Map {
            va: alias,
            size: 16,
            attr: GPU_READ,
            backing: 2,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(submit);
    dump
}
pub(super) fn stencil_only_unmapped_z_write() -> Dump {
    let mut dump = super::super::draw_coverage::depth_fault_prefix_fixtures(true)[0].clone();
    edit_register(&mut dump, reg::DB_DEPTH_CONTROL, 0x00700773); // Z test, no Z write; S REPLACE
    edit_register(&mut dump, reg::DB_Z_WRITE_BASE, 0xdead0000 >> 8);
    // The actual Z read plane is readable only. The output ledger must use
    // stencil write authority and must never probe the unused Z destination.
    for record in &mut dump.records {
        if let Record::Message(m) = record {
            if m[6..8] == 0x20u16.to_le_bytes() && m[40..44] == 4u32.to_le_bytes() {
                m[36..40].copy_from_slice(&GPU_READ.to_le_bytes());
            }
        }
    }
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        let mut barrier = vec![];
        acquire(&mut barrier);
        words.splice(at..at, barrier);
    });
    dump
}
pub(super) fn depth_cpu_load() -> Dump {
    let mut dump = super::super::draw_coverage::depth_fault_prefix_fixtures(true)[1].clone();
    page_mut(&mut dump, 0)[768..772].copy_from_slice(&0x7e0002f2u32.to_le_bytes());
    page_mut(&mut dump, 0)[772..776].copy_from_slice(&0x7e020280u32.to_le_bytes());
    let alias = 0x2_2000_0100u64;
    edit_fixture_ib(&mut dump, |words| {
        let first = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap()
            + 3;
        let mut barrier = vec![];
        acquire(&mut barrier);
        words.splice(first..first, barrier);
        let second = words
            .iter()
            .rposition(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let mut extra = vec![];
        context(&mut extra, reg::DB_DEPTH_CONTROL, 0x00700713);
        context(&mut extra, reg::DB_Z_READ_BASE, (alias >> 8) as u32);
        context(&mut extra, reg::PA_CL_VPORT_ZSCALE, 0);
        context(&mut extra, reg::PA_CL_VPORT_ZOFFSET, 0.4f32.to_bits());
        extra.extend([
            pkt3(opcode::SET_SH_REG, 1, false),
            reg::SPI_SHADER_USER_DATA_PS_0 - 0x2c00,
            0x4200,
        ]);
        words.splice(second..second, extra);
    });
    // The second view starts 256 bytes into a VA page. The differential
    // backing refuses its short import while the producer's aligned full-page
    // LOAD remains imported. This makes the CPU fallback deterministic.
    let submit = dump.records.pop().unwrap();
    dump.records.push(Record::Message(dump::map_message(
        2,
        &Map {
            va: alias,
            size: 16384,
            attr: GPU_READ,
            backing: 4,
            backing_offset: 0,
        },
        2,
    )));
    dump.records.push(submit);
    dump
}

// Two native versions of one attachment precede a real shader Memory fault.
// Additive blending makes the second colour differ from the first; repeating
// identical opaque output would conceal a stale-prefix publication.
pub(super) fn resident_fault_prefix(stencil: bool) -> Dump {
    let mut dump = super::super::draw_coverage::depth_fault_prefix_fixtures(stencil)[2].clone();
    edit_register(&mut dump, reg::CB_TARGET_MASK, 15);
    edit_register(&mut dump, reg::CB_BLEND0_CONTROL, 0x40000101);
    edit_fixture_ib(&mut dump, |words| {
        let at = words
            .iter()
            .position(|&w| w == pkt3(opcode::DRAW_INDEX_AUTO, 1, false))
            .unwrap();
        let draw = words[at..at + 3].to_vec();
        let mut extra = Vec::new();
        acquire(&mut extra);
        context(&mut extra, reg::PA_CL_VPORT_ZSCALE, 0.0f32.to_bits());
        context(&mut extra, reg::PA_CL_VPORT_ZOFFSET, 0.25f32.to_bits());
        context(&mut extra, reg::DB_STENCILREFMASK, 0x01ff_ff3f);
        context(&mut extra, reg::DB_STENCILREFMASK_BF, 0x01ff_ff3f);
        extra.extend(draw);
        acquire(&mut extra);
        words.splice(at + 3..at + 3, extra);
    });
    dump
}
