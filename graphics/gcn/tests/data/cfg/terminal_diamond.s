; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; Both arms end the program (unemups4 early_terminate_idiom_builds_terminal_diamond).
; expect: if@0.execnz(@3 | @2)->end
	s_nop 0
	s_cbranch_execnz cont
	s_endpgm
cont:
	s_nop 0
	s_endpgm
