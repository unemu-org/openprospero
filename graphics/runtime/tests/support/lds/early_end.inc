// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of early_end.s.
vec![
    0xbefc03c1, // s_mov_b32 m0, -1
    0x34020082, // v_lshlrev_b32_e32 v1, 2, v0
    0x2c0a0086, // v_lshrrev_b32_e32 v5, 6, v0
    0x7d840a04, // v_cmp_eq_u32_e32 vcc, s4, v5
    0xbf870001, // s_cbranch_vccnz live
    0xbf810000, // s_endpgm
    0x360c00bf, // v_and_b32_e32 v6, 63, v0
    0x340c0c82, // v_lshlrev_b32_e32 v6, 2, v6
    0xd8340000, 0x00000006, // ds_write_b32 v6, v0
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbf8a0000, // s_barrier
    0x3a0400bf, // v_xor_b32_e32 v2, 63, v0
    0x360404bf, // v_and_b32_e32 v2, 63, v2
    0x34040482, // v_lshlrev_b32_e32 v2, 2, v2
    0xd8d80000, 0x03000002, // ds_read_b32 v3, v2
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbf8a0000, // s_barrier
    0xe0702000, 0x80000300, // buffer_store_dword v3, v0, s[0:3], 0 idxen
    0xbf810000, // s_endpgm
]
