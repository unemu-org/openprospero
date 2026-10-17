; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; Exit edges to two different blocks that both continue: one merge cannot take both without a
; guard variable.
; expect-error: loop exits
	s_nop 0
header:
	s_nop 0
	s_cbranch_execz exit_a
	s_nop 0
	s_cbranch_vccnz header
	s_nop 0
	s_branch join
exit_a:
	s_nop 0
join:
	s_nop 0
	s_endpgm
