// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of draw_gs_tri.s.
vec![
    0xc0840104, // s_load_dwordx4 s[8:11], s[0:1], 0x4
    0xc0860108, // s_load_dwordx4 s[12:15], s[0:1], 0x8
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbefc0303, // s_mov_b32 m0, s3
    0x34100082, // v_lshlrev_b32_e32 v8, 2, v0
    0xe0305000, // buffer_load_dword v9, v8, s[8:11], 0 offen glc
    0x80020908,
    0xe0305100, // buffer_load_dword v10, v8, s[8:11], 0 offen offset:256 glc
    0x80020a08,
    0xe0305200, // buffer_load_dword v11, v8, s[8:11], 0 offen offset:512 glc
    0x80020b08,
    0xe0305300, // buffer_load_dword v12, v8, s[8:11], 0 offen offset:768 glc
    0x80020c08,
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0xe0704000, // buffer_store_dword v9, off, s[12:15], s2 glc slc
    0x02430900,
    0xe070400c, // buffer_store_dword v10, off, s[12:15], s2 offset:12 glc slc
    0x02430a00,
    0xe0704018, // buffer_store_dword v11, off, s[12:15], s2 offset:24 glc slc
    0x02430b00,
    0xe0704024, // buffer_store_dword v12, off, s[12:15], s2 offset:36 glc slc
    0x02430c00,
    0xbf900022, // s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
    0x34100282, // v_lshlrev_b32_e32 v8, 2, v1
    0xe0305000, // buffer_load_dword v9, v8, s[8:11], 0 offen glc
    0x80020908,
    0xe0305100, // buffer_load_dword v10, v8, s[8:11], 0 offen offset:256 glc
    0x80020a08,
    0xe0305200, // buffer_load_dword v11, v8, s[8:11], 0 offen offset:512 glc
    0x80020b08,
    0xe0305300, // buffer_load_dword v12, v8, s[8:11], 0 offen offset:768 glc
    0x80020c08,
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0xe0704004, // buffer_store_dword v9, off, s[12:15], s2 offset:4 glc slc
    0x02430900,
    0xe0704010, // buffer_store_dword v10, off, s[12:15], s2 offset:16 glc slc
    0x02430a00,
    0xe070401c, // buffer_store_dword v11, off, s[12:15], s2 offset:28 glc slc
    0x02430b00,
    0xe0704028, // buffer_store_dword v12, off, s[12:15], s2 offset:40 glc slc
    0x02430c00,
    0xbf900022, // s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
    0x34100682, // v_lshlrev_b32_e32 v8, 2, v3
    0xe0305000, // buffer_load_dword v9, v8, s[8:11], 0 offen glc
    0x80020908,
    0xe0305100, // buffer_load_dword v10, v8, s[8:11], 0 offen offset:256 glc
    0x80020a08,
    0xe0305200, // buffer_load_dword v11, v8, s[8:11], 0 offen offset:512 glc
    0x80020b08,
    0xe0305300, // buffer_load_dword v12, v8, s[8:11], 0 offen offset:768 glc
    0x80020c08,
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0xe0704008, // buffer_store_dword v9, off, s[12:15], s2 offset:8 glc slc
    0x02430900,
    0xe0704014, // buffer_store_dword v10, off, s[12:15], s2 offset:20 glc slc
    0x02430a00,
    0xe0704020, // buffer_store_dword v11, off, s[12:15], s2 offset:32 glc slc
    0x02430b00,
    0xe070402c, // buffer_store_dword v12, off, s[12:15], s2 offset:44 glc slc
    0x02430c00,
    0xbf900022, // s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
    0xbf900003, // s_sendmsg sendmsg(MSG_GS_DONE, GS_OP_NOP)
    0xbf810000, // s_endpgm
]
