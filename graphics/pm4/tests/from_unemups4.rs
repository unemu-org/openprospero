// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Tests carried over from unemups4 `crates/gnm/src/pm4/{decode,opcodes}.rs` and
//! `crates/gnm/src/state.rs` (commit 6774735), rewritten against this crate's API.
//!
//! Not carried over: `decode_guest_*`, `guest_words_*` and `decode_submit_range_*`. They
//! test the identity mapping (guest pointer used as a host pointer), which chapter 09
//! (S11) removes; [`Walker`] takes bytes plus a VA instead, covered in `walk.rs`.

use opgpu_pm4::header::{pkt0, pkt3, PKT2_NOP_PAD};
use opgpu_pm4::opcode as op;
use opgpu_pm4::words::to_bytes;
use opgpu_pm4::{Item, Op, PacketType, ShadowRegs, Walker, Window};

/// unemups4 `t3_header(op, n)`: `n` is the body length.
fn t3(opcode: u8, body_len: u16) -> u32 {
    pkt3(opcode, body_len - 1, false)
}

fn walk(words: &[u32]) -> Vec<Item<'static>> {
    let bytes: &'static [u8] = Box::leak(to_bytes(words).into_boxed_slice());
    Walker::new(bytes, 0x1000).collect()
}

fn body(item: &Item<'_>) -> Vec<u32> {
    match item {
        Item::Type3 {
            op: Op::Nop { body },
            ..
        }
        | Item::Type3 {
            op: Op::Other { body, .. },
            ..
        } => body.to_vec(),
        Item::Type3 {
            op: Op::Unknown { body, .. },
            ..
        } => body.to_vec(),
        Item::Type0 { values, .. } => values.to_vec(),
        other => panic!("no body in {other:?}"),
    }
}

fn opcode_of(item: &Item<'_>) -> u8 {
    match item {
        Item::Type3 { header, .. } => header.opcode(),
        other => panic!("not Type-3: {other:?}"),
    }
}

#[test]
fn header_type_field() {
    use opgpu_pm4::Header;
    assert_eq!(Header(0x0000_0000).packet_type(), PacketType::Type0);
    assert_eq!(Header(0x4000_0000).packet_type(), PacketType::Type1);
    assert_eq!(Header(0x8000_0000).packet_type(), PacketType::Type2);
    assert_eq!(Header(0xC000_0000).packet_type(), PacketType::Type3);
}

#[test]
fn pm4_header_fields_match_amd_oracle() {
    // Type-2 is header-only (kernel CP_PACKET2 = 0x80000000).
    let items = walk(&[0x8000_0000]);
    assert_eq!(
        items,
        vec![Item::Type2 {
            va: 0x1000,
            header: opgpu_pm4::Header(0x8000_0000)
        }]
    );
    // Type-3 built the kernel way: PACKET3(0x37, 2) -> three body dwords.
    let h3 = (3 << 30) | (0x37 << 8) | (2 << 16);
    let items = walk(&[h3, 0xA, 0xB, 0xC]);
    let Item::Type3 {
        header,
        op: Op::WriteData(w),
        ..
    } = items[0]
    else {
        panic!("{:?}", items[0])
    };
    assert_eq!(header.opcode(), 0x37);
    assert_eq!(header.body_len(), 3);
    assert_eq!((w.control, w.dst_lo, w.dst_hi), (0xA, 0xB, 0xC));
    // Type-0 built the kernel way: PACKET0(0xC0 << 2, 1) -> two values.
    let items = walk(&[pkt0(0xC0, 1), 0x1111_1111, 0x2222_2222]);
    let Item::Type0 { header, .. } = items[0] else {
        panic!()
    };
    assert_eq!(header.type0_base(), 0xC0);
    assert_eq!(header.body_len(), 2);
    assert_eq!(body(&items[0]), vec![0x1111_1111, 0x2222_2222]);
}

#[test]
fn decodes_nop_setctx_draw_sequence() {
    let items = walk(&[
        t3(op::NOP, 2),
        0xAAAA_AAAA,
        0xBBBB_BBBB,
        t3(op::SET_CONTEXT_REG, 2),
        0x10,
        0x1234_5678,
        t3(op::DRAW_INDEX_AUTO, 2),
        3,
        0,
    ]);
    assert_eq!(items.len(), 3);
    assert_eq!(body(&items[0]), vec![0xAAAA_AAAA, 0xBBBB_BBBB]);
    let Item::Type3 {
        op: Op::SetReg(s), ..
    } = items[1]
    else {
        panic!()
    };
    assert_eq!((s.window, s.offset), (Window::Context, 0x10));
    assert_eq!(s.values.to_vec(), vec![0x1234_5678]);
    assert!(matches!(
        items[2],
        Item::Type3 {
            op: Op::DrawIndexAuto {
                count: 3,
                initiator: 0
            },
            ..
        }
    ));
}

