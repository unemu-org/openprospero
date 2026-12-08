// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernel: inclusive prefix sum of 256 inputs (Hillis-Steele) in LDS.
// s[0:3] input V#, s[4:7] output V#; 256 threads, 1 KiB LDS. A negative neighbour
// address wraps past the allocation and reads zero (CI ISA 3.6.1).
s_mov_b32 m0, -1
v_lshlrev_b32_e32 v1, 2, v0
buffer_load_dword v3, v0, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
ds_write_b32 v1, v3
s_waitcnt lgkmcnt(0)
s_barrier
s_mov_b32 s10, 4
step:
v_subrev_i32_e32 v4, vcc, s10, v1
ds_read_b32 v5, v4
s_waitcnt lgkmcnt(0)
s_barrier
v_add_i32_e32 v3, vcc, v3, v5
ds_write_b32 v1, v3
s_waitcnt lgkmcnt(0)
s_barrier
s_lshl_b32 s10, s10, 1
s_cmpk_lg_u32 s10, 0x400
s_cbranch_scc1 step
buffer_store_dword v3, v0, s[4:7], 0 idxen
s_endpgm
