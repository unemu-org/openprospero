// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of es_fetch.s.
vec![
    0xbe862102, // s_swappc_b64 s[6:7], s[2:3]
    0xc0840100, // s_load_dwordx4 s[8:11], s[0:1], 0x0
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0x4a0a0881, // v_add_i32_e32 v5, vcc, 1, v4
    0xe0704000, // buffer_store_dword v4, off, s[8:11], s4 glc slc
    0x04420400,
    0xe0704004, // buffer_store_dword v5, off, s[8:11], s4 offset:4 glc slc
    0x04420500,
    0xe0704008, // buffer_store_dword v3, off, s[8:11], s4 offset:8 glc slc
    0x04420300,
    0xbf810000, // s_endpgm
]
