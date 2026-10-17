; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A cycle entered at two blocks (unemups4 structurize_irreducible_two_entry_cycle_defers). The
; s_endpgm is unreachable and not decoded.
; expect-error: irreducible
	s_nop 0
	s_cbranch_vccz x
z:
	s_nop 0
	s_branch y
x:
	s_nop 0
y:
	s_nop 0
	s_branch z
	s_endpgm
