// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The unemups4 tiling tests (`crates/core/src/tiling.rs`, commit 6774735) that still state a
//! fact after the port, rewritten against this crate's API. The per-title numbers in them are
//! console measurements (captured descriptors), kept as evidence that the driver's table is the
//! one the console runs; the classification heuristics they used to justify are gone (see
//! `docs/research/port-tiling.md`). The micro-tile tests live in `src/micro.rs`.

use opgpu_tiling::*;

fn layout(tile_index: u8, element_bytes: u32, pitch: u32, height: u32) -> Layout {
    Layout::new(
        &Tables::liverpool(RowSize::Kib2),
        Surface {
            tile_index,
            element_bytes,
            pitch,
            height,
        },
    )
    .unwrap_or_else(|e| panic!("slot {tile_index} {element_bytes} B {pitch}x{height}: {e:?}"))
}

/// unemups4 `thin1d_offset_walks_tiles_row_major_then_within`.
#[test]
fn thin1d_offset_walks_tiles_row_major_then_within() {
    let l = layout(13, 4, 16, 16);
    assert_eq!(l.offset(0, 0, 0), 0);
    assert_eq!(l.offset(8, 0, 0), 64 * 4);
    assert_eq!(l.offset(0, 8, 0), 128 * 4);
}

/// unemups4 `ln_index_13_pitches_are_impossible_for_macro_tiling` and
/// `macro2d_geometry_reproduces_ln_index_14_surface_alignments`: the (width, stored pitch) and
/// (height, stored rows) pairs a captured title programs on slots 13 and 14 are exactly the
/// alignments the table gives those slots.
#[test]
fn captured_slot_13_and_14_extents_match_the_table() {
    let s13 = layout(13, 4, 8, 8);
    for (w, pitch) in [
        (1, 8),
        (32, 32),
        (45, 48),
        (64, 64),
        (128, 128),
        (129, 136),
        (436, 440),
        (1024, 1024),
    ] {
        assert_eq!(
            u32::next_multiple_of(w, s13.pitch_align()),
            pitch,
            "slot 13, {w} wide"
        );
    }
    for bytes in [4, 8] {
        let s14 = layout(14, bytes, 128, 64);
        assert_eq!(
            (s14.pitch_align(), s14.height_align()),
            (128, 64),
            "slot 14 at {bytes} B"
        );
        for (w, pitch) in [
            (15, 128),
            (120, 128),
            (240, 256),
            (480, 512),
            (960, 1024),
            (1920, 1920),
        ] {
            assert_eq!(
                u32::next_multiple_of(w, s14.pitch_align()),
                pitch,
                "slot 14, {w} wide"
            );
        }
        for (h, rows) in [(17, 64), (68, 128), (135, 192), (540, 576), (1080, 1088)] {
            assert_eq!(
                u32::next_multiple_of(h, s14.height_align()),
                rows,
                "slot 14, {h} tall"
            );
        }
    }
    // 2-byte elements: macro row 1 (stored pitch 128 over 128 rows for a 64x64 target).
    let s14_2 = layout(14, 2, 128, 128);
    assert_eq!((s14_2.pitch_align(), s14_2.height_align()), (128, 128));
    // 16-byte elements: macro row 4 drops to 8 banks, pitch alignment 64 (a 16-byte slot-14
    // target was captured at pitch 64, which no 16-bank row can give).
    let s14_16 = layout(14, 16, 64, 64);
    assert_eq!(s14_16.pitch_align(), 64);
    assert_eq!(s14_16.macro_geometry().unwrap().banks.banks, 8);
    // A 1920x1080 RGBA8 slot-14 target: the captured CB_COLOR*_SLICE size is 8355840 bytes.
    assert_eq!(layout(14, 4, 1920, 1088).slice_bytes(), 8_355_840);
}

