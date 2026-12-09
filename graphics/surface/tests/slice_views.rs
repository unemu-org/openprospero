// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Colour target views of one slice (`CB_COLOR*_VIEW.SLICE_START = SLICE_MAX > 0`): the
//! resolved surface starts at that slice of the surface at `CB_COLOR*_BASE` (Mesa
//! `ac_init_gfx6_cb_surface`), element for element.

use opgpu_drawstate::state::ColorTarget;
use opgpu_surface::resolve::{color_target, Refusal};
use opgpu_tiling::{Layout, RowSize, Surface, Tables};

fn tables() -> Tables {
    Tables::liverpool(RowSize::Kib2)
}

/// `CB_COLOR*_VIEW` for slices `first..=last`.
fn view(first: u32, last: u32) -> u32 {
    first | last << 13
}

fn target(base: u32, pitch: u32, height: u32, tile: u32, view: u32) -> ColorTarget {
    ColorTarget {
        slot: 0,
        base,
        pitch: pitch / 8 - 1,
        slice: pitch * height / 64 - 1,
        view,
        // COLOR_16_16_16_16 FLOAT, the Little Nightmares cube (CB_COLOR0_INFO 0x40730).
        info: 0x40730,
        attrib: tile | tile << 5,
        blend: 0,
        write_mask: 0xF,
    }
}

fn parent(tile: u8, pitch: u32, height: u32) -> Layout {
    Layout::new(
        &tables(),
        Surface {
            tile_index: tile,
            element_bytes: 8,
            pitch,
            height,
        },
    )
    .unwrap()
}

/// Little Nightmares renders cube faces 1-5 of a 1D-tiled (slot 13) RGBA16F cube, one mip
/// at a time (`BASE` per mip, `VIEW` 0x2001..0xa005, `ATTRIB` 0x1ad). Each face is the
/// surface's slice stride on from `BASE`.
#[test]
fn one_d_cube_faces_are_a_slice_stride_on() {
    for (base, pitch) in [
        (0x8a17000u32, 128u32),
        (0x8a18400, 32),
        (0x8a19580, 64),
        (0x8a19ad0, 8),
    ] {
        let whole = parent(13, pitch, pitch);
        for face in 1..6 {
            let t = target(base, pitch, pitch, 13, view(face, face));
            assert_eq!(
                t.view,
                [0x2001, 0x4002, 0x6003, 0x8004, 0xa005][face as usize - 1]
            );
            let r = color_target(&tables(), &t).unwrap();
            assert_eq!(
                r.base,
                (u64::from(base) << 8) + u64::from(face) * whole.slice_bytes()
            );
            assert_eq!(r.bytes, whole.slice_bytes());
            assert_eq!(r.view_slices, (face, face));
            let l = &r.levels[0];
            assert_eq!((l.slices, l.offset), (1, 0));
            for y in 0..pitch {
                for x in 0..pitch {
                    assert_eq!(
                        r.base + l.layout.offset(x, y, 0),
                        (u64::from(base) << 8) + whole.offset(x, y, face)
                    );
                }
            }
        }
    }
}

/// A 2D view keeps the parent's per-slice bank rotation (also for several slices).
#[test]
fn two_d_views_keep_the_parent_bank_rotation() {
    let whole = parent(14, 128, 128);
    let base = 0x0100_0000u32;
    for (first, last) in [(1, 1), (5, 5), (3, 7), (16, 16)] {
        let r = color_target(&tables(), &target(base, 128, 128, 14, view(first, last))).unwrap();
        assert_eq!(r.levels[0].slices, last - first + 1);
        assert_eq!(r.levels[0].layout.first_slice(), first);
        for z in 0..=last - first {
            for (x, y) in [(0, 0), (9, 3), (77, 100), (127, 127)] {
                assert_eq!(
                    r.base + r.levels[0].layout.offset(x, y, z),
                    (u64::from(base) << 8) + whole.offset(x, y, first + z)
                );
            }
        }
    }
    // Slice 0 views are the unchanged surface.
    let r = color_target(&tables(), &target(base, 128, 128, 14, 0)).unwrap();
    assert_eq!((r.base, r.levels[0].layout), (u64::from(base) << 8, whole));
}

/// A `SLICE.TILE_MAX` stride that is not the layout's pitch * height is refused by name.
#[test]
fn a_cb_slice_stride_other_than_the_layout_is_refused() {
    let mut t = target(0x0100_0000, 64, 64, 13, view(2, 2));
    // 73 rows of 64 pixels: the 1D layout pads the slice to 80 rows, the CB does not.
    t.slice = 73 * 64 / 64 - 1;
    assert_eq!(color_target(&tables(), &t), Err(Refusal::SliceView(2)));
    t.view = 0;
    assert!(color_target(&tables(), &t).is_ok());
}
