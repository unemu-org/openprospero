; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A scalar load overwrites the saved mask (unemups4 clobbering_the_saved_mask_drops_its_exec_rooting).
; expect: if@0.scc0(@6 | @4)->end
; expect-scc-mask:
	s_mov_b64 s[2:3], exec
	s_load_dwordx4 s[0:3], s[12:13], 0x0
	s_andn2_b64 s[2:3], s[2:3], vcc
	s_cbranch_scc0 dead
	s_nop 0
	s_endpgm
dead:
	s_nop 0
	s_endpgm
