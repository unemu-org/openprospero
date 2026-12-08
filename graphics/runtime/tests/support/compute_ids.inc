// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of compute_ids.s.
vec![
    0x80878104, // s_sub_u32 s7, s4, 1
    0x80888205, // s_sub_u32 s8, s5, 2
    0x8f088108, // s_lshl_b32 s8, s8, 1
    0x80070807, // s_add_u32 s7, s7, s8
    0x80888306, // s_sub_u32 s8, s6, 3
    0x8f088208, // s_lshl_b32 s8, s8, 2
    0x80070807, // s_add_u32 s7, s7, s8
    0x8f078407, // s_lshl_b32 s7, s7, 4
    0x34060282, // v_lshlrev_b32_e32 v3, 2, v1
    0x4a060103, // v_add_i32_e32 v3, vcc, v3, v0
    0x34080483, // v_lshlrev_b32_e32 v4, 3, v2
    0x4a060903, // v_add_i32_e32 v3, vcc, v3, v4
    0x4a060607, // v_add_i32_e32 v3, vcc, s7, v3
    0xe0702000, 0x80000003, // buffer_store_dword v0, v3, s[0:3], 0 idxen
    0xe0702004, 0x80000103, // buffer_store_dword v1, v3, s[0:3], 0 idxen offset:4
    0xe0702008, 0x80000203, // buffer_store_dword v2, v3, s[0:3], 0 idxen offset:8
    0x7e080204, // v_mov_b32_e32 v4, s4
    0xe070200c, 0x80000403, // buffer_store_dword v4, v3, s[0:3], 0 idxen offset:12
    0x7e080205, // v_mov_b32_e32 v4, s5
    0xe0702010, 0x80000403, // buffer_store_dword v4, v3, s[0:3], 0 idxen offset:16
    0x7e080206, // v_mov_b32_e32 v4, s6
    0xe0702014, 0x80000403, // buffer_store_dword v4, v3, s[0:3], 0 idxen offset:20
    0xbf810000, // s_endpgm
]
