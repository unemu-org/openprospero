; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A selection inside a loop; the latch is the continue block (unemups4
; nested_cond_in_loop_body_structurizes). Both arms go on to the latch, so it is
; the selection's merge (S35).
; expect: [@0 loop@2([if@2.vccz([] | @3)->@4 continue]; cont @4)->@5 @5]
	s_nop 0
	s_nop 0
header:
	s_cbranch_vccz latch
	s_nop 0
latch:
	s_cbranch_vccnz header
	s_nop 0
	s_endpgm
