; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; ACO's merged break test inside a loop (aco_lower_branches.cpp try_merge_break_with_continue):
; the SCC branch tests a mask derived from EXEC on every path, the back edge included. unemups4
; skipped every program with a backward edge.
; expect: [@0 loop@1(if@1.execz(continue | if@4.scc0(break | continue)->end)->end; cont @6)->@8 @8]
; expect-scc-mask: @4
	s_mov_b64 s[0:1], exec
header:
	v_cmp_lt_f32_e32 vcc, 0, v0
	s_and_saveexec_b64 s[2:3], vcc
	s_cbranch_execz cont
	s_andn2_b64 s[0:1], s[0:1], exec
	s_cbranch_scc0 exit
cont:
	s_mov_b64 exec, s[0:1]
	s_branch header
exit:
	s_endpgm
