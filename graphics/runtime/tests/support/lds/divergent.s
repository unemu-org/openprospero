// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernel: the two waves of a 128-thread group wait at different
// s_barrier instructions (wave 0 falls through, wave 1 branches).
v_cmp_gt_u32_e32 vcc, 64, v0
s_cbranch_vccz other
s_barrier
s_endpgm
other:
s_barrier
s_endpgm