/// unemups4 `macro2d_addresses_match_hand_evaluated_addrlib` (slot 14, 4-byte elements).
#[test]
fn macro2d_hand_evaluated_four_byte() {
    let l = layout(14, 4, 128, 64);
    let at = |x, y| l.offset(x, y, 0);
    assert_eq!(at(0, 0), 0);
    assert_eq!(at(1, 0), 4);
    assert_eq!(at(0, 1), 8);
    assert_eq!(at(7, 7), 63 * 4);
    assert_eq!(at(8, 0), 256);
    assert_eq!(at(16, 0), 768);
    assert_eq!(at(0, 8), 256 + (8 << 11));
    let l2 = layout(14, 4, 128, 128);
    assert_eq!(l2.offset(0, 64, 0), (3 << 11) | (1 << 15));
}

/// unemups4 `macro2d_two_byte_addresses_match_hand_evaluated_addrlib` (slot 14, 2 bytes).
#[test]
fn macro2d_hand_evaluated_two_byte() {
    let l = layout(14, 2, 128, 256);
    let at = |x, y| l.offset(x, y, 0);
    assert_eq!(at(0, 0), 0);
    assert_eq!(at(1, 0), 2);
    assert_eq!(at(0, 1), 4);
    assert_eq!(at(7, 7), 63 * 2);
    assert_eq!(at(8, 0), 1 << 8);
    assert_eq!(at(0, 8), 128 | (1 << 8));
    assert_eq!(at(0, 16), (2 << 8) | (8 << 11));
    assert_eq!(at(64, 0), 1 << 11);
    assert_eq!(at(0, 128), (3 << 11) | (1 << 15));
}

/// unemups4 `depth_tile_table_resolves_the_slot_and_refuses_a_split_surface`, with the refusal
/// replaced: the split is now addressed (AddrLib's tile-split arm), and checked against AddrLib
/// in `tests/addrlib.rs`.
#[test]
fn depth_slots_resolve_their_macro_row() {
    // `ps4/depth`: DB_Z_INFO = 0x00102001, slot 1 at Z_16 -> row 1, split 128, no split.
    assert_eq!((0x0010_2001u32 >> 20) & 7, 1);
    let g = layout(1, 2, 128, 128).macro_geometry().unwrap();
    assert_eq!((g.macro_mode_index, g.tile_split_bytes), (1, 128));
    assert_eq!(
        (
            g.banks.bank_width,
            g.banks.bank_height,
            g.banks.macro_aspect,
            g.banks.banks
        ),
        (1, 2, 2, 16)
    );
    // Z_32 on slot 1 tile-splits (256 B micro tile > 128 B split): row 1, two pieces per tile.
    let g = layout(1, 4, 128, 128).macro_geometry().unwrap();
    assert_eq!((g.macro_mode_index, g.tile_split_bytes), (1, 128));
    // Slot 2 at 4 bytes is exactly one 256 B micro tile: row 2, the same row as colour slot 14.
    assert_eq!(
        layout(2, 4, 128, 64).macro_geometry().unwrap().banks,
        layout(14, 4, 128, 64).macro_geometry().unwrap().banks
    );
}

/// unemups4 `depth_slot_5_is_the_one_1d_family_and_addresses_the_rung_1_surface`: the 1D depth
/// slot on the 1920x1080 Z_16 surface `ps4/depth` programs (DB_Z_INFO = 0x00500001).
#[test]
fn depth_slot_5_addresses_the_captured_surface() {
    assert_eq!((0x0050_0001u32 >> 20) & 7, 5);
    let l = layout(5, 2, 1920, 1080);
    assert_eq!(l.tile_mode().array_mode, ArrayMode::Tiled1dThin1);
    for (x, y, want) in [
        (0, 0, 0),
        (1, 0, 2),
        (0, 1, 4),
        (2, 0, 8),
        (0, 2, 16),
        (4, 0, 32),
        (0, 4, 64),
        (7, 7, 126),
        (8, 0, 128),
        (0, 8, 240 * 128),
        (1919, 1079, 4_147_198),
    ] {
        assert_eq!(l.offset(x, y, 0), want, "({x}, {y})");
    }
    // DB_DEPTH_SLICE.SLICE_TILE_MAX = 32399 on that surface: the last micro tile.
    assert_eq!((1920 * 1080) / 64 - 1, 32399);
    // And the 2D slot gives a different address for the same element: the family matters.
    assert_ne!(l.offset(8, 0, 0), layout(1, 2, 1920, 1152).offset(8, 0, 0));
}

