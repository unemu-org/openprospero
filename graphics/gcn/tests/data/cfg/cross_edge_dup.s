; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; Block c is reached from both arms of the first selection (unemups4
; structurize_non_reconverging_cross_edge_defers). unemups4 refused it; c is emitted again in the
; second arm.
; expect: [if@0.vccz(@5 | if@2.vccz(@5 | @4)->@6)->@6 @6]
; expect-duplicated: @5
	s_nop 0
	s_cbranch_vccz c
	s_nop 0
	s_cbranch_vccz c
	s_branch d
c:
	s_nop 0
d:
	s_nop 0
	s_endpgm