#[test]
fn unknown_opcode_is_skipped_not_fatal() {
    assert!(op::name(0xEE).is_none());
    let items = walk(&[t3(0xEE, 1), 0xDEAD_BEEF, t3(op::NOP, 1), 1]);
    assert_eq!(items.len(), 2);
    assert!(matches!(
        items[0],
        Item::Type3 {
            op: Op::Unknown { opcode: 0xEE, .. },
            ..
        }
    ));
    assert_eq!(body(&items[0]), vec![0xDEAD_BEEF]);
    assert_eq!(opcode_of(&items[1]), op::NOP);
}

#[test]
fn truncated_body_stops_gracefully() {
    let items = walk(&[t3(op::SET_SH_REG, 4), 1]);
    assert_eq!(items.len(), 1);
    assert!(matches!(
        items[0],
        Item::Truncated {
            need: 4,
            have: 1,
            ..
        }
    ));
}

#[test]
fn type2_nop_is_header_only() {
    let items = walk(&[PKT2_NOP_PAD, t3(op::NOP, 1), 0x42]);
    assert_eq!(items.len(), 2);
    assert!(matches!(items[0], Item::Type2 { .. }));
    assert_eq!(opcode_of(&items[1]), op::NOP);
}

#[test]
fn stale_type1_filler_is_reported_and_skipped() {
    // unemups4 skipped the dword silently (Little Nightmares leaves 0x40000009 in a
    // recycled ring); here it is reported and the walk continues past it.
    let items = walk(&[
        t3(op::NOP, 1),
        0xAAAA_AAAA,
        0x4000_0009,
        t3(op::SET_SH_REG, 1),
        0xBBBB_BBBB,
    ]);
    assert_eq!(items.len(), 3);
    assert!(matches!(items[1], Item::Type1 { va: 0x1008, .. }));
    assert_eq!(opcode_of(&items[2]), op::SET_SH_REG);
    assert!(!items.iter().any(|i| matches!(i, Item::Truncated { .. })));
}

#[test]
fn a_run_of_type1_fillers_terminates_and_resyncs() {
    let t1 = 1u32 << 30;
    let items = walk(&[t1, t1, t1, t1, t3(op::NOP, 1), 0x1234_5678]);
    assert_eq!(items.len(), 5);
    assert_eq!(opcode_of(&items[4]), op::NOP);
    assert_eq!(walk(&[t1, t1, t1]).len(), 3);
}

#[test]
fn type0_register_run() {
    let items = walk(&[(1 << 16) | 0xC0, 0x1111_1111, 0x2222_2222]);
    assert_eq!(items.len(), 1);
    assert_eq!(body(&items[0]), vec![0x1111_1111, 0x2222_2222]);
}

#[test]
fn empty_buffer_yields_nothing() {
    assert!(walk(&[]).is_empty());
}

#[test]
fn bytes_match_words() {
    let items = walk(&[t3(op::NOP, 1), 0xCAFE_BABE]);
    assert_eq!(body(&items[0]), vec![0xCAFE_BABE]);
}

// opcodes.rs

#[test]
fn name_maps_known_opcode() {
    assert_eq!(op::name(op::NOP), Some("NOP"));
    assert_eq!(op::name(op::DRAW_INDEX_AUTO), Some("DRAW_INDEX_AUTO"));
    assert_eq!(op::name(op::SET_CONTEXT_REG), Some("SET_CONTEXT_REG"));
    assert_eq!(op::name(op::DMA_DATA), Some("DMA_DATA"));
}

#[test]
fn name_unknown_opcode_falls_back_to_none() {
    assert_eq!(op::name(0x00), None);
    assert_eq!(op::name(0xFF), None);
}

#[test]
fn set_reg_base_returns_matching_window() {
    assert_eq!(
        Window::of_set_opcode(op::SET_CONFIG_REG).map(Window::first_dword),
        Some(0x2000)
    );
    assert_eq!(
        Window::of_set_opcode(op::SET_CONTEXT_REG).map(Window::first_dword),
        Some(0xA000)
    );
    assert_eq!(
        Window::of_set_opcode(op::SET_SH_REG).map(Window::first_dword),
        Some(0x2C00)
    );
    assert_eq!(
        Window::of_set_opcode(op::SET_UCONFIG_REG).map(Window::first_dword),
        Some(0xC000)
    );
    assert_eq!(Window::of_set_opcode(op::NOP), None);
    assert_eq!(Window::of_set_opcode(op::DRAW_INDEX_AUTO), None);
}

