; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A subroutine that calls.
; kind: subroutine
; expect-error: nested call
	s_swappc_b64 s[2:3], s[4:5]
	s_setpc_b64 s[0:1]
