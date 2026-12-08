// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 ES calling a fetch subroutine through user data s[2:3].
s_swappc_b64 s[6:7], s[2:3]
s_load_dwordx4 s[8:11], s[0:1], 0x0
s_waitcnt lgkmcnt(0)
v_add_i32_e32 v5, vcc, 1, v4
buffer_store_dword v4, off, s[8:11], s4 glc slc
buffer_store_dword v5, off, s[8:11], s4 offset:4 glc slc
buffer_store_dword v3, off, s[8:11], s4 offset:8 glc slc
s_endpgm
