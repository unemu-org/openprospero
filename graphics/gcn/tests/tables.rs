// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The opcode tables (from AMD's Sea Islands ISA guide) against two independent compilers:
//! LLVM 21 (which names it accepts for gfx701, `tests/data/llvm_names.txt`) and Mesa ACO
//! (GFX7 opcode numbers, `tests/data/aco_gfx7.txt`).

use std::collections::BTreeMap;

use opgpu_gcn::Format;

fn format(name: &str) -> Format {
    match name {
        "SOP2" => Format::Sop2,
        "SOPK" => Format::Sopk,
        "SOP1" => Format::Sop1,
        "SOPC" => Format::Sopc,
        "SOPP" => Format::Sopp,
        "SMRD" => Format::Smrd,
        "VOP2" => Format::Vop2,
        "VOP1" => Format::Vop1,
        "VOPC" => Format::Vopc,
        "VOP3" => Format::Vop3,
        "VINTRP" => Format::Vintrp,
        "DS" => Format::Ds,
        "MUBUF" => Format::Mubuf,
        "MTBUF" => Format::Mtbuf,
        "MIMG" => Format::Mimg,
        "EXP" => Format::Exp,
        "FLAT" => Format::Flat,
        other => panic!("{other}"),
    }
}

#[test]
fn llvm_accepts_every_opcode_but_four() {
    let rejected: Vec<String> = include_str!("data/llvm_names.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter(|l| l.ends_with(" 0"))
        .map(|l| l.rsplit_once(' ').unwrap().0.to_string())
        .collect();
    // The guide lists VOP3 forms of the lane instructions that LLVM only has as VOP1/VOP2
    // ("e64 variant of this instruction is not supported"), and a DS opcode LLVM lacks.
    assert_eq!(
        rejected,
        [
            "VOP3 257 v_readlane_b32",
            "VOP3 258 v_writelane_b32",
            "VOP3 386 v_readfirstlane_b32",
            "DS 253 ds_condxchg32_rtn_b128",
        ]
    );
    let total = include_str!("data/llvm_names.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .count();
    assert_eq!(total, 1189);
}

/// ACO's GFX7 names that are later renames of the guide's, or VOP3 numbers ACO derives
/// mechanically for instructions that have no VOP3 form.
fn aco_alias(name: &str) -> String {
    let n = name.strip_suffix("_e64").unwrap_or(name);
    match n {
        "v_add_co_u32" => "v_add_i32",
        "v_sub_co_u32" => "v_sub_i32",
        "v_subrev_co_u32" => "v_subrev_i32",
        "v_addc_co_u32" => "v_addc_u32",
        "v_subb_co_u32" => "v_subb_u32",
        "v_subbrev_co_u32" => "v_subbrev_u32",
        other => other,
    }
    .to_string()
}

#[test]
fn aco_numbers_agree() {
    let mut matched = 0;
    let mut not_ours = Vec::new();
    let mut by_format: BTreeMap<String, u32> = BTreeMap::new();
    for l in include_str!("data/aco_gfx7.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
    {
        let p: Vec<&str> = l.split(' ').collect();
        let (f, op, name) = (format(p[0]), p[1].parse::<u16>().unwrap(), p[2]);
        match f.name(op) {
            Some(ours) => {
                assert_eq!(ours, aco_alias(name), "{l}");
                matched += 1;
                *by_format.entry(p[0].to_string()).or_default() += 1;
            }
            None => not_ours.push(l.to_string()),
        }
    }
    assert_eq!(
        not_ours,
        [
            // ACO only; the guide and LLVM 21 have no S_MOV_FED_B32 on GFX7.
            "SOP1 53 s_mov_fed_b32",
            // ACO numbers every VOP2 in VOP3 space; these two have no VOP3 form (LLVM:
            // "e64 variant of this instruction is not supported").
            "VOP3 288 v_madmk_f32",
            "VOP3 289 v_madak_f32",
        ]
    );
    assert_eq!(matched, 1052, "{by_format:?}");
}
