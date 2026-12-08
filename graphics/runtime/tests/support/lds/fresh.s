// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernel: each workgroup starts with its own LDS allocation.
// s[0:3] output V#, s4 TGID_X; 64 threads, 512 B LDS. Thread t of group g
// stores what LDS holds at 4t before it writes g + 1 there.
s_mov_b32 m0, -1
v_lshlrev_b32_e32 v1, 2, v0
ds_read_b32 v2, v1
s_lshl_b32 s5, s4, 6
v_add_i32_e32 v3, vcc, s5, v0
s_add_u32 s6, s4, 1
v_mov_b32_e32 v4, s6
s_waitcnt lgkmcnt(0)
ds_write_b32 v1, v4
buffer_store_dword v2, v3, s[0:3], 0 idxen
s_endpgm
