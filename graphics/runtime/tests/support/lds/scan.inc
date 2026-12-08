// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of scan.s.
vec![
    0xbefc03c1, // s_mov_b32 m0, -1
    0x34020082, // v_lshlrev_b32_e32 v1, 2, v0
    0xe0302000, 0x80000300, // buffer_load_dword v3, v0, s[0:3], 0 idxen
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0xd8340000, 0x00000301, // ds_write_b32 v1, v3
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbf8a0000, // s_barrier
    0xbe8a0384, // s_mov_b32 s10, 4
    0x4e08020a, // v_subrev_i32_e32 v4, vcc, s10, v1
    0xd8d80000, 0x05000004, // ds_read_b32 v5, v4
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbf8a0000, // s_barrier
    0x4a060b03, // v_add_i32_e32 v3, vcc, v3, v5
    0xd8340000, 0x00000301, // ds_write_b32 v1, v3
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbf8a0000, // s_barrier
    0x8f0a810a, // s_lshl_b32 s10, s10, 1
    0xb50a0400, // s_cmpk_lg_u32 s10, 0x400
    0xbf85fff3, // s_cbranch_scc1 step
    0xe0702000, 0x80010300, // buffer_store_dword v3, v0, s[4:7], 0 idxen
    0xbf810000, // s_endpgm
]
