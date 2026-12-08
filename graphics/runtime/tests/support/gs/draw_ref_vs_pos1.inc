// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of draw_ref_vs_pos1.s.
vec![
    0xc0820114, // s_load_dwordx4 s[4:7], s[0:1], 0x14
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0302000, // buffer_load_dword v4, v0, s[4:7], 0 idxen
    0x80010400,
    0xe0302004, // buffer_load_dword v5, v0, s[4:7], 0 idxen offset:4
    0x80010500,
    0xe0302008, // buffer_load_dword v6, v0, s[4:7], 0 idxen offset:8
    0x80010600,
    0xe030200c, // buffer_load_dword v7, v0, s[4:7], 0 idxen offset:12
    0x80010700,
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0x7e0002f6, // v_mov_b32_e32 v0, 4.0
    0x7e020281, // v_mov_b32_e32 v1, 1
    0x7e040282, // v_mov_b32_e32 v2, 2
    0x7e060281, // v_mov_b32_e32 v3, 1
    0xf80000cf, // exp pos0, v4, v5, v6, v7
    0x07060504,
    0xf80008df, // exp pos1, v0, v1, v2, v3 done
    0x03020100,
    0xbf810000, // s_endpgm
]
