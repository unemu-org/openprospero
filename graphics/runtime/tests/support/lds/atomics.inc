// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of atomics.s.
vec![
    0xbefc03c1, // s_mov_b32 m0, -1
    0x7e020280, // v_mov_b32_e32 v1, 0
    0x7e040281, // v_mov_b32_e32 v2, 1
    0x7e0602c1, // v_mov_b32_e32 v3, -1
    0xd8380100, 0x00010101, // ds_write2_b32 v1, v1, v1 offset1:1
    0xd8340008, 0x00000301, // ds_write_b32 v1, v3 offset:8
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbf8a0000, // s_barrier
    0xd8800000, 0x04000201, // ds_add_rtn_u32 v4, v1, v2
    0xd8200004, 0x00000001, // ds_max_u32 v1, v0 offset:4
    0xd8b40008, 0x05000001, // ds_wrxchg_rtn_b32 v5, v1, v0 offset:8
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbf8a0000, // s_barrier
    0xd8dc0100, 0x06000001, // ds_read2_b32 v[6:7], v1 offset1:1
    0xd8d80008, 0x08000001, // ds_read_b32 v8, v1 offset:8
    0x34120083, // v_lshlrev_b32_e32 v9, 3, v0
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0701000, 0x80000409, // buffer_store_dword v4, v9, s[0:3], 0 offen
    0xe0701004, 0x80000509, // buffer_store_dword v5, v9, s[0:3], 0 offen offset:4
    0x7e140204, // v_mov_b32_e32 v10, s4
    0xe0701000, 0x8000060a, // buffer_store_dword v6, v10, s[0:3], 0 offen
    0xe0701004, 0x8000070a, // buffer_store_dword v7, v10, s[0:3], 0 offen offset:4
    0xe0701008, 0x8000080a, // buffer_store_dword v8, v10, s[0:3], 0 offen offset:8
    0xbf810000, // s_endpgm
]
