; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A reachable dword that does not decode (SOPP opcode 27).
; expect-error: decode
	s_nop 0
	.long 0xbf9b0000
	s_endpgm
