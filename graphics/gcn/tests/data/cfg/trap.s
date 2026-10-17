; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; `s_trap 2` after one instruction.
; expect-error: trap
	s_nop 0
	s_trap 2
	s_endpgm
