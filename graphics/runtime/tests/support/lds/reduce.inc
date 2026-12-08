// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of reduce.s.
vec![
    0xbefc03c1, // s_mov_b32 m0, -1
    0x34020082, // v_lshlrev_b32_e32 v1, 2, v0
    0x8f098808, // s_lshl_b32 s9, s8, 8
    0x4a040009, // v_add_i32_e32 v2, vcc, s9, v0
    0xe0302000, 0x80000302, // buffer_load_dword v3, v2, s[0:3], 0 idxen
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0xd8340000, 0x00000301, // ds_write_b32 v1, v3
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbf8a0000, // s_barrier
    0xb00a0200, // s_movk_i32 s10, 0x200
    0x4a08020a, // v_add_i32_e32 v4, vcc, s10, v1
    0xd8d80000, 0x05000001, // ds_read_b32 v5, v1
    0xd8d80000, 0x06000004, // ds_read_b32 v6, v4
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbf8a0000, // s_barrier
    0x4a0a0d05, // v_add_i32_e32 v5, vcc, v5, v6
    0xd8340000, 0x00000501, // ds_write_b32 v1, v5
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbf8a0000, // s_barrier
    0x900a810a, // s_lshr_b32 s10, s10, 1
    0xbf07820a, // s_cmp_lg_u32 s10, 2
    0xbf85fff1, // s_cbranch_scc1 step
    0x7e0e0280, // v_mov_b32_e32 v7, 0
    0xd8d80000, 0x08000007, // ds_read_b32 v8, v7
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0x7e120208, // v_mov_b32_e32 v9, s8
    0xe0702000, 0x80010809, // buffer_store_dword v8, v9, s[4:7], 0 idxen
    0xbf810000, // s_endpgm
]
