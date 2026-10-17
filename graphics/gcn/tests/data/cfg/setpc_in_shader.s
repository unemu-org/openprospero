; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; `s_setpc_b64 s[0:1]` after one instruction.
; expect-error: indirect jump
	s_nop 0
	s_setpc_b64 s[0:1]
	s_endpgm
