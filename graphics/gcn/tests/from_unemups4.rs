// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Tests carried over from unemups4 (commit 6774735) `crates/gcn/tests/decode.rs`,
//! `src/decoder.rs`, `src/operand.rs` and `src/inst.rs`, with the expected text in LLVM's
//! syntax (unemups4 printed its own: no `_e32`, 64-bit registers as single registers).

use opgpu_gcn::decode::{Body, DecodeError, ExportTarget, Format, SmrdOffset};
use opgpu_gcn::operand::InlineFloat;
use opgpu_gcn::{decode, decode_all, disasm, Operand};

fn text(words: &[u32]) -> String {
    disasm(&decode(words).unwrap())
}

#[test]
fn multi_dword_advances_pc() {
    // v_mov_b32 v1, <literal> ; s_endpgm
    let prog = decode_all(&[0x7e02_02ff, 0x3e80_0000, 0xbf81_0000]).unwrap();
    assert_eq!(prog.len(), 2);
    assert_eq!(prog[0].1.dwords, 2);
    assert!(matches!(
        prog[0].1.body,
        Body::Vop1 {
            src0: Operand::Literal(0x3e80_0000),
            ..
        }
    ));
    assert_eq!(prog[1].0, 2);
    assert_eq!(
        text(&[0x7e02_02ff, 0x3e80_0000]),
        "v_mov_b32_e32 v1, 0x3e800000"
    );
}

#[test]
fn ds_and_flat_are_two_dwords() {
    // unemups4 decoded FLAT as an unknown two-dword word; it is a GFX7 format.
    let ds = decode(&[0xd836_0000, 0x0000_0201]).unwrap();
    assert_eq!((ds.format, ds.dwords), (Format::Ds, 2));
    let flat = decode(&[0xdc30_0000, 0x0100_0002]).unwrap();
    assert_eq!((flat.format, flat.dwords), (Format::Flat, 2));
    assert_eq!(disasm(&flat), "flat_load_dword v1, v[2:3]");
}

#[test]
fn mubuf_literal_soffset_is_an_error() {
    // unemups4 kept Operand::Raw(255); SOFFSET has no literal dword to read.
    assert_eq!(
        decode(&[0xe030_0000, 0xff01_0001]),
        Err(DecodeError::LiteralNotAllowed {
            format: Format::Mubuf,
            field: "SOFFSET"
        })
    );
}

#[test]
fn vop2_madmk_madak_carry_k() {
    let mk = decode(&[0x4000_0501, 0x4049_0fdb]).unwrap();
    assert_eq!(mk.dwords, 2);
    assert!(matches!(
        mk.body,
        Body::Vop2 {
            k: Some(0x4049_0fdb),
            ..
        }
    ));
    assert_eq!(disasm(&mk), "v_madmk_f32 v0, v1, 0x40490fdb, v2");
    assert_eq!(
        text(&[0x4200_0501, 0x4049_0fdb]),
        "v_madak_f32 v0, v1, v2, 0x40490fdb"
    );
}

#[test]
fn smrd_offset_forms_and_literal_width() {
    let imm = decode(&[0xc202_8504]).unwrap();
    assert!(matches!(
        imm.body,
        Body::Smrd {
            offset: SmrdOffset::Imm(4),
            ..
        }
    ));
    let sgpr = decode(&[0xc247_1c03]).unwrap();
    assert!(matches!(
        sgpr.body,
        Body::Smrd {
            offset: SmrdOffset::Sgpr(Operand::Sgpr(3)),
            ..
        }
    ));
    let wide = decode(&[0xc202_84ff, 0x0000_0100]).unwrap();
    assert_eq!(wide.dwords, 2);
    assert!(matches!(
        wide.body,
        Body::Smrd {
            offset: SmrdOffset::Literal(0x100),
            ..
        }
    ));
    assert_eq!(
        decode(&[0xc202_84ff]),
        Err(DecodeError::Truncated {
            format: Format::Smrd,
            need: 2,
            have: 1
        })
    );
}

#[test]
fn sop1_b64_exec_moves() {
    // unemups4 printed "s_mov_b64 s0, exec_lo"; the operands are 64-bit.
    assert_eq!(text(&[0xbe80_047e]), "s_mov_b64 s[0:1], exec");
    assert_eq!(text(&[0xbefe_0a7e]), "s_wqm_b64 exec, exec");
}

