// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 reference VS with a POS1 (misc vector) export: POS0 as draw_ref_vs.s,
// POS1 = (point size 4, edge flag 1, render-target index 2, viewport index 1). With
// PA_CL_VS_OUT_CNTL 0 the PA reads no misc vector, so the pixels match draw_ref_vs.s.
s_load_dwordx4 s[4:7], s[0:1], 0x14
s_waitcnt lgkmcnt(0)
buffer_load_dword v4, v0, s[4:7], 0 idxen
buffer_load_dword v5, v0, s[4:7], 0 idxen offset:4
buffer_load_dword v6, v0, s[4:7], 0 idxen offset:8
buffer_load_dword v7, v0, s[4:7], 0 idxen offset:12
s_waitcnt vmcnt(0)
v_mov_b32_e32 v0, 4.0
v_mov_b32_e32 v1, 1
v_mov_b32_e32 v2, 2
v_mov_b32_e32 v3, 1
exp pos0 v4, v5, v6, v7
exp pos1 v0, v1, v2, v3 done
s_endpgm
