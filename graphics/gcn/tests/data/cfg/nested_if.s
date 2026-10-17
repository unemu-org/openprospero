; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; An if inside the fall arm of another (unemups4 structurize_nested_if).
; expect: [if@0.vccz([] | [if@2.vccz([] | @4)->@5 @5])->@6 @6]
	s_nop 0
	s_cbranch_vccz outer
	s_nop 0
	s_cbranch_vccz inner
	s_nop 0
inner:
	s_nop 0
outer:
	s_nop 0
	s_endpgm
