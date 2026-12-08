// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of misaligned.s.
vec![
    0xbefc03c1, // s_mov_b32 m0, -1
    0x7e020282, // v_mov_b32_e32 v1, 2
    0xd8340000, 0x00000001, // ds_write_b32 v1, v0
    0xbf810000, // s_endpgm
]
