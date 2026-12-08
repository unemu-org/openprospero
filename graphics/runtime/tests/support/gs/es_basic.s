// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 ES: slot 0 = (10 * vertex id, 10 * vertex id + 1, instance id).
// s[0:1] descriptor table, s4 es2gs_offset; v0 vertex id, v3 instance id.
s_load_dwordx4 s[8:11], s[0:1], 0x0
s_waitcnt lgkmcnt(0)
v_mul_u32_u24_e32 v4, 10, v0
v_add_i32_e32 v5, vcc, 1, v4
buffer_store_dword v4, off, s[8:11], s4 glc slc
buffer_store_dword v5, off, s[8:11], s4 offset:4 glc slc
buffer_store_dword v3, off, s[8:11], s4 offset:8 glc slc
s_endpgm
