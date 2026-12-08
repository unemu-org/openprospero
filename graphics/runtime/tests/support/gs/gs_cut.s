// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 GS: two strips from one point, cut by EMIT_CUT after the fourth
// vertex. Vertex k = (c0 + k, k). VGT_GS_MAX_VERT_OUT 7, VGT_GS_VERT_ITEMSIZE 2.
s_load_dwordx4 s[8:11], s[0:1], 0x4
s_load_dwordx4 s[12:15], s[0:1], 0x8
s_waitcnt lgkmcnt(0)
s_mov_b32 m0, s3
v_lshlrev_b32_e32 v8, 2, v0
buffer_load_dword v9, v8, s[8:11], 0 offen glc
s_waitcnt vmcnt(0)
v_add_i32_e32 v10, vcc, 0, v9
v_mov_b32_e32 v11, 0
buffer_store_dword v10, off, s[12:15], s2 offset:0 glc slc
buffer_store_dword v11, off, s[12:15], s2 offset:28 glc slc
s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
v_add_i32_e32 v10, vcc, 1, v9
v_mov_b32_e32 v11, 1
buffer_store_dword v10, off, s[12:15], s2 offset:4 glc slc
buffer_store_dword v11, off, s[12:15], s2 offset:32 glc slc
s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
v_add_i32_e32 v10, vcc, 2, v9
v_mov_b32_e32 v11, 2
buffer_store_dword v10, off, s[12:15], s2 offset:8 glc slc
buffer_store_dword v11, off, s[12:15], s2 offset:36 glc slc
s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
v_add_i32_e32 v10, vcc, 3, v9
v_mov_b32_e32 v11, 3
buffer_store_dword v10, off, s[12:15], s2 offset:12 glc slc
buffer_store_dword v11, off, s[12:15], s2 offset:40 glc slc
s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT_CUT, 0)
v_add_i32_e32 v10, vcc, 4, v9
v_mov_b32_e32 v11, 4
buffer_store_dword v10, off, s[12:15], s2 offset:16 glc slc
buffer_store_dword v11, off, s[12:15], s2 offset:44 glc slc
s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
v_add_i32_e32 v10, vcc, 5, v9
v_mov_b32_e32 v11, 5
buffer_store_dword v10, off, s[12:15], s2 offset:20 glc slc
buffer_store_dword v11, off, s[12:15], s2 offset:48 glc slc
s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
v_add_i32_e32 v10, vcc, 6, v9
v_mov_b32_e32 v11, 6
buffer_store_dword v10, off, s[12:15], s2 offset:24 glc slc
buffer_store_dword v11, off, s[12:15], s2 offset:52 glc slc
s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
s_sendmsg sendmsg(MSG_GS_DONE, GS_OP_NOP)
s_endpgm
