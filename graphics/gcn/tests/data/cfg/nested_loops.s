; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; An inner loop with a break, inside an outer loop whose latch is the inner merge.
; expect: [@0 loop@1([@1 loop@2(if@2.scc0(break | continue)->end; cont @4)->@6 continue]; cont @6)->@8 @8]
	s_nop 0
outer:
	s_nop 0
inner:
	s_nop 0
	s_cbranch_scc0 inner_exit
	s_nop 0
	s_cbranch_vccnz inner
inner_exit:
	s_nop 0
	s_cbranch_execnz outer
	s_endpgm
