; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; SCC tests a mask derived from EXEC (unemups4 exec_rooted_scc_branch_folds_to_the_mask_non_empty_edge).
; expect: if@0.scc0(@5 | @3)->end
; expect-scc-mask: @0
	s_mov_b64 s[2:3], exec
	s_andn2_b64 s[2:3], s[2:3], vcc
	s_cbranch_scc0 dead
	s_nop 0
	s_endpgm
dead:
	s_nop 0
	s_endpgm
