; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; If/else: the fall arm jumps over the taken arm (unemups4 if_else_diamond_splits_four_blocks,
; structurize_diamond).
; expect: [if@0.vccz(@4 | @2)->@6 @6]
	s_nop 0
	s_cbranch_vccz arm_b
	s_nop 0
	s_branch merge
arm_b:
	s_nop 0
	s_nop 0
merge:
	s_nop 0
	s_endpgm
