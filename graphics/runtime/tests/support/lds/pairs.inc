// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of pairs.s.
vec![
    0xbefc03c1, // s_mov_b32 m0, -1
    0xe0302000, 0x80000300, // buffer_load_dword v3, v0, s[0:3], 0 idxen
    0x34020083, // v_lshlrev_b32_e32 v1, 3, v0
    0x3a0400ff, 0x000000ff, // v_xor_b32_e32 v2, 0xff, v0
    0x34040483, // v_lshlrev_b32_e32 v2, 3, v2
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0x4a080103, // v_add_i32_e32 v4, vcc, v3, v0
    0xd8380100, 0x00040301, // ds_write2_b32 v1, v3, v4 offset1:1
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbf8a0000, // s_barrier
    0xd9d80000, 0x05000002, // ds_read_b64 v[5:6], v2
    0xd8dc0100, 0x07000002, // ds_read2_b32 v[7:8], v2 offset1:1
    0x34120084, // v_lshlrev_b32_e32 v9, 4, v0
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0701000, 0x80010509, // buffer_store_dword v5, v9, s[4:7], 0 offen
    0xe0701004, 0x80010609, // buffer_store_dword v6, v9, s[4:7], 0 offen offset:4
    0xe0701008, 0x80010709, // buffer_store_dword v7, v9, s[4:7], 0 offen offset:8
    0xe070100c, 0x80010809, // buffer_store_dword v8, v9, s[4:7], 0 offen offset:12
    0xbf810000, // s_endpgm
]
