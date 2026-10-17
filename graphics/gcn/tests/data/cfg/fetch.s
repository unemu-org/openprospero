; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A fetch shader: returns with s_setpc_b64 through the pair the call saved (the shape of unemups4
; fetch_pos_vs.s).
; kind: subroutine
; expect: @0
	s_load_dwordx4 s[8:11], s[2:3], 0x0
	s_waitcnt lgkmcnt(0)
	buffer_load_format_xyzw v[4:7], v0, s[8:11], 0 idxen
	s_waitcnt vmcnt(0)
	s_setpc_b64 s[0:1]
