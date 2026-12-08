// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of draw_copy_quad.s.
vec![
    0xc082010c, // s_load_dwordx4 s[4:7], s[0:1], 0xc
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0x34020082, // v_lshlrev_b32_e32 v1, 2, v0
    0xe0301000, // buffer_load_dword v4, v1, s[4:7], 0 offen
    0x80010401,
    0xe0301100, // buffer_load_dword v5, v1, s[4:7], 0 offen offset:256
    0x80010501,
    0xe0301200, // buffer_load_dword v6, v1, s[4:7], 0 offen offset:512
    0x80010601,
    0xe0301300, // buffer_load_dword v7, v1, s[4:7], 0 offen offset:768
    0x80010701,
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0xf80008cf, // exp pos0, v4, v5, v6, v7 done
    0x07060504,
    0xbf810000, // s_endpgm
]
