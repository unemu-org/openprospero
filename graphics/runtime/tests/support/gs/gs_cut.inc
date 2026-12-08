// SPDX-License-Identifier: BSD-2-Clause
// LLVM 21 gfx701 encoding of gs_cut.s.
vec![
    0xc0840104, // s_load_dwordx4 s[8:11], s[0:1], 0x4
    0xc0860108, // s_load_dwordx4 s[12:15], s[0:1], 0x8
    0xbf8c007f, // s_waitcnt lgkmcnt(0)
    0xbefc0303, // s_mov_b32 m0, s3
    0x34100082, // v_lshlrev_b32_e32 v8, 2, v0
    0xe0305000, // buffer_load_dword v9, v8, s[8:11], 0 offen glc
    0x80020908,
    0xbf8c0f70, // s_waitcnt vmcnt(0)
    0x4a141280, // v_add_i32_e32 v10, vcc, 0, v9
    0x7e160280, // v_mov_b32_e32 v11, 0
    0xe0704000, // buffer_store_dword v10, off, s[12:15], s2 glc slc
    0x02430a00,
    0xe070401c, // buffer_store_dword v11, off, s[12:15], s2 offset:28 glc slc
    0x02430b00,
    0xbf900022, // s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
    0x4a141281, // v_add_i32_e32 v10, vcc, 1, v9
    0x7e160281, // v_mov_b32_e32 v11, 1
    0xe0704004, // buffer_store_dword v10, off, s[12:15], s2 offset:4 glc slc
    0x02430a00,
    0xe0704020, // buffer_store_dword v11, off, s[12:15], s2 offset:32 glc slc
    0x02430b00,
    0xbf900022, // s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
    0x4a141282, // v_add_i32_e32 v10, vcc, 2, v9
    0x7e160282, // v_mov_b32_e32 v11, 2
    0xe0704008, // buffer_store_dword v10, off, s[12:15], s2 offset:8 glc slc
    0x02430a00,
    0xe0704024, // buffer_store_dword v11, off, s[12:15], s2 offset:36 glc slc
    0x02430b00,
    0xbf900022, // s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
    0x4a141283, // v_add_i32_e32 v10, vcc, 3, v9
    0x7e160283, // v_mov_b32_e32 v11, 3
    0xe070400c, // buffer_store_dword v10, off, s[12:15], s2 offset:12 glc slc
    0x02430a00,
    0xe0704028, // buffer_store_dword v11, off, s[12:15], s2 offset:40 glc slc
    0x02430b00,
    0xbf900032, // s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT_CUT, 0)
    0x4a141284, // v_add_i32_e32 v10, vcc, 4, v9
    0x7e160284, // v_mov_b32_e32 v11, 4
    0xe0704010, // buffer_store_dword v10, off, s[12:15], s2 offset:16 glc slc
    0x02430a00,
    0xe070402c, // buffer_store_dword v11, off, s[12:15], s2 offset:44 glc slc
    0x02430b00,
    0xbf900022, // s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
    0x4a141285, // v_add_i32_e32 v10, vcc, 5, v9
    0x7e160285, // v_mov_b32_e32 v11, 5
    0xe0704014, // buffer_store_dword v10, off, s[12:15], s2 offset:20 glc slc
    0x02430a00,
    0xe0704030, // buffer_store_dword v11, off, s[12:15], s2 offset:48 glc slc
    0x02430b00,
    0xbf900022, // s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
    0x4a141286, // v_add_i32_e32 v10, vcc, 6, v9
    0x7e160286, // v_mov_b32_e32 v11, 6
    0xe0704018, // buffer_store_dword v10, off, s[12:15], s2 offset:24 glc slc
    0x02430a00,
    0xe0704034, // buffer_store_dword v11, off, s[12:15], s2 offset:52 glc slc
    0x02430b00,
    0xbf900022, // s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
    0xbf900003, // s_sendmsg sendmsg(MSG_GS_DONE, GS_OP_NOP)
    0xbf810000, // s_endpgm
]
