// SPDX-License-Identifier: BSD-2-Clause
//! Authored shader shared with the main-translator golden capture.
use opgpu_gcn::opcodes;

pub const MODES: [u32; 8] = [0, 0x10, 0x20, 0x30, 0x100, 0x110, 0x120, 0x130];

// Kept independent of float mode so the same source compiles on main.
const CLASSES: [&str; 14] = [
    "v_add_f32",
    "v_sub_f32",
    "v_subrev_f32",
    "v_mul_f32",
    "v_mad_f32",
    "v_mac_f32",
    "v_fma_f32",
    "v_mul_legacy_f32",
    "v_mad_legacy_f32",
    "v_mac_legacy_f32",
    "v_min_f32",
    "v_max_f32",
    "v_min_legacy_f32",
    "v_max_legacy_f32",
];

pub fn vop(name: &str, dst: u32, src: [u32; 3], variant: u32) -> [u32; 2] {
    let op = opcodes::VOP3.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
    let (abs, neg, omod, clamp) = match variant {
        0 => (0, 0, 0, 0),
        1..=3 => (0, 0, variant, 0),
        4 => (0, 0, 0, 1),
        5 => (5, 3, 0, 0),
        _ => (7, 7, 3, 1),
    };
    [
        0xd000_0000 | dst | op << 17 | abs << 8 | clamp << 11,
        src[0] | src[1] << 9 | src[2] << 18 | omod << 27 | neg << 29,
    ]
}

pub fn shader(mode: u32) -> Vec<u32> {
    let mut code = Vec::new();
    for name in CLASSES {
        // main explicitly refuses FMA with preserved/asymmetric denormals.
        if name == "v_fma_f32" && mode & 0x30 != 0 {
            continue;
        }
        for variant in 0..7 {
            code.extend(vop(name, 10, [256, 257, 258], variant));
        }
    }
    // Positive b/c, fully bounded positive MAD, unit MUL and MAC specializations.
    for (reg, bits) in [(20, 0x3a80_0000), (21, 0x3f00_0000)] {
        code.extend([0x7e00_02ff | reg << 17, bits]); // v_mov_b32 literal
    }
    for src in [
        [256, 276, 277],
        [277, 276, 277],
        [256, 242, 258],
        [242, 256, 258],
    ] {
        code.extend(vop("v_mad_f32", 10, src, 0));
    }
    code.push(0x7e14_0300 | 21); // v_mov_b32 v10, v21
    code.extend(vop("v_mac_f32", 10, [256, 276, 0], 0));
    for name in ["v_madmk_f32", "v_madak_f32"] {
        let op = opcodes::VOP2.iter().find(|(_, n)| *n == name).unwrap().0 as u32;
        code.extend([op << 25 | 10 << 17 | 1 << 9 | 256, 0x3a80_0000]);
    }
    code.push(0xbf81_0000);
    code
}
