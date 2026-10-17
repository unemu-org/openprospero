; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; Exit test at the top, unconditional s_branch latch (unemups4
; structurize_while_loop_with_top_exit_and_unconditional_latch).
; expect: [@0 loop@1(if@1.execz(break | continue)->end; cont @3)->@6 @6]
	s_nop 0
header:
	s_nop 0
	s_cbranch_execz exit
	s_nop 0
	s_nop 0
	s_branch header
exit:
	s_nop 0
	s_endpgm
