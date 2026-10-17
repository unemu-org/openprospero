; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A uniform skip whose target is also the fall-through of a later discard early-out (unemups4
; folding_the_discard_early_out_makes_overlapping_exits_nest). unemups4 needed to rewrite the
; discard branch to nest it; it nests as is: both arms meet at the alpha block.
; expect: [if@0.scc0([] | if@3.scc0(@8 | [])->@5)->@5 @5]
; expect-scc-mask: @3
	s_mov_b64 s[2:3], exec
	s_cmp_eq_u32 s8, 0
	s_cbranch_scc0 alpha
	s_andn2_b64 s[2:3], s[2:3], vcc
	s_cbranch_scc0 dead
alpha:
	s_nop 0
	s_nop 0
	s_endpgm
dead:
	s_nop 0
	s_endpgm
