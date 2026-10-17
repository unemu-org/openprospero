; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; `s_rfe_b64 s[0:1]` after one instruction.
; expect-error: trap
	s_nop 0
	s_rfe_b64 s[0:1]
	s_endpgm
