// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernel: paired and 64-bit LDS forms across waves.
// s[0:3] input V#, s[4:7] output V# (stride 0); 256 threads, 2 KiB LDS. Thread t writes
// (in[t], in[t] + t) with ds_write2_b32 at 8t; after the barrier it reads the pair of
// thread 255 - t with ds_read_b64 and ds_read2_b32.
s_mov_b32 m0, -1
buffer_load_dword v3, v0, s[0:3], 0 idxen
v_lshlrev_b32_e32 v1, 3, v0
v_xor_b32_e32 v2, 0xff, v0
v_lshlrev_b32_e32 v2, 3, v2
s_waitcnt vmcnt(0)
v_add_i32_e32 v4, vcc, v3, v0
ds_write2_b32 v1, v3, v4 offset1:1
s_waitcnt lgkmcnt(0)
s_barrier
ds_read_b64 v[5:6], v2
ds_read2_b32 v[7:8], v2 offset1:1
v_lshlrev_b32_e32 v9, 4, v0
s_waitcnt lgkmcnt(0)
buffer_store_dword v5, v9, s[4:7], 0 offen
buffer_store_dword v6, v9, s[4:7], 0 offen offset:4
buffer_store_dword v7, v9, s[4:7], 0 offen offset:8
buffer_store_dword v8, v9, s[4:7], 0 offen offset:12
s_endpgm
