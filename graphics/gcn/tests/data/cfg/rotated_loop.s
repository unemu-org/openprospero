; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A rotated loop as LLVM lays it out: the entry jumps forward to the test at the bottom, the
; body is above it. The header (the test) comes after the body in memory; unemups4 took the
; backward-in-memory edge from the test to the body for an irreducible cycle.
; expect: [@0 loop@4(if@4.vccnz(continue | break)->end; cont @2)->@6 @6]
	s_nop 0
	s_branch cond
body:
	s_nop 0
	s_nop 0
cond:
	s_nop 0
	s_cbranch_vccnz body
	s_endpgm
