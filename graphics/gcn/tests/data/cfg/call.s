; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A GNM vertex shader calling its fetch shader (the shape of unemups4 inline_fetch_vs.s).
; expect: [@0 @3]
	s_mov_b32 vcc_hi, 0x1234
	s_swappc_b64 s[0:1], s[0:1]
	v_mov_b32_e32 v1, v4
	exp pos0 v4, v5, v6, v7 done
	s_endpgm
