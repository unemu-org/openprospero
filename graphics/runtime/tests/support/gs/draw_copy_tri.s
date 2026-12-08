// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 VS copy shader for VGT_GS_MAX_VERT_OUT 3: dword j of the vertex at
// vertex_id * 4 + j * 3 * 64 bytes of the GSVS ring (table dwords 12-15) to POS0
// (Mesa ac_nir_create_gs_copy_shader.c layout).
s_load_dwordx4 s[4:7], s[0:1], 0xc
s_waitcnt lgkmcnt(0)
v_lshlrev_b32_e32 v1, 2, v0
buffer_load_dword v4, v1, s[4:7], 0 offen
buffer_load_dword v5, v1, s[4:7], 0 offen offset:192
buffer_load_dword v6, v1, s[4:7], 0 offen offset:384
buffer_load_dword v7, v1, s[4:7], 0 offen offset:576
s_waitcnt vmcnt(0)
exp pos0 v4, v5, v6, v7 done
s_endpgm
