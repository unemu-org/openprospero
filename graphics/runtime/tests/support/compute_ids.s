// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernel: record local IDs and workgroup IDs.
s_sub_u32 s7, s4, 1
s_sub_u32 s8, s5, 2
s_lshl_b32 s8, s8, 1
s_add_u32 s7, s7, s8
s_sub_u32 s8, s6, 3
s_lshl_b32 s8, s8, 2
s_add_u32 s7, s7, s8
s_lshl_b32 s7, s7, 4
v_lshlrev_b32_e32 v3, 2, v1
v_add_i32_e32 v3, vcc, v3, v0
v_lshlrev_b32_e32 v4, 3, v2
v_add_i32_e32 v3, vcc, v3, v4
v_add_i32_e32 v3, vcc, s7, v3
buffer_store_dword v0, v3, s[0:3], 0 idxen
buffer_store_dword v1, v3, s[0:3], 0 idxen offset:4
buffer_store_dword v2, v3, s[0:3], 0 idxen offset:8
v_mov_b32_e32 v4, s4
buffer_store_dword v4, v3, s[0:3], 0 idxen offset:12
v_mov_b32_e32 v4, s5
buffer_store_dword v4, v3, s[0:3], 0 idxen offset:16
v_mov_b32_e32 v4, s6
buffer_store_dword v4, v3, s[0:3], 0 idxen offset:20
s_endpgm
