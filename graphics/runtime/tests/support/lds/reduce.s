// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernel: tree sum of 256 inputs per workgroup through LDS.
// s[0:3] input V#, s[4:7] output V#, s8 TGID_X; 256 threads (four waves), 1 KiB LDS.
// Each step reads both operands, waits at a barrier, then writes and waits again, so
// the waves never race. Reads past the 1 KiB allocation return zero (CI ISA 3.6.1).
s_mov_b32 m0, -1
v_lshlrev_b32_e32 v1, 2, v0
s_lshl_b32 s9, s8, 8
v_add_i32_e32 v2, vcc, s9, v0
buffer_load_dword v3, v2, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
ds_write_b32 v1, v3
s_waitcnt lgkmcnt(0)
s_barrier
s_movk_i32 s10, 0x200
step:
v_add_i32_e32 v4, vcc, s10, v1
ds_read_b32 v5, v1
ds_read_b32 v6, v4
s_waitcnt lgkmcnt(0)
s_barrier
v_add_i32_e32 v5, vcc, v5, v6
ds_write_b32 v1, v5
s_waitcnt lgkmcnt(0)
s_barrier
s_lshr_b32 s10, s10, 1
s_cmp_lg_u32 s10, 2
s_cbranch_scc1 step
v_mov_b32_e32 v7, 0
ds_read_b32 v8, v7
s_waitcnt lgkmcnt(0)
v_mov_b32_e32 v9, s8
buffer_store_dword v8, v9, s[4:7], 0 idxen
s_endpgm
