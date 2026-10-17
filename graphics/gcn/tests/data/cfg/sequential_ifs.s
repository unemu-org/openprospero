; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; Two ifs in a row: the first merge is the second header (unemups4 structurize_sequential_ifs).
; expect: [if@0.vccz([] | @2)->@3 if@3.vccz([] | @5)->@6 @6]
	s_nop 0
	s_cbranch_vccz a
	s_nop 0
a:
	s_nop 0
	s_cbranch_vccz b
	s_nop 0
b:
	s_nop 0
	s_endpgm
