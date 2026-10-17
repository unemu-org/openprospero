; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; `s_branch -5` after one instruction.
; expect-error: target out of range
	s_nop 0
	s_branch -5
	s_endpgm
