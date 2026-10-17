; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; Two back edges to one header. unemups4 refused it (structurize_two_back_edges_to_one_header_defers);
; each back edge is a continue straight to the header.
; expect: [@0 loop@1(if@1.vccnz(continue | if@3.vccz(continue | break)->end)->end; cont -)->@5 @5]
	s_nop 0
header:
	s_nop 0
	s_cbranch_vccnz header
	s_nop 0
	s_cbranch_vccz header
	s_nop 0
	s_endpgm
