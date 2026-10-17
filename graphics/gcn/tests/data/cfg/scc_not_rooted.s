; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; The mask comes from an SGPR pair never derived from EXEC (unemups4
; non_exec_rooted_mask_scc_branch_is_not_folded).
; expect: if@0.scc0(@4 | @2)->end
; expect-scc-mask:
	s_andn2_b64 s[2:3], s[4:5], vcc
	s_cbranch_scc0 dead
	s_nop 0
	s_endpgm
dead:
	s_nop 0
	s_endpgm
