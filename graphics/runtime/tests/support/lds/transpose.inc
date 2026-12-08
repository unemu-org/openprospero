// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of transpose.s.
vec![
    0xbefc03c1, // s_mov_b32 m0, -1
    0x34040284, // v_lshlrev_b32_e32 v2, 4, v1
    0x4a040102, // v_add_i32_e32 v2, vcc, v2, v0
    0xe0302000, 0x80000302, // buffer_load_dword v3, v2, s[0:3], 0 idxen
    0x34080482, // v_lshlrev_b32_e32 v4, 2, v2
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0xd8340000, 0x00000304, // ds_write_b32 v4, v3
    0x340a0084, // v_lshlrev_b32_e32 v5, 4, v0
    0x4a0a0305, // v_add_i32_e32 v5, vcc, v5, v1
    0x340a0a82, // v_lshlrev_b32_e32 v5, 2, v5
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbf8a0000, // s_barrier
    0xd8d80000, 0x06000005, // ds_read_b32 v6, v5
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0702000, 0x80010602, // buffer_store_dword v6, v2, s[4:7], 0 idxen
    0xbf810000, // s_endpgm
]
