// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of gs_cond.s.
vec![
    0xc0840104, // s_load_dwordx4 s[8:11], s[0:1], 0x4
    0xc0860108, // s_load_dwordx4 s[12:15], s[0:1], 0x8
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbefc0303, // s_mov_b32 m0, s3
    0x34100082, // v_lshlrev_b32_e32 v8, 2, v0
    0xe0305000, // buffer_load_dword v9, v8, s[8:11], 0 offen glc
    0x80020908,
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0x36140481, // v_and_b32_e32 v10, 1, v2
    0x7d841480, // v_cmp_eq_u32_e32 vcc, 0, v10
    0xbe90246a, // s_and_saveexec_b64 s[16:17], vcc
    0xe0704000, // buffer_store_dword v9, off, s[12:15], s2 glc slc
    0x02430900,
    0xbf900022, // s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
    0x88fe107e, // s_or_b64 exec, exec, s[16:17]
    0xbf900003, // s_sendmsg sendmsg(MSG_GS_DONE, GS_OP_NOP)
    0xbf810000, // s_endpgm
]
