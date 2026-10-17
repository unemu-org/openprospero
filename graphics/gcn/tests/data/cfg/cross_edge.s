; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; Both arms of a selection reach block c, which leads into a loop: the tail from c is not
; duplicated.
; expect-error: cross edge
	s_cbranch_vccz c
	s_nop 0
	s_cbranch_vccz c
	s_branch d
c:
	s_nop 0
header:
	s_nop 0
	s_cbranch_vccnz header
d:
	s_nop 0
	s_endpgm
