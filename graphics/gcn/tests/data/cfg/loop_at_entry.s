; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A loop whose header is the program entry. unemups4 refused it (self_looping_entry_is_rejected);
; it is structured (a SPIR-V backend adds its own entry block).
; expect: [loop@0(if@0.vccnz(continue | break)->end; cont -)->@2 @2]
header:
	s_nop 0
	s_cbranch_vccnz header
	s_nop 0
	s_endpgm
