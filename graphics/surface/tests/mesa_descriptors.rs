// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Descriptors and target registers built with Mesa's macros, the way radeonsi/radv build
//! them, around surfaces AddrLib laid out (`tests/data/addrlib_mips.txt`, `oracle/build.sh`):
//! each is resolved and every level compared with AddrLib's.

use opgpu_drawstate::descriptor::ImageRsrc;
use opgpu_drawstate::state::{ColorTarget, DepthTarget};
use opgpu_surface::resolve::{color_target, depth_plane, image, Refusal};
use opgpu_surface::{MipError, Resolved};
use opgpu_tiling::{RowSize, Tables};

const DATA: &str = include_str!("data/addrlib_mips.txt");

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap()
}

fn is_rotated_128(r: &Result<Resolved, Refusal>) -> bool {
    matches!(
        r,
        Err(Refusal::Mip(MipError::Tiling(
            _,
            opgpu_tiling::Error::UnsupportedElement(opgpu_tiling::MicroTileMode::Rotated, 16)
        )))
    )
}

#[test]
fn tsharps_resolve_to_addrlib_chains() {
    let tables = Tables::liverpool(RowSize::Kib2);
    let lines: Vec<&str> = DATA.lines().collect();
    let (mut checked, mut levels, mut skipped) = (0, 0, 0);
    let mut i = 0;
    while i < lines.len() {
        if !lines[i].starts_with("C ") {
            i += 1;
            continue;
        }
        let header = lines[i];
        let t: Vec<u32> = lines[i + 1].split_whitespace().skip(1).map(hex).collect();
        let mut want = Vec::new();
        i += 2;
        while i < lines.len() && lines[i].starts_with("L ") {
            let p: Vec<u64> = lines[i]
                .split_whitespace()
                .skip(1)
                .map(|v| v.parse().unwrap())
                .collect();
            want.push(p);
            i += 1;
        }
        let rsrc = ImageRsrc(t.try_into().unwrap());
        let r = image(&tables, &rsrc);
        if is_rotated_128(&r) {
            skipped += 1;
            continue;
        }
        let r = r.unwrap_or_else(|e| panic!("{header}: {e:?}"));
        assert_eq!(r.base, rsrc.base(), "{header}");
        assert_eq!(r.levels.len(), want.len(), "{header}");
        for (g, w) in r.levels.iter().zip(&want) {
            let ours = [
                u64::from(g.level),
                u64::from(g.tile_index),
                u64::from(g.pitch),
                u64::from(g.height),
                u64::from(g.slices),
                u64::from(g.base_align),
                g.size,
                g.offset,
            ];
            let theirs = [w[0], w[1], w[3], w[4], w[5], w[6], w[7], w[8]];
            assert_eq!(ours, theirs, "{header} level {}", w[0]);
            levels += 1;
        }
        let last = want.last().unwrap();
        assert_eq!(r.bytes, last[8] + last[7], "{header}");
        checked += 1;
    }
    assert_eq!(checked + skipped, 1191);
    assert_eq!(skipped, 92);
    assert!(levels > 9000, "{levels}");
}

#[test]
fn colour_targets_resolve_to_addrlib_level_zero() {
    let tables = Tables::liverpool(RowSize::Kib2);
    let mut n = 0;
    for line in DATA.lines().filter(|l| l.starts_with("CB ")) {
        let parts: Vec<&str> = line.split('|').collect();
        let r: Vec<u32> = parts[1].split_whitespace().map(hex).collect();
        let w: Vec<u64> = parts[2]
            .split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect();
        let t = ColorTarget {
            slot: 0,
            base: r[0],
            pitch: r[1],
            slice: r[2],
            view: r[3],
            info: r[4],
            attrib: r[5],
            blend: 0,
            write_mask: 0xF,
        };
        let res = color_target(&tables, &t);
        if is_rotated_128(&res) {
            continue;
        }
        let res = res.unwrap_or_else(|e| panic!("{line}: {e:?}"));
        let l = &res.levels[0];
        assert_eq!(
            [
                u64::from(l.pitch),
                u64::from(l.height),
                u64::from(l.base_align),
                l.size
            ],
            [w[0], w[1], w[2], w[3]],
            "{line}"
        );
        assert_eq!(res.base, u64::from(r[0]) << 8);
        n += 1;
    }
    assert_eq!(n, 250);
}

#[test]
fn depth_targets_resolve_to_addrlib_level_zero() {
    let tables = Tables::liverpool(RowSize::Kib2);
    let mut n = 0;
    for line in DATA.lines().filter(|l| l.starts_with("DB ")) {
        let parts: Vec<&str> = line.split('|').collect();
        let r: Vec<u32> = parts[1].split_whitespace().map(hex).collect();
        let w: Vec<u64> = parts[2]
            .split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect();
        let d = DepthTarget {
            z_info: r[0],
            stencil_info: 0,
            depth_info: r[1],
            z_read_base: r[2],
            z_write_base: r[2],
            stencil_read_base: 0,
            stencil_write_base: 0,
            size: r[3],
            slice: r[4],
            view: r[5],
            htile_base: 0,
        };
        assert!(d.size_consistent(), "{line}");
        let res = depth_plane(&tables, &d).unwrap_or_else(|e| panic!("{line}: {e:?}"));
        let l = &res.levels[0];
        assert_eq!(
            [
                u64::from(l.pitch),
                u64::from(l.height),
                u64::from(l.base_align),
                l.size
            ],
            [w[0], w[1], w[2], w[3]],
            "{line}"
        );
        n += 1;
        // The same registers with a different macro row in DB_DEPTH_INFO are refused.
        let mut bad = d;
        bad.depth_info ^= 1 << 13;
        if res.levels[0].layout.macro_geometry().is_some() {
            assert_eq!(
                depth_plane(&tables, &bad),
                Err(Refusal::TileConfig("BANK_WIDTH")),
                "{line}"
            );
        }
    }
    assert_eq!(n, 84);
}
