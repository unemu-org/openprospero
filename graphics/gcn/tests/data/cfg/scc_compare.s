; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; SCC from a scalar compare (unemups4 scalar_compare_scc_branch_is_not_folded).
; expect: [if@0.scc0([] | @2)->@3 @3]
; expect-scc-mask:
	s_cmp_eq_u32 s0, 3
	s_cbranch_scc0 merge
	s_nop 0
merge:
	s_nop 0
	s_endpgm
