// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Every way a dword stream can fail to decode, and a sweep that the decoder is total.

use opgpu_gcn::decode::{DecodeError, Format};
use opgpu_gcn::{decode, disasm};

#[test]
fn named_errors() {
    assert_eq!(decode(&[]), Err(DecodeError::Empty));
    // [31:26] = 110011 names no format.
    assert_eq!(
        decode(&[0xcc00_0000]),
        Err(DecodeError::ReservedEncoding(0xcc00_0000))
    );
    // SOP1 opcode 0 is not defined.
    assert_eq!(
        decode(&[0xbe80_0000]),
        Err(DecodeError::UnknownOpcode(Format::Sop1, 0))
    );
    // SOP2 with a literal source and no literal dword.
    assert_eq!(
        decode(&[0x8000_00ff]),
        Err(DecodeError::Truncated {
            format: Format::Sop2,
            need: 2,
            have: 1
        })
    );
    // VOP3 is two dwords.
    assert_eq!(
        decode(&[0xd206_0000]),
        Err(DecodeError::Truncated {
            format: Format::Vop3,
            need: 2,
            have: 1
        })
    );
    // VOP3 has no literal.
    assert_eq!(
        decode(&[0xd206_0000, 0x0000_00ff]),
        Err(DecodeError::LiteralNotAllowed {
            format: Format::Vop3,
            field: "SRC0"
        })
    );
    // Reserved operand codes.
    assert_eq!(
        decode(&[0x8000_007d]),
        Err(DecodeError::ReservedOperand {
            format: Format::Sop2,
            field: "SSRC0",
            code: 125
        })
    );
    assert_eq!(
        decode(&[0x7e02_02d1]),
        Err(DecodeError::ReservedOperand {
            format: Format::Vop1,
            field: "SRC0",
            code: 209
        })
    );
    // LDS direct is a vector source only.
    assert_eq!(
        decode(&[0x8000_00fe]),
        Err(DecodeError::ReservedOperand {
            format: Format::Sop2,
            field: "SSRC0",
            code: 254
        })
    );
}

/// A deterministic pseudo-random sweep: every first dword either decodes with a length the
/// stream holds and a disassembly, or returns an error; nothing panics.
#[test]
fn decoder_is_total() {
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as u32
    };
    let (mut ok, mut err) = (0, 0);
    for _ in 0..400_000 {
        let w = [next(), next(), next()];
        match decode(&w) {
            Ok(i) => {
                assert!((1..=3).contains(&usize::from(i.dwords)));
                assert!(!disasm(&i).is_empty());
                ok += 1;
            }
            Err(_) => err += 1,
        }
    }
    assert!(ok > 100_000 && err > 10_000, "{ok} {err}");
}
