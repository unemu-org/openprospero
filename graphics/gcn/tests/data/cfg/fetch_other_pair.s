; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A fetch shader returning through s[4:5].
; kind: subroutine
; expect: @0
	s_nop 0
	s_setpc_b64 s[4:5]
