; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A branch into the literal of the next instruction.
; expect-error: overlap
	s_cbranch_scc0 1
	s_mov_b32 s0, 0x12345678
	s_endpgm
