// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! `Layout::slice_view`: slices `first..` of a surface addressed as a surface of their own
//! (a colour target view with `SLICE_START > 0`) land on exactly the bytes the whole surface
//! gives those slices, element by element and through bulk tile/detile.

use opgpu_tiling::*;

fn tables() -> Tables {
    Tables::liverpool(RowSize::Kib2)
}

/// Every supported slot and element size, small padded extents, slices 1..4 of a 5-slice
/// surface: every element of the view (all slices it keeps) is at the parent's address.
#[test]
fn slice_views_address_exactly_the_parent_slices() {
    let t = tables();
    let (mut checked, mut refused) = (0, 0);
    for idx in 0..32u8 {
        for bytes in [1u32, 2, 4, 8, 16] {
            let Ok(probe) = Layout::new(
                &t,
                Surface {
                    tile_index: idx,
                    element_bytes: bytes,
                    pitch: 4096,
                    height: 4096,
                },
            ) else {
                continue;
            };
            for (w, h) in [(8u32, 8u32), (75, 41), (130, 66)] {
                let surface = Surface {
                    tile_index: idx,
                    element_bytes: bytes,
                    pitch: w.next_multiple_of(probe.pitch_align()),
                    height: h.next_multiple_of(probe.height_align()),
                };
                let l = Layout::new(&t, surface).unwrap();
                for first in 1..5u32 {
                    let Some((delta, view)) = l.slice_view(first) else {
                        // Only a 2D channel stride below a pipe interleave is refused.
                        assert!(l.macro_geometry().is_some(), "slot {idx} {bytes} B");
                        refused += 1;
                        continue;
                    };
                    assert_eq!(delta, u64::from(first) * l.slice_bytes(), "slot {idx}");
                    assert_eq!(view.surface(), l.surface());
                    assert_eq!(view.slice_bytes(), l.slice_bytes());
                    for z in 0..5 - first {
                        for y in 0..surface.height {
                            for x in 0..surface.pitch {
                                assert_eq!(
                                    delta + view.offset(x, y, z),
                                    l.offset(x, y, first + z),
                                    "slot {idx} {bytes} B {w}x{h} first {first} ({x},{y},{z})"
                                );
                            }
                        }
                    }
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 0 && refused < checked, "{checked} {refused}");
}

/// Bulk tile/detile of a view equals the parent's slices: the CPU copy resolves its per-tile
/// bases through the same rotation.
#[test]
fn slice_view_bulk_copies_match_the_parent() {
    let t = tables();
    // The Little Nightmares shapes: slot 13 (1D) 128x128 8-byte cube faces and slot 14 (2D)
    // 128x64 8-byte slices of a 64-slice target; and 4- and 2-byte 2D surfaces.
    for (idx, bytes, pitch, height, slices) in [
        (13u8, 8u32, 128u32, 128u32, 6u32),
        (14, 8, 128, 64, 64),
        (14, 4, 256, 128, 9),
        (10, 2, 512, 128, 5),
    ] {
        let l = Layout::new(
            &t,
            Surface {
                tile_index: idx,
                element_bytes: bytes,
                pitch,
                height,
            },
        )
        .unwrap();
        let size = l.size_bytes(slices) as usize;
        let tiled: Vec<u8> = (0..size).map(|i| (i * 131 % 251) as u8).collect();
        let row = (pitch * height * bytes) as usize;
        let mut all = vec![0u8; row * slices as usize];
        l.detile(&tiled, pitch, height, slices, &mut all).unwrap();
        for first in 1..slices {
            let (delta, view) = l.slice_view(first).unwrap();
            assert_eq!(
                view.first_slice(),
                if l.macro_geometry().is_some() {
                    first
                } else {
                    0
                }
            );
            let delta = delta as usize;
            let src = &tiled[delta..delta + l.slice_bytes() as usize];
            let mut one = vec![0u8; row];
            view.detile(src, pitch, height, 1, &mut one).unwrap();
            assert_eq!(
                one,
                all[first as usize * row..(first as usize + 1) * row],
                "slot {idx} slice {first}"
            );
            let mut back = src.to_vec();
            back.fill(0);
            view.tile(&one, pitch, height, 1, &mut back).unwrap();
            assert_eq!(back, src, "slot {idx} slice {first}: tile");
        }
    }
}

/// A view of a view counts its slices from the parent: views compose.
#[test]
fn slice_views_compose() {
    let l = Layout::new(
        &tables(),
        Surface {
            tile_index: 14,
            element_bytes: 8,
            pitch: 128,
            height: 128,
        },
    )
    .unwrap();
    let (d1, v1) = l.slice_view(3).unwrap();
    let (d2, v2) = v1.slice_view(4).unwrap();
    let (d, v) = l.slice_view(7).unwrap();
    assert_eq!((d1 + d2, v2), (d, v));
    assert_eq!(v.first_slice(), 7);
    assert_eq!(l.slice_view(0).unwrap(), (0, l));
}
