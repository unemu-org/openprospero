// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Every VALU opcode name of the decoder's tables has an explicit entry in the operand-type
//! table (`interp::vop_types`), which decides the VOP3 modifiers on both the interpreter
//! and the recompiler: no name falls through to an integer default.

use opgpu_gcn::interp::vop_types;
use opgpu_gcn::Format;

#[test]
fn every_vector_opcode_has_an_operand_type_entry() {
    let mut missing = Vec::new();
    let mut n = 0;
    for f in [Format::Vop1, Format::Vop2, Format::Vopc, Format::Vop3] {
        for (_, name) in f.table() {
            n += 1;
            if vop_types(name).is_none() {
                missing.push(*name);
            }
        }
    }
    assert!(missing.is_empty(), "no operand-type entry: {missing:?}");
    assert!(vop_types("v_not_an_opcode").is_none());
    assert_eq!(n, 676, "table entries (VOP1, VOP2, VOPC, VOP3)");
}

/// `v_mov_b32` in VOP3 form: ABS/NEG on src0 are admitted (sign-bit operations on the
/// copied pattern, S35); CLAMP, OMOD and modifiers on absent sources are not.
#[test]
fn mov_e64_admits_sign_modifiers_on_src0_only() {
    use opgpu_gcn::interp::modifier_error;
    let t = vop_types("v_mov_b32").unwrap();
    let int_mod = Some("VOP3 modifier on an integer operand or result");
    assert_eq!(modifier_error(t, 0b001, 0, false, 0), None);
    assert_eq!(modifier_error(t, 0, 0b001, false, 0), None);
    assert_eq!(modifier_error(t, 0b001, 0b001, false, 0), None);
    assert_eq!(modifier_error(t, 0, 0, true, 0), int_mod);
    assert_eq!(modifier_error(t, 0, 0, false, 1), int_mod);
    assert_eq!(modifier_error(t, 0b010, 0, false, 0), int_mod);
    assert_eq!(modifier_error(t, 0, 0b100, false, 0), int_mod);
    // The other moves keep the integer entry.
    for name in ["v_movrels_b32", "v_movreld_b32", "v_movrelsd_b32"] {
        assert_eq!(
            modifier_error(vop_types(name).unwrap(), 1, 0, false, 0),
            int_mod
        );
    }
}
