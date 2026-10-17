// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Tests carried over from unemups4 (commit 6774735) `crates/gnm/src/cache/tile/tests.rs`
//! and `vbuf.rs`, restated as surface resolution. Where unemups4's number disagrees with
//! AddrLib the test asserts AddrLib's and says so.
//!
//! Not carried over: detile/upload/cache tests (host side), the zero-copy policy, and the
//! "unprogrammed pitch falls back to align(width, 64)" heuristics, which have no hardware
//! counterpart.

use opgpu_drawstate::descriptor::ImageRsrc;
use opgpu_drawstate::state::ColorTarget;
use opgpu_surface::format::{image_element, Element};
use opgpu_surface::resolve::{color_target, image, Refusal};
use opgpu_tiling::{RowSize, Tables};

fn tables() -> Tables {
    Tables::liverpool(RowSize::Kib2)
}

/// A T# built field by field (gfx7.json `SQ_IMG_RSRC_WORD*`).
#[allow(clippy::too_many_arguments)]
fn tsharp(
    base: u64,
    dfmt: u32,
    w: u32,
    h: u32,
    pitch: u32,
    tile: u32,
    ty: u32,
    depth_field: u32,
    last_level: u32,
) -> ImageRsrc {
    ImageRsrc([
        (base >> 8) as u32,
        ((base >> 40) as u32 & 0xFF) | dfmt << 20,
        (w - 1) | (h - 1) << 14,
        last_level << 16 | tile << 20 | ((last_level > 0) as u32) << 25 | ty << 28,
        depth_field | (pitch - 1) << 13,
        if ty == 10 { 0 } else { depth_field << 13 },
        0,
        0,
    ])
}

fn rt(pitch: u32, height: u32, info: u32, tile: u32) -> ColorTarget {
    ColorTarget {
        slot: 0,
        base: 0x0100_0000,
        pitch: pitch / 8 - 1,
        slice: pitch * height / 64 - 1,
        view: 0,
        info,
        attrib: tile,
        blend: 0,
        write_mask: 0xF,
    }
}

#[test]
fn macro2d_surface_span_matches_the_guest_programmed_size() {
    // 1920 x align(1080, 64) x 4: the size the guest programs for this target.
    let r = color_target(&tables(), &rt(1920, 1088, 10 << 2, 14)).unwrap();
    assert_eq!(r.bytes, 8_355_840);
    let r = color_target(&tables(), &rt(1920, 1088, 12 << 2, 14)).unwrap();
    assert_eq!(r.bytes, 16_711_680);
}

#[test]
fn texel_sizes_follow_the_data_format() {
    // unemups4 TexelSize::from_dfmt, plus the formats it left out (5_9_9_9 is 32-bit,
    // X24_8_32 64-bit, 4_4 8-bit, 6_5_5 16-bit, GB_GR/BG_RG 16-bit in AddrLib).
    for (dfmt, bytes) in [
        (1, 1),
        (3, 2),
        (10, 4),
        (12, 8),
        (14, 16),
        (34, 4),
        (22, 8),
        (57, 1),
        (58, 2),
        (32, 2),
    ] {
        assert_eq!(image_element(dfmt).unwrap().bytes, bytes, "dfmt {dfmt}");
    }
    assert_eq!(
        image_element(35).unwrap(),
        Element {
            bytes: 8,
            block_w: 4,
            block_h: 4
        }
    );
    assert_eq!(
        image_element(37).unwrap(),
        Element {
            bytes: 16,
            block_w: 4,
            block_h: 4
        }
    );
    assert!(
        image_element(13).is_err(),
        "32_32_32 is refused, not guessed"
    );
}

#[test]
fn block_compressed_surfaces_address_blocks_not_texels() {
    // 32x32 BC1 on the 1D slot: 8x8 blocks, one micro tile.
    let t = tsharp(0x1_0000_0000, 35, 32, 32, 32, 13, 9, 0, 0);
    let r = image(&tables(), &t).unwrap();
    assert_eq!((r.levels[0].pitch, r.levels[0].height), (8, 8));
    assert_eq!(r.bytes, 8 * 8 * 8);
    // 1920x1080 BC1: 480 x 272 blocks.
    let t = tsharp(0x1_0000_0000, 35, 1920, 1080, 1920, 13, 9, 0, 0);
    let r = image(&tables(), &t).unwrap();
    assert_eq!(r.bytes, 480 * 272 * 8);
}

#[test]
fn a_volume_strides_its_slices_exactly_as_an_array_does() {
    // unemups4 put an 8x8 8-bit 1D-thin slice at 64 bytes. AddrLib pads a 1D slice to the
    // 256-byte pipe interleave (SiLib::HwlGetSizeAdjustmentMicroTiled: pitch grows to 32),
    // so the stride is 256; volume and array agree.
    let vol = image(&tables(), &tsharp(0x1_0000_0000, 1, 8, 8, 32, 13, 10, 3, 0)).unwrap();
    let arr = image(&tables(), &tsharp(0x1_0000_0000, 1, 8, 8, 32, 13, 13, 3, 0)).unwrap();
    assert_eq!(vol.levels[0].layout.slice_bytes(), 256);
    assert_eq!(vol.bytes, 4 * 256);
    assert_eq!(vol.bytes, arr.bytes);
    // An 8-texel pitch on the T#, as unemups4's surface had, is not what the layout rules
    // give for that surface, and is refused rather than taken.
    assert_eq!(
        image(&tables(), &tsharp(0x1_0000_0000, 1, 8, 8, 8, 13, 10, 3, 0)),
        Err(Refusal::Pitch {
            stated: 8,
            layout: 32
        })
    );
}

#[test]
fn linear_aligned_pitch_follows_the_element_size() {
    // AddrLib: pitch align max(8, 64 / bytes) = 16 for 32-bit, and a slice a multiple of
    // max(64, 256 / bytes) = 64 texels, so a 6x2 surface has pitch 32. unemups4 took a
    // "decoded pitch 8" for it; 8 and 16 are both refused.
    let ok = image(&tables(), &tsharp(0x1_0000_0000, 10, 6, 2, 32, 8, 9, 0, 0)).unwrap();
    assert_eq!(ok.levels[0].pitch, 32);
    for stated in [8, 16] {
        let r = image(
            &tables(),
            &tsharp(0x1_0000_0000, 10, 6, 2, stated, 8, 9, 0, 0),
        );
        assert_eq!(r, Err(Refusal::Pitch { stated, layout: 32 }));
    }
}

#[test]
fn celeste_splash_atlas_tsharp() {
    // unemups4 task-155: 1922-wide atlas, word4 0xf3e000 -> pitch 1952.
    let t = ImageRsrc([
        0x0012_3400,
        10 << 20,
        1921 | 1079 << 14,
        13 << 20 | 9 << 28,
        0x00f3_e000,
        0,
        0,
        0,
    ]);
    let r = image(&tables(), &t).unwrap();
    assert_eq!(r.levels[0].pitch, 1952);
    assert_eq!(r.base, 0x1234_0000);
}
