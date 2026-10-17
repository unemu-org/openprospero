; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; Exit edges to two different blocks, one of which ends the program (unemups4
; structurize_loop_with_two_exits_to_different_blocks_defers). unemups4 refused it; the block that
; ends the program sits in the loop body as a terminal arm and is emitted again after the merge.
; expect: [@0 loop@1(if@1.execz(@7 | continue)->end; cont @3)->@5 @5 @7]
; expect-duplicated: @7
	s_nop 0
header:
	s_nop 0
	s_cbranch_execz exit_a
	s_nop 0
	s_cbranch_vccnz header
	s_nop 0
	s_nop 0
exit_a:
	s_nop 0
	s_endpgm
