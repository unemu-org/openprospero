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