#[test]
fn corpus_mirror_matches_opcodes() {
    // The 26 opcodes unemups4 named, with their values.
    for (v, n) in [
        (0x10, "NOP"),
        (0x12, "CLEAR_STATE"),
        (0x13, "INDEX_BUFFER_SIZE"),
        (0x15, "DISPATCH_DIRECT"),
        (0x16, "DISPATCH_INDIRECT"),
        (0x26, "INDEX_BASE"),
        (0x27, "DRAW_INDEX_2"),
        (0x28, "CONTEXT_CONTROL"),
        (0x2A, "INDEX_TYPE"),
        (0x2D, "DRAW_INDEX_AUTO"),
        (0x2F, "NUM_INSTANCES"),
        (0x35, "DRAW_INDEX_OFFSET_2"),
        (0x37, "WRITE_DATA"),
        (0x3C, "WAIT_REG_MEM"),
        (0x3F, "INDIRECT_BUFFER"),
        (0x42, "PFP_SYNC_ME"),
        (0x46, "EVENT_WRITE"),
        (0x47, "EVENT_WRITE_EOP"),
        (0x48, "EVENT_WRITE_EOS"),
        (0x49, "RELEASE_MEM"),
        (0x50, "DMA_DATA"),
        (0x58, "ACQUIRE_MEM"),
        (0x68, "SET_CONFIG_REG"),
        (0x69, "SET_CONTEXT_REG"),
        (0x76, "SET_SH_REG"),
        (0x79, "SET_UCONFIG_REG"),
    ] {
        assert_eq!(op::name(v), Some(n));
    }
}

// state.rs (RegFile / GpuState::apply_set_reg)

fn apply(regs: &mut ShadowRegs, words: &[u32]) {
    for it in walk(words) {
        regs.apply(&it).unwrap();
    }
}

#[test]
fn apply_set_reg_lands_values_at_absolute_indices() {
    let mut r = ShadowRegs::new();
    apply(
        &mut r,
        &[t3(op::SET_CONTEXT_REG, 4), 0x10, 0xAA, 0xBB, 0xCC],
    );
    assert_eq!(r.get(0xA010), Some(0xAA));
    assert_eq!(r.get(0xA011), Some(0xBB));
    assert_eq!(r.get(0xA012), Some(0xCC));
    assert_eq!(r.written(Window::Context), 3);
}

#[test]
fn apply_set_reg_routes_to_the_named_bank() {
    let mut r = ShadowRegs::new();
    apply(
        &mut r,
        &[
            t3(op::SET_CONTEXT_REG, 2),
            0,
            1,
            t3(op::SET_SH_REG, 2),
            0,
            2,
            t3(op::SET_UCONFIG_REG, 2),
            0,
            3,
            t3(op::SET_CONFIG_REG, 2),
            0,
            4,
        ],
    );
    assert_eq!(r.get(0xA000), Some(1));
    assert_eq!(r.get(0x2C00), Some(2));
    assert_eq!(r.get(0xC000), Some(3));
    assert_eq!(r.get(0x2000), Some(4));
}

#[test]
fn apply_set_reg_empty_body_is_reported() {
    // unemups4 treated an empty SET body as a no-op; here it is a malformed packet. A
    // PM4 header cannot encode an empty body (count 0 means one dword), so the case only
    // arises when a caller decodes a body it cut itself.
    let h = opgpu_pm4::Header(pkt3(op::SET_CONTEXT_REG, 0, false));
    let op = opgpu_pm4::decode_type3(h, opgpu_pm4::Words::EMPTY);
    assert!(matches!(op, Op::Short { need: 1, .. }));
}

#[test]
fn apply_set_reg_offset_only_writes_nothing() {
    let mut r = ShadowRegs::new();
    apply(&mut r, &[t3(op::SET_SH_REG, 1), 0x40]);
    assert_eq!(r.written(Window::Sh), 0);
}

#[test]
fn clear_state_resets_context_only() {
    // unemups4 cleared all four banks; the CP restores only context registers.
    let mut r = ShadowRegs::new();
    apply(
        &mut r,
        &[
            t3(op::SET_CONTEXT_REG, 2),
            0,
            1,
            t3(op::SET_SH_REG, 2),
            0,
            2,
            t3(op::CLEAR_STATE, 1),
            0,
        ],
    );
    assert_eq!(r.written(Window::Context), 0);
    assert_eq!(r.get(0x2C00), Some(2));
}
