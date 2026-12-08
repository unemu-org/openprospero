// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernel: transpose a 16x16 tile through LDS.
// s[0:3] input V#, s[4:7] output V#; 16x16 threads (v0 = x, v1 = y), 1 KiB LDS.
// out[y*16+x] = in[x*16+y]: every wave reads values three other waves wrote.
s_mov_b32 m0, -1
v_lshlrev_b32_e32 v2, 4, v1
v_add_i32_e32 v2, vcc, v2, v0
buffer_load_dword v3, v2, s[0:3], 0 idxen
v_lshlrev_b32_e32 v4, 2, v2
s_waitcnt vmcnt(0)
ds_write_b32 v4, v3
v_lshlrev_b32_e32 v5, 4, v0
v_add_i32_e32 v5, vcc, v5, v1
v_lshlrev_b32_e32 v5, 2, v5
s_waitcnt lgkmcnt(0)
s_barrier
ds_read_b32 v6, v5
s_waitcnt lgkmcnt(0)
buffer_store_dword v6, v2, s[4:7], 0 idxen
s_endpgm
