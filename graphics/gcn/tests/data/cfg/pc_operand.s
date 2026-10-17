; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; `s_swappc_b64 vcc, s[0:1]` after one instruction.
; expect-error: pc operand
	s_nop 0
	s_swappc_b64 vcc, s[0:1]
	s_endpgm
