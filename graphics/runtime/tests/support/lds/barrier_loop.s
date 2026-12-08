// SPDX-License-Identifier: BSD-2-Clause
// Authored gfx701 kernel: waves that synchronize forever.
loop:
s_barrier
s_branch loop
