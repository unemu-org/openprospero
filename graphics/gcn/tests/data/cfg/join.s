; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; `s_cbranch_join s0` after one instruction.
; expect-error: fork/join
	s_nop 0
	s_cbranch_join s0
	s_endpgm
