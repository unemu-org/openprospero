// SPDX-License-Identifier: BSD-2-Clause
//! A 1D tile slot at BASE_LEVEL must not guess the original macro layout.
use opgpu_drawstate::descriptor::ImageRsrc;
use opgpu_surface::{
    format::image_element,
    mip::{chain, ChainInput, Shape},
    resolve::{image, Refusal},
};
use opgpu_tiling::{ArrayMode, RowSize, Tables};

fn descriptor(height: u32, first: u32, last: u32, face: u32) -> ImageRsrc {
    ImageRsrc([
        0x100000 >> 8,
        12 << 20 | 7 << 26,
        127 | (height - 1) << 14,
        4 | 5 << 3 | 6 << 6 | 7 << 9 | first << 12 | last << 16 | 13 << 20 | 1 << 25 | 13 << 28,
        5 | 127 << 13,
        face | face << 13,
        0,
        0,
    ])
}

#[test]
fn nonzero_base_1d_views_agree_with_every_possible_macro_origin() {
    let tables = Tables::liverpool(RowSize::Kib2);
    let mut origins = 0;
    for first in 1..=7 {
        for face in 0..6 {
            for last in [first, 7] {
                let t = descriptor(128, first, last, face);
                let view = image(&tables, &t).unwrap();
                assert_eq!(view.view_levels, (first, last));
                assert_eq!(view.view_slices, (face, face));
                for slot in 0..32 {
                    let m = tables.tile_mode(slot).unwrap();
                    if m.array_mode != ArrayMode::Tiled2dThin1
                        || m.micro_tile_mode != tables.tile_mode(13).unwrap().micro_tile_mode
                    {
                        continue;
                    }
                    let original = chain(
                        &tables,
                        &ChainInput {
                            tile_index: slot,
                            element: image_element(12).unwrap(),
                            base_pitch: 128,
                            height: 128,
                            shape: Shape::Array(6),
                            levels: last + 1,
                            pow2_pad: true,
                        },
                    )
                    .unwrap();
                    if original[0].pitch == 128 && original[first as usize].tile_index == 13 {
                        assert_eq!(view.levels[first as usize..], original[first as usize..]);
                        origins += 1;
                    }
                }
            }
        }
    }
    assert!(origins > 0, "exercises actual 2D to 1D degradation");
}

#[test]
fn different_macro_origin_offsets_stay_refused() {
    let tables = Tables::liverpool(RowSize::Kib2);
    assert_eq!(
        image(&tables, &descriptor(8, 1, 1, 0)),
        Err(Refusal::BaseLevelTiling)
    );
}
