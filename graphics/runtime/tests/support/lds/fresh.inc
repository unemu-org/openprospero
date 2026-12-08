// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of fresh.s.
vec![
    0xbefc03c1, // s_mov_b32 m0, -1
    0x34020082, // v_lshlrev_b32_e32 v1, 2, v0
    0xd8d80000, 0x02000001, // ds_read_b32 v2, v1
    0x8f058604, // s_lshl_b32 s5, s4, 6
    0x4a060005, // v_add_i32_e32 v3, vcc, s5, v0
    0x80068104, // s_add_u32 s6, s4, 1
    0x7e080206, // v_mov_b32_e32 v4, s6
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xd8340000, 0x00000401, // ds_write_b32 v1, v4
    0xe0702000, 0x80000203, // buffer_store_dword v2, v3, s[0:3], 0 idxen
    0xbf810000, // s_endpgm
]
