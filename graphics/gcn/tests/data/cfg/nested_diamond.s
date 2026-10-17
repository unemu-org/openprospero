; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A diamond in the fall arm of a diamond (unemups4 structurize_nested_diamond).
; expect: [if@0.vccz(@9 | [if@2.vccz(@6 | @4)->@8 @8])->@10 @10]
	s_nop 0
	s_cbranch_vccz outer_b
	s_nop 0
	s_cbranch_vccz inner_b
	s_nop 0
	s_branch inner_merge
inner_b:
	s_nop 0
	s_nop 0
inner_merge:
	s_branch outer_merge
outer_b:
	s_nop 0
outer_merge:
	s_nop 0
	s_endpgm
