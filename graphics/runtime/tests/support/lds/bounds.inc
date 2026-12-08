// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of bounds.s.
vec![
    0xbefc03c1, // s_mov_b32 m0, -1
    0x34020082, // v_lshlrev_b32_e32 v1, 2, v0
    0x4a040081, // v_add_i32_e32 v2, vcc, 1, v0
    0xd8340000, 0x00000201, // ds_write_b32 v1, v2
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbf8a0000, // s_barrier
    0xb07c0100, // s_movk_i32 m0, 0x100
    0xd8d80000, 0x03000001, // ds_read_b32 v3, v1
    0xbefc03c1, // s_mov_b32 m0, -1
    0xd8d80000, 0x04000001, // ds_read_b32 v4, v1
    0x340a0083, // v_lshlrev_b32_e32 v5, 3, v0
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0701000, 0x80000305, // buffer_store_dword v3, v5, s[0:3], 0 offen
    0xe0701004, 0x80000405, // buffer_store_dword v4, v5, s[0:3], 0 offen offset:4
    0xbf810000, // s_endpgm
]
