; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A fetch shader overwriting s1, half of the return-address pair.
; kind: subroutine
; expect: @0
	s_mov_b32 s1, 0
	s_setpc_b64 s[0:1]
