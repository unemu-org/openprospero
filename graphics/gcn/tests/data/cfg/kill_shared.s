; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; LLVM 21's lowering of two llvm.amdgcn.kill (one inside an if): both kill sites branch to one
; shared block that ends the wave (@17). No block post-dominates the entry, so the first block
; both arms reach (@17) is its merge; the export tail @13 is reached from two regions and is
; emitted twice. Both SCC branches test a mask derived from EXEC.
; expect: [if@0.scc0([] | [if@4.execz(@13 | [])->@9 if@9.scc0([] | [@12 @13])->@17])->@17 @17]
; expect-duplicated: @13
; expect-scc-mask: @0 @9
	s_mov_b64 s[0:1], exec
	v_cmp_ngt_f32_e32 vcc, 0, v0
	s_andn2_b64 s[0:1], s[0:1], vcc
	s_cbranch_scc0 kill
	s_andn2_b64 exec, exec, vcc
	v_cmp_lt_f32_e32 vcc, v1, v0
	s_and_saveexec_b64 s[2:3], vcc
	s_xor_b64 s[2:3], exec, s[2:3]
	s_cbranch_execz join
	v_cmp_ngt_f32_e32 vcc, 0.5, v1
	s_andn2_b64 s[0:1], s[0:1], vcc
	s_cbranch_scc0 kill
	s_andn2_b64 exec, exec, vcc
join:
	s_or_b64 exec, exec, s[2:3]
	exp mrt0 v0, v1, v0, v1 done vm
	s_endpgm
kill:
	s_mov_b64 exec, 0
	exp null off, off, off, off done vm
	s_endpgm
