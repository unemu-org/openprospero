// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of fetch.s.
vec![
    0xc086010c, // s_load_dwordx4 s[12:15], s[0:1], 0xc
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xe0302000, // buffer_load_dword v4, v0, s[12:15], 0 idxen
    0x80030400,
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0xbe802006, // s_setpc_b64 s[6:7]
]
