// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 GS: point (x, y, s, w) to the strip (x-s, y-s), (x+s, y-s),
// (x-s, y+s), (x+s, y+s) with z 0. VGT_GS_MAX_VERT_OUT 4, VGT_GS_VERT_ITEMSIZE 4.
s_load_dwordx4 s[8:11], s[0:1], 0x4
s_load_dwordx4 s[12:15], s[0:1], 0x8
s_waitcnt lgkmcnt(0)
s_mov_b32 m0, s3
v_lshlrev_b32_e32 v8, 2, v0
buffer_load_dword v9, v8, s[8:11], 0 offen glc
buffer_load_dword v10, v8, s[8:11], 0 offen offset:256 glc
buffer_load_dword v11, v8, s[8:11], 0 offen offset:512 glc
buffer_load_dword v12, v8, s[8:11], 0 offen offset:768 glc
s_waitcnt vmcnt(0)
v_mov_b32_e32 v15, 0
v_sub_f32_e32 v13, v9, v11
v_sub_f32_e32 v14, v10, v11
buffer_store_dword v13, off, s[12:15], s2 offset:0 glc slc
buffer_store_dword v14, off, s[12:15], s2 offset:16 glc slc
buffer_store_dword v15, off, s[12:15], s2 offset:32 glc slc
buffer_store_dword v12, off, s[12:15], s2 offset:48 glc slc
s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
v_add_f32_e32 v13, v9, v11
v_sub_f32_e32 v14, v10, v11
buffer_store_dword v13, off, s[12:15], s2 offset:4 glc slc
buffer_store_dword v14, off, s[12:15], s2 offset:20 glc slc
buffer_store_dword v15, off, s[12:15], s2 offset:36 glc slc
buffer_store_dword v12, off, s[12:15], s2 offset:52 glc slc
s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
v_sub_f32_e32 v13, v9, v11
v_add_f32_e32 v14, v10, v11
buffer_store_dword v13, off, s[12:15], s2 offset:8 glc slc
buffer_store_dword v14, off, s[12:15], s2 offset:24 glc slc
buffer_store_dword v15, off, s[12:15], s2 offset:40 glc slc
buffer_store_dword v12, off, s[12:15], s2 offset:56 glc slc
s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
v_add_f32_e32 v13, v9, v11
v_add_f32_e32 v14, v10, v11
buffer_store_dword v13, off, s[12:15], s2 offset:12 glc slc
buffer_store_dword v14, off, s[12:15], s2 offset:28 glc slc
buffer_store_dword v15, off, s[12:15], s2 offset:44 glc slc
buffer_store_dword v12, off, s[12:15], s2 offset:60 glc slc
s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
s_sendmsg sendmsg(MSG_GS_DONE, GS_OP_NOP)
s_endpgm
