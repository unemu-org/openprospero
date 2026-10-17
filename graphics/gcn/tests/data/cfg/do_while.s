; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A one-block loop with a conditional back edge (unemups4
; natural_loop_splits_and_loop_query_finds_header_and_merge).
; expect: [@0 loop@1(if@1.vccnz(continue | break)->end; cont -)->@3 @3]
	s_nop 0
header:
	s_nop 0
	s_cbranch_vccnz header
	s_nop 0
	s_endpgm