#[test]
fn vop3_carries_omod_and_clamp() {
    assert!(text(&[0xd282_0000, 0x0c0e_0501]).ends_with(" mul:2"));
    assert!(text(&[0xd282_0000, 0x1c0e_0501]).ends_with(" div:2"));
    let c = decode(&[0xd282_0800, 0x040e_0501]).unwrap();
    assert!(matches!(c.body, Body::Vop3 { clamp: true, .. }));
}

#[test]
fn vop1_and_vop3_fields() {
    assert_eq!(text(&[0x7e06_6704]), "v_sqrt_f32_e32 v3, v4");
    assert_eq!(text(&[0x7e00_6b00]), "v_sin_f32_e32 v0, v0");
    let mad = decode(&[0xd286_0002, 0x0205_0502]).unwrap();
    assert_eq!((mad.op, mad.name()), (0x143, "v_mad_u32_u24"));
    assert!(matches!(
        mad.body,
        Body::Vop3 {
            src: [Operand::Vgpr(2), Operand::Int(2), Operand::Int(1)],
            ..
        }
    ));
    let fract = decode(&[0xd340_0101, 0x1000_0101]).unwrap();
    assert_eq!(fract.name(), "v_fract_f32");
    assert!(matches!(
        fract.body,
        Body::Vop3 {
            abs: 1,
            omod: 2,
            ..
        }
    ));
}

#[test]
fn vopc_and_vop3_compare_destinations() {
    assert_eq!(text(&[0x7c02_0300]), "v_cmp_lt_f32_e32 vcc, v0, v1");
    assert_eq!(text(&[0x7c08_0300]), "v_cmp_gt_f32_e32 vcc, v0, v1");
    let lt3 = decode(&[0xd002_0010, 0x0002_0300]).unwrap();
    assert!(matches!(
        lt3.body,
        Body::Vop3 {
            vdst: Operand::Sgpr(16),
            ..
        }
    ));
    assert_eq!(disasm(&lt3), "v_cmp_lt_f32_e64 s[16:17], v0, v1");
}

#[test]
fn mubuf_addr64_is_bit_15() {
    let a64 = decode(&[0xe030_8000, 0x8001_0002]).unwrap();
    assert!(matches!(
        a64.body,
        Body::Buffer {
            addr64: true,
            offen: false,
            ..
        }
    ));
    let offen = decode(&[0xe030_1000, 0x8001_0001]).unwrap();
    assert!(matches!(
        offen.body,
        Body::Buffer {
            addr64: false,
            offen: true,
            ..
        }
    ));
}

#[test]
fn s_buffer_load_takes_a_four_sgpr_descriptor() {
    // unemups4 printed "s_buffer_load_dwordx2 s[4:5], s[0:1], 0x0"; the base is a V#.
    assert_eq!(
        text(&[0xc242_0100]),
        "s_buffer_load_dwordx2 s[4:5], s[0:3], 0x0"
    );
    assert_eq!(
        text(&[0xc300_0500]),
        "s_buffer_load_dwordx16 s[0:15], s[4:7], 0x0"
    );
}

#[test]
fn vop2_int_and_lshlrev() {
    assert_eq!(text(&[0x3602_0702]), "v_and_b32_e32 v1, v2, v3");
    assert_eq!(text(&[0x3402_0702]), "v_lshlrev_b32_e32 v1, v2, v3");
}

#[test]
fn operand_codes() {
    use opgpu_gcn::operand::decode as op;
    assert_eq!(op(242, false), Ok(Operand::Float(InlineFloat::One)));
    assert_eq!(op(193, false), Ok(Operand::Int(-1)));
    // unemups4 mapped 104/105, 108-123, 251, 252, 254 to Raw codes.
    assert_eq!(op(104, false), Ok(Operand::FlatScratchLo));
    assert_eq!(op(117, false), Ok(Operand::Ttmp(5)));
    assert_eq!(op(251, false), Ok(Operand::Vccz));
}

#[test]
fn export_targets() {
    let e = |tgt: u32| {
        decode(&[0xf800_0000 | tgt << 4, 0]).map(|i| match i.body {
            Body::Exp { target, .. } => target,
            _ => unreachable!(),
        })
    };
    assert_eq!(e(0), Ok(ExportTarget::Mrt(0)));
    assert_eq!(e(8), Ok(ExportTarget::MrtZ));
    assert_eq!(e(9), Ok(ExportTarget::Null));
    assert_eq!(e(15), Ok(ExportTarget::Pos(3)));
    assert_eq!(e(63), Ok(ExportTarget::Param(31)));
    // unemups4 returned ExportTarget::Raw for these.
    for bad in [10, 11, 16, 31] {
        assert_eq!(e(bad), Err(DecodeError::ReservedExportTarget(bad as u8)));
    }
}
