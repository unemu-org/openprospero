// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 GS: points; only lanes with an even primitive id emit, under EXEC.
// Vertex 0 = (c0). VGT_GS_MAX_VERT_OUT 1, VGT_GS_VERT_ITEMSIZE 1.
s_load_dwordx4 s[8:11], s[0:1], 0x4
s_load_dwordx4 s[12:15], s[0:1], 0x8
s_waitcnt lgkmcnt(0)
s_mov_b32 m0, s3
v_lshlrev_b32_e32 v8, 2, v0
buffer_load_dword v9, v8, s[8:11], 0 offen glc
s_waitcnt vmcnt(0)
v_and_b32_e32 v10, 1, v2
v_cmp_eq_u32_e32 vcc, 0, v10
s_and_saveexec_b64 s[16:17], vcc
buffer_store_dword v9, off, s[12:15], s2 glc slc
s_sendmsg sendmsg(MSG_GS, GS_OP_EMIT, 0)
s_or_b64 exec, exec, s[16:17]
s_sendmsg sendmsg(MSG_GS_DONE, GS_OP_NOP)
s_endpgm
