// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 fetch subroutine: v4 = vertex buffer dword v0 (table dwords 12-15).
s_load_dwordx4 s[12:15], s[0:1], 0xc
s_waitcnt lgkmcnt(0)
buffer_load_dword v4, v0, s[12:15], 0 idxen
s_waitcnt vmcnt(0)
s_setpc_b64 s[6:7]
