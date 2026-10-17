; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A loop without an exit edge (unemups4 exitless_backward_branch_is_rejected).
; expect-error: loop without exit
	s_nop 0
header:
	s_nop 0
	s_branch header
	s_endpgm
