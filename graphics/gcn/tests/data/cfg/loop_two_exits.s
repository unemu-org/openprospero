; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; Two exit edges to one merge (unemups4 structurize_loop_with_two_exits_to_one_merge).
; expect: [@0 loop@1(if@1.execz(break | continue)->end; cont @3)->@5 @5]
	s_nop 0
header:
	s_nop 0
	s_cbranch_execz merge
	s_nop 0
	s_cbranch_vccnz header
merge:
	s_nop 0
	s_endpgm