/// unemups4 `a_micro_tile_is_one_address_plus_the_element_offset`, as a property: inside a 2D
/// surface whose micro tile fits one pipe interleave (<= 256 B), a micro tile is one address plus
/// the element offset; with 8-byte elements it is not.
#[test]
fn micro_tile_contiguity_holds_exactly_up_to_one_interleave() {
    for (slot, bytes) in [(1u8, 2u32), (2, 4), (14, 1), (14, 2), (14, 4)] {
        let l = layout(slot, bytes, 768, 256);
        for ty in (0..256).step_by(8) {
            for tx in (0..768).step_by(8) {
                let base = l.offset(tx, ty, 0);
                for dy in 0..8 {
                    for dx in 0..8 {
                        let e = u64::from(element_index(l.micro_order(), bytes, dx, dy).unwrap())
                            * u64::from(bytes);
                        assert_eq!(
                            l.offset(tx + dx, ty + dy, 0),
                            base + e,
                            "slot {slot} {bytes} B"
                        );
                    }
                }
            }
        }
    }
    let l = layout(14, 8, 128, 64);
    assert_ne!(
        l.offset(0, 4, 0),
        l.offset(0, 0, 0) + 32 * 8,
        "8-byte micro tile spans four interleaves"
    );
}

/// What unemups4's `effective_tile_kind` assumed — a 2D surface no larger than one micro tile
/// is laid out as 1D thin — holds only while the micro tile fits one pipe interleave.
#[test]
fn a_one_micro_tile_2d_surface_is_not_always_1d() {
    for bytes in [1u32, 2, 4] {
        let (m, d) = (layout(14, bytes, 256, 128), layout(13, bytes, 8, 8));
        for y in 0..8 {
            for x in 0..8 {
                assert_eq!(m.offset(x, y, 0), d.offset(x, y, 0), "{bytes} B ({x},{y})");
            }
        }
    }
    let (m, d) = (layout(14, 8, 128, 64), layout(13, 8, 8, 8));
    assert!((0..8).any(|y| (0..8).any(|x| m.offset(x, y, 0) != d.offset(x, y, 0))));
}

/// unemups4 `macro2d_slice_offset_is_a_flat_stride_plus_a_bank_rotation`: slice n of a 2D
/// surface is a whole-slice stride plus a per-slice bank rotation, nothing else.
#[test]
fn macro2d_slices_are_a_stride_plus_a_bank_rotation() {
    let l = layout(14, 4, 256, 128);
    let stride = l.slice_bytes();
    let bank_mask = 0xf << 11; // 16 banks above 8 pipes above the 256 B interleave
    for (x, y) in [(0, 0), (9, 3), (130, 77), (255, 127)] {
        let (a0, a1) = (l.offset(x, y, 0), l.offset(x, y, 1));
        assert_eq!((a1 - stride) & !bank_mask, a0 & !bank_mask, "({x},{y})");
        let rot = ((a1 - stride) & bank_mask) ^ (a0 & bank_mask);
        assert_eq!(rot >> 11, 7, "slice 1 rotates the bank by numBanks/2 - 1");
    }
}

/// unemups4 `linear_aligned_offset_strides_by_padded_pitch`.
#[test]
fn linear_aligned_strides_by_the_pitch() {
    let l = layout(8, 4, 1536, 4);
    assert_eq!(l.offset(0, 1, 0), 1536 * 4);
    assert_eq!(l.offset(1499, 0, 0), 1499 * 4);
}
