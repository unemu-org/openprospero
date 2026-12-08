// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 reference VS: POS0 = vertex buffer element v0 (16-byte stride,
// table dwords 20-23), for the same triangles drawn without a GS.
s_load_dwordx4 s[4:7], s[0:1], 0x14
s_waitcnt lgkmcnt(0)
buffer_load_dword v4, v0, s[4:7], 0 idxen
buffer_load_dword v5, v0, s[4:7], 0 idxen offset:4
buffer_load_dword v6, v0, s[4:7], 0 idxen offset:8
buffer_load_dword v7, v0, s[4:7], 0 idxen offset:12
s_waitcnt vmcnt(0)
exp pos0 v4, v5, v6, v7 done
s_endpgm
