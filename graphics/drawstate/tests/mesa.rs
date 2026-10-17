// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Known answers from Mesa's `amdgfxregs.h` (`tests/data/mesa_fields.txt`, written by
//! `oracle/build.sh`): every decoded register address, field mask and enum value, and
//! register words built with Mesa's `S_xxx_` macros the way radeonsi/radv build them.

use opgpu_drawstate::regs::{reg, DECODED_TYPES};
use opgpu_drawstate::Field;

const DATA: &str = include_str!("data/mesa_fields.txt");

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap_or_else(|_| panic!("{s}"))
}

fn fields_of(reg_name: &str) -> &'static [Field] {
    DECODED_TYPES
        .iter()
        .find(|(n, ..)| *n == reg_name)
        .map(|(_, _, _, f)| *f)
        .unwrap_or_else(|| panic!("{reg_name} has no fields here"))
}

fn field(reg_name: &str, name: &str) -> Field {
    *fields_of(reg_name)
        .iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("{reg_name}.{name}"))
}

#[test]
fn addresses_masks_and_enums_match_amdgfxregs() {
    let (mut regs, mut fields, mut enums, mut cases) = (0, 0, 0, 0);
    let mut mismatches = Vec::new();
    let mut widened_fields = Vec::new();
    for line in DATA.lines().filter(|l| !l.starts_with('#')) {
        let p: Vec<&str> = line.split_whitespace().collect();
        match p[0] {
            "REG" => {
                let (name, at, r) = (p[1], hex(p[2]), hex(p[3]));
                assert_eq!(at, r, "{name}: gfx7.json vs R_ macro");
                if let Some((_, _, our, _)) = DECODED_TYPES.iter().find(|(n, ..)| *n == name) {
                    assert_eq!(*our, at, "{name}");
                }
                if !name.starts_with("SQ_") {
                    assert_eq!(
                        opgpu_drawstate::catalog::index(name),
                        Some(at / 4),
                        "{name}"
                    );
                }
                regs += 1;
            }
            "FIELD" => {
                // amdgfxregs.h holds one macro per field across all generations; where a
                // later chip widened a field the macro is wider than GFX7's. Accept only that:
                // same low bit, GFX7's bits a subset of the macro's.
                let ours = field(p[1], p[2]).mask();
                let theirs = hex(p[3]);
                if ours != theirs {
                    let widened =
                        ours & !theirs == 0 && ours.trailing_zeros() == theirs.trailing_zeros();
                    if widened {
                        widened_fields.push(format!("{}.{}", p[1], p[2]));
                    } else {
                        mismatches.push(format!(
                            "{}.{} gfx7.json {ours:#x} macro {theirs:#x}",
                            p[1], p[2]
                        ));
                    }
                }
                fields += 1;
            }
            "ENUM" => {
                let f = field(p[1], p[2]);
                assert_eq!(
                    f.value_name(hex(p[4])),
                    Some(p[3]),
                    "{}.{} {}",
                    p[1],
                    p[2],
                    p[3]
                );
                enums += 1;
            }
            "CASE" => cases += 1,
            other => panic!("{other}"),
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    // Widened after GFX7 (gfx9.json / gfx10.json); GFX6-8 agree with gfx7.json.
    assert_eq!(
        widened_fields,
        [
            "PA_SC_WINDOW_SCISSOR_TL.TL_X",
            "PA_SC_WINDOW_SCISSOR_BR.BR_X",
            "PA_SC_WINDOW_SCISSOR_BR.BR_Y",
            "PA_SC_GENERIC_SCISSOR_TL.TL_X",
            "PA_SC_GENERIC_SCISSOR_BR.BR_X",
            "PA_SC_GENERIC_SCISSOR_BR.BR_Y",
            "PA_SC_VPORT_SCISSOR_0_TL.TL_X",
            "PA_SC_VPORT_SCISSOR_0_BR.BR_X",
            "PA_SC_VPORT_SCISSOR_0_BR.BR_Y",
            "CB_COLOR0_VIEW.SLICE_START",
            "SQ_IMG_RSRC_WORD4.PITCH",
        ]
    );
    assert_eq!(regs, 136);
    assert!(
        fields > 500 && enums > 600,
        "{fields} fields, {enums} enum values"
    );
    assert_eq!(cases, 28);
}

#[test]
fn words_built_by_mesa_decode_to_their_inputs() {
    for line in DATA.lines().filter(|l| l.starts_with("CASE")) {
        let p: Vec<&str> = line.split_whitespace().collect();
        let (case, reg_name, word) = (p[1], p[2], hex(p[3]));
        for kv in &p[4..] {
            let (k, v) = kv.split_once('=').unwrap();
            assert_eq!(
                field(reg_name, k).get(word),
                hex(v),
                "{case}: {reg_name}.{k}"
            );
        }
    }
}

#[test]
fn derived_accessors_on_mesa_words() {
    use opgpu_drawstate::state::{ColorTarget, Shader, Stage};
    let case = |name: &str| -> u32 {
        let l = DATA
            .lines()
            .find(|l| l.split_whitespace().nth(1) == Some(name))
            .unwrap();
        hex(l.split_whitespace().nth(3).unwrap())
    };
    let t = ColorTarget {
        slot: 0,
        base: 0x10_0000,
        pitch: case("cb_pitch_1920"),
        slice: case("cb_slice_1920x1088"),
        view: case("cb_view_6"),
        info: case("cb_info_bgra8_srgb"),
        attrib: case("cb_attrib"),
        blend: case("blend_alpha"),
        write_mask: 0xF,
    };
    assert_eq!(t.pitch_px(), 1920);
    assert_eq!(t.height_px(), 1088);
    assert_eq!(t.slices(), (0, 6));
    assert_eq!(t.tile_mode_index(), 8);
    assert!(t.blend_enabled());
    assert_eq!(t.addr(), 0x1000_0000);
    let s = Shader {
        stage: Stage::Vs,
        addr: 0,
        rsrc1: case("vs_rsrc1"),
        rsrc2: case("vs_rsrc2"),
        user_data: vec![],
    };
    assert_eq!((s.vgprs(), s.sgprs(), s.user_sgprs()), (24, 16, 4));
    assert_eq!(reg::CB_COLOR0_INFO, 0x28C70 / 4);
}
