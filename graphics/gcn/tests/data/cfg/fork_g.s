; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; `s_cbranch_g_fork s[0:1], s[2:3]` after one instruction.
; expect-error: fork/join
	s_nop 0
	s_cbranch_g_fork s[0:1], s[2:3]
	s_endpgm
