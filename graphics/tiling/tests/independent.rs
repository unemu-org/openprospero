// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Tests derived from the primary sources (the driver's table, AddrLib, a console capture),
//! independent of unemups4's tests.

use opgpu_tiling::*;

fn tables() -> Tables {
    Tables::liverpool(RowSize::Kib2)
}

/// Every slot of the 8-pipe table decodes to the fields the driver names for it (Linux
/// `cik.c`, `cik_tiling_mode_table_init`, `num_pipe_configs == 8`).
#[test]
fn table_slots_decode_to_the_driver_fields() {
    use ArrayMode::*;
    use MicroTileMode::*;
    let t = tables();
    let expect: &[(u8, ArrayMode, MicroTileMode, u32)] = &[
        (0, Tiled2dThin1, Depth, 64),
        (1, Tiled2dThin1, Depth, 128),
        (2, Tiled2dThin1, Depth, 256),
        (3, Tiled2dThin1, Depth, 512),
        (4, Tiled2dThin1, Depth, 2048),
        (5, Tiled1dThin1, Depth, 64),
        (6, PrtTiled2dThin1, Depth, 256),
        (7, PrtTiled2dThin1, Depth, 2048),
        (8, LinearAligned, Display, 1),
        (9, Tiled1dThin1, Display, 1),
        (10, Tiled2dThin1, Display, 2),
        (11, PrtTiledThin1, Display, 2),
        (12, PrtTiled2dThin1, Display, 2),
        (13, Tiled1dThin1, Thin, 1),
        (14, Tiled2dThin1, Thin, 2),
        (16, PrtTiledThin1, Thin, 2),
        (17, PrtTiled2dThin1, Thin, 2),
        (27, Tiled1dThin1, Rotated, 1),
        (28, Tiled2dThin1, Rotated, 2),
        (29, PrtTiledThin1, Rotated, 2),
        (30, PrtTiled2dThin1, Rotated, 2),
    ];
    for &(i, am, mm, split) in expect {
        let m = t.tile_mode(i).unwrap();
        assert_eq!(
            (m.array_mode, m.micro_tile_mode, m.tile_split),
            (am, mm, split),
            "slot {i}"
        );
        let pc = if matches!(i, 11 | 16 | 29) {
            PipeConfig::P8_32x32_8x16
        } else {
            PipeConfig::P8_32x32_16x16
        };
        assert_eq!(m.pipe_config, pc, "slot {i}");
    }
    for i in [15u8, 18, 19, 20, 21, 22, 23, 24, 25, 26, 31] {
        assert_eq!(t.tile_mode_word(i), Some(0), "slot {i}");
    }
    // The 4 KiB arm only changes the two row-size splits.
    let t4 = Tables::liverpool(RowSize::Kib4);
    for i in 0..32u8 {
        let (a, b) = (t.tile_mode(i).unwrap(), t4.tile_mode(i).unwrap());
        if i == 4 || i == 7 {
            assert_eq!(b.tile_split, 4096);
        } else {
            assert_eq!(a, b, "slot {i}");
        }
    }
}

/// The real console's `DB_DEPTH_INFO` (GoldHEN `sceGnmSubmit` capture cited by unemups4 and
/// mesa-ps4: `0x001d0c41`) is slot 0 plus macro row 0, field for field (Mesa `gfx7.json`
/// `DB_DEPTH_INFO`: ARRAY_MODE [7:4], PIPE_CONFIG [12:8], BANK_WIDTH [14:13], BANK_HEIGHT [16:15],
/// MACRO_TILE_ASPECT [18:17], NUM_BANKS [20:19]).
#[test]
fn console_db_depth_info_is_slot_0_and_macro_row_0() {
    let v: u32 = 0x001d_0c41;
    let f = |lo: u32, hi: u32| (v >> lo) & ((1 << (hi - lo + 1)) - 1);
    let slot0 = tables().tile_mode_word(0).unwrap();
    assert_eq!(f(4, 7), (slot0 >> 2) & 0xf, "ARRAY_MODE");
    assert_eq!(f(8, 12), (slot0 >> 6) & 0x1f, "PIPE_CONFIG");
    let row0 = LIVERPOOL_MACROTILE_MODE[0];
    assert_eq!(f(13, 14), row0 & 3, "BANK_WIDTH");
    assert_eq!(f(15, 16), (row0 >> 2) & 3, "BANK_HEIGHT");
    assert_eq!(f(17, 18), (row0 >> 4) & 3, "MACRO_TILE_ASPECT");
    assert_eq!(f(19, 20), (row0 >> 6) & 3, "NUM_BANKS");
}

use opgpu_tiling::table::LIVERPOOL_MACROTILE_MODE;

