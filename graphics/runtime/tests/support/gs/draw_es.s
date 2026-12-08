// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 ES for the draw tests: ESGS slot 0 = vertex buffer element v0
// (16-byte stride, table dwords 16-19). s[0:1] table, s2 es2gs_offset.
s_load_dwordx4 s[8:11], s[0:1], 0x0
s_load_dwordx4 s[12:15], s[0:1], 0x10
s_waitcnt lgkmcnt(0)
buffer_load_dword v4, v0, s[12:15], 0 idxen
buffer_load_dword v5, v0, s[12:15], 0 idxen offset:4
buffer_load_dword v6, v0, s[12:15], 0 idxen offset:8
buffer_load_dword v7, v0, s[12:15], 0 idxen offset:12
s_waitcnt vmcnt(0)
buffer_store_dword v4, off, s[8:11], s2 glc slc
buffer_store_dword v5, off, s[8:11], s2 offset:4 glc slc
buffer_store_dword v6, off, s[8:11], s2 offset:8 glc slc
buffer_store_dword v7, off, s[8:11], s2 offset:12 glc slc
s_endpgm
