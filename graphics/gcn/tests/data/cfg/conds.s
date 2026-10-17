; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; One forward skip per conditional branch: scc0, scc1, vccz, vccnz, execz, execnz
; (unemups4 forward_cbranch_scc0/scc1).
; expect: [if@0.scc0([] | @1)->@2 if@2.scc1([] | @3)->@4 if@4.vccz([] | @5)->@6 if@6.vccnz([] | @7)->@8 if@8.execz([] | @9)->@10 if@10.execnz([] | @11)->@12 @12]
	s_cbranch_scc0 a
	s_nop 0
a:
	s_cbranch_scc1 b
	s_nop 0
b:
	s_cbranch_vccz c
	s_nop 0
c:
	s_cbranch_vccnz d
	s_nop 0
d:
	s_cbranch_execz e
	s_nop 0
e:
	s_cbranch_execnz f
	s_nop 0
f:
	s_endpgm