/// Each slot a PS4 render target or texture can name, with each element size: it resolves (or
/// is refused by name), every element of a 2-slice surface lands inside the surface, no two on
/// the same byte, and tile -> detile is the identity.
#[test]
fn every_supported_slot_round_trips_and_is_a_bijection() {
    let t = tables();
    let mut resolved = 0;
    for idx in 0..32u8 {
        for bytes in [1u32, 2, 4, 8, 16] {
            // A surface extent that is not a multiple of anything, padded the way the layout asks.
            let probe = Layout::new(
                &t,
                Surface {
                    tile_index: idx,
                    element_bytes: bytes,
                    pitch: 4096,
                    height: 4096,
                },
            );
            let l = match probe {
                Ok(l) => l,
                Err(Error::UnprogrammedSlot(_)) | Err(Error::UnsupportedArrayMode(..)) => continue,
                Err(Error::UnsupportedElement(MicroTileMode::Rotated, 16)) => continue,
                Err(e) => panic!("slot {idx} {bytes} B: {e:?}"),
            };
            let (w, h) = (75u32, 41u32);
            let surface = Surface {
                tile_index: idx,
                element_bytes: bytes,
                pitch: w.next_multiple_of(l.pitch_align()),
                height: h.next_multiple_of(l.height_align()),
            };
            let l = Layout::new(&t, surface).unwrap();
            let size = l.size_bytes(2) as usize;
            let mut owner = vec![u32::MAX; size / bytes as usize];
            for z in 0..2 {
                for y in 0..surface.height {
                    for x in 0..surface.pitch {
                        let o = l.offset(x, y, z) as usize;
                        assert_eq!(o % bytes as usize, 0, "slot {idx}: unaligned element");
                        assert!(
                            o + bytes as usize <= size,
                            "slot {idx} {bytes} B: ({x},{y},{z}) at {o} >= {size}"
                        );
                        let cell = &mut owner[o / bytes as usize];
                        assert_eq!(*cell, u32::MAX, "slot {idx} {bytes} B: two elements at {o}");
                        *cell = 0;
                    }
                }
            }
            assert!(
                owner.iter().all(|&c| c == 0),
                "slot {idx} {bytes} B: surface has holes"
            );
            let linear: Vec<u8> = (0..(w * h * 2 * bytes) as usize)
                .map(|i| (i * 131 % 251) as u8)
                .collect();
            let mut tiled = vec![0u8; size];
            l.tile(&linear, w, h, 2, &mut tiled).unwrap();
            let mut back = vec![0u8; linear.len()];
            l.detile(&tiled, w, h, 2, &mut back).unwrap();
            assert_eq!(back, linear, "slot {idx} {bytes} B: round trip");
            resolved += 1;
        }
    }
    // Slots 0-5, 8-10, 13 and 14 at every size; 27 and 28 (rotated) without 16 B.
    assert_eq!(resolved, 11 * 5 + 2 * 4);
}

/// The micro-tiled address of AddrLib, written out for a small case: slot 13 (1D thin),
/// 4-byte elements, pitch 16: element (8, 0) starts the second micro tile, (0, 8) the second
/// row of micro tiles, and (1, 1) is element 3 of the first micro tile.
#[test]
fn one_d_thin_known_answers() {
    let l = Layout::new(
        &tables(),
        Surface {
            tile_index: 13,
            element_bytes: 4,
            pitch: 16,
            height: 16,
        },
    )
    .unwrap();
    assert_eq!(l.offset(0, 0, 0), 0);
    assert_eq!(l.offset(8, 0, 0), 64 * 4);
    assert_eq!(l.offset(0, 8, 0), 128 * 4);
    assert_eq!(l.offset(1, 1, 0), 3 * 4);
    assert_eq!(l.offset(0, 0, 1), 16 * 16 * 4);
}

/// The surfaces AddrLib cannot describe are refused, not guessed.
#[test]
fn refusals() {
    let t = tables();
    let s = |i, b, p, h| Surface {
        tile_index: i,
        element_bytes: b,
        pitch: p,
        height: h,
    };
    assert_eq!(
        Layout::new(&t, s(32, 4, 64, 64)),
        Err(Error::NoSuchSlot(32))
    );
    assert_eq!(
        Layout::new(&t, s(15, 4, 64, 64)),
        Err(Error::UnprogrammedSlot(15))
    );
    assert!(matches!(
        Layout::new(&t, s(12, 4, 128, 64)),
        Err(Error::UnsupportedArrayMode(12, _))
    ));
    assert!(matches!(
        Layout::new(&t, s(14, 3, 128, 64)),
        Err(Error::UnsupportedElement(_, 3))
    ));
    assert_eq!(
        Layout::new(&t, s(14, 4, 120, 64)),
        Err(Error::PitchNotAligned {
            pitch: 120,
            align: 128
        })
    );
    assert_eq!(
        Layout::new(&t, s(14, 4, 128, 60)),
        Err(Error::HeightNotAligned {
            height: 60,
            align: 64
        })
    );
    let l = Layout::new(&t, s(13, 4, 16, 16)).unwrap();
    let mut out = vec![0u8; 16];
    assert_eq!(
        l.detile(&[0u8; 8], 2, 2, 1, &mut out),
        Err(Error::OutOfBounds)
    );
    assert_eq!(
        l.detile(&vec![0u8; 1024], 17, 2, 1, &mut out),
        Err(Error::OutOfBounds)
    );
}
