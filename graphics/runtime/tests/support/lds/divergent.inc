// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of divergent.s.
vec![
    0x7d8800c0, // v_cmp_gt_u32_e32 vcc, 64, v0
    0xbf860002, // s_cbranch_vccz other
    0xbf8a0000, // s_barrier
    0xbf810000, // s_endpgm
    0xbf8a0000, // s_barrier
    0xbf810000, // s_endpgm
]
