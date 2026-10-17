; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; `s_cbranch_i_fork s[0:1], 2` after one instruction.
; expect-error: fork/join
	s_nop 0
	s_cbranch_i_fork s[0:1], 2
	s_endpgm
