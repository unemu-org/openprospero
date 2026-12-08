// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of draw_es.s.
vec![
    0xc0840100, // s_load_dwordx4 s[8:11], s[0:1], 0x0
    0xc0860110, // s_load_dwordx4 s[12:15], s[0:1], 0x10
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0302000, // buffer_load_dword v4, v0, s[12:15], 0 idxen
    0x80030400,
    0xe0302004, // buffer_load_dword v5, v0, s[12:15], 0 idxen offset:4
    0x80030500,
    0xe0302008, // buffer_load_dword v6, v0, s[12:15], 0 idxen offset:8
    0x80030600,
    0xe030200c, // buffer_load_dword v7, v0, s[12:15], 0 idxen offset:12
    0x80030700,
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0xe0704000, // buffer_store_dword v4, off, s[8:11], s2 glc slc
    0x02420400,
    0xe0704004, // buffer_store_dword v5, off, s[8:11], s2 offset:4 glc slc
    0x02420500,
    0xe0704008, // buffer_store_dword v6, off, s[8:11], s2 offset:8 glc slc
    0x02420600,
    0xe070400c, // buffer_store_dword v7, off, s[8:11], s2 offset:12 glc slc
    0x02420700,
    0xbf810000, // s_endpgm
]
