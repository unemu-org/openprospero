; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A forward s_cbranch_vccz skipping one block (unemups4 forward_cbranch_vccz_splits_three_blocks,
; structurize_single_if).
; expect: [if@0.vccz([] | @2)->@3 @3]
	s_nop 0
	s_cbranch_vccz merge
	s_nop 0
merge:
	s_nop 0
	s_endpgm
