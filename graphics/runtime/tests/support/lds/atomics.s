// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernel: LDS atomic contention within one workgroup.
// s[0:3] output V# (stride 0), s4 summary byte offset; N threads, 512 B LDS.
// Every thread adds 1 (returning the old count), raises a max to its ID and
// exchanges its ID into a slot. Records: out[2t] = old count, out[2t+1] = exchanged-out
// value; out[s4/4..s4/4+3] = final count, maximum and slot.
s_mov_b32 m0, -1
v_mov_b32_e32 v1, 0
v_mov_b32_e32 v2, 1
v_mov_b32_e32 v3, -1
ds_write2_b32 v1, v1, v1 offset1:1
ds_write_b32 v1, v3 offset:8
s_waitcnt lgkmcnt(0)
s_barrier
ds_add_rtn_u32 v4, v1, v2
ds_max_u32 v1, v0 offset:4
ds_wrxchg_rtn_b32 v5, v1, v0 offset:8
s_waitcnt lgkmcnt(0)
s_barrier
ds_read2_b32 v[6:7], v1 offset1:1
ds_read_b32 v8, v1 offset:8
v_lshlrev_b32_e32 v9, 3, v0
s_waitcnt lgkmcnt(0)
buffer_store_dword v4, v9, s[0:3], 0 offen
buffer_store_dword v5, v9, s[0:3], 0 offen offset:4
v_mov_b32_e32 v10, s4
buffer_store_dword v6, v10, s[0:3], 0 offen
buffer_store_dword v7, v10, s[0:3], 0 offen offset:4
buffer_store_dword v8, v10, s[0:3], 0 offen offset:8
s_endpgm
