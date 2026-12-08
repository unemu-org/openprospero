// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernel: a dword store at a byte address that is not dword-aligned.
s_mov_b32 m0, -1
v_mov_b32_e32 v1, 2
ds_write_b32 v1, v0
s_endpgm
