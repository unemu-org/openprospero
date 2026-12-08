// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernel: LDS_SIZE and M0 bounds. s[0:3] output V# (stride 0); 256 threads.
// Thread t stores t + 1 at 4t; with 512 B LDS only t < 128 land. It reads 4t back
// with M0 = 256 (only t < 64 in range) and with M0 = -1: out[2t], out[2t+1].
s_mov_b32 m0, -1
v_lshlrev_b32_e32 v1, 2, v0
v_add_i32_e32 v2, vcc, 1, v0
ds_write_b32 v1, v2
s_waitcnt lgkmcnt(0)
s_barrier
s_movk_i32 m0, 0x100
ds_read_b32 v3, v1
s_mov_b32 m0, -1
ds_read_b32 v4, v1
v_lshlrev_b32_e32 v5, 3, v0
s_waitcnt lgkmcnt(0)
buffer_store_dword v3, v5, s[0:3], 0 offen
buffer_store_dword v4, v5, s[0:3], 0 offen offset:4
s_endpgm
