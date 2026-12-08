// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernel: one wave of a 128-thread group ends before any barrier.
// s[0:3] output V#, s4 = the wave that continues (0 or 1); 512 B LDS. The surviving
// wave passes two barriers alone (CI ISA 4.3) and stores out[t] = t ^ 63.
s_mov_b32 m0, -1
v_lshlrev_b32_e32 v1, 2, v0
v_lshrrev_b32_e32 v5, 6, v0
v_cmp_eq_u32_e32 vcc, s4, v5
s_cbranch_vccnz live
s_endpgm
live:
v_and_b32_e32 v6, 63, v0
v_lshlrev_b32_e32 v6, 2, v6
ds_write_b32 v6, v0
s_waitcnt lgkmcnt(0)
s_barrier
v_xor_b32_e32 v2, 63, v0
v_and_b32_e32 v2, 63, v2
v_lshlrev_b32_e32 v2, 2, v2
ds_read_b32 v3, v2
s_waitcnt lgkmcnt(0)
s_barrier
buffer_store_dword v3, v0, s[0:3], 0 idxen
s_endpgm
