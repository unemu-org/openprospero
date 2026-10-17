; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; `s_cbranch_cdbgsys 1` after one instruction.
; expect-error: debug branch
	s_nop 0
	s_cbranch_cdbgsys 1
	s_endpgm
