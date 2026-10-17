; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; Dwords no path reaches are not decoded: a dead word between the arms and data after the end
; (unemups4 branch_over_endpgm_with_dead_filler_builds_without_panic). 0xffffffff and 0xbf9b0000
; do not decode.
; expect: if@0.execnz(@4 | @2)->end
; expect-extent: 6 1
	s_nop 0
	s_cbranch_execnz cont
	s_endpgm
	.long 0xffffffff
cont:
	s_getpc_b64 s[0:1]
	s_endpgm
	.long 0xbf9b0000
