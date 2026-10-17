; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; Scalar registers and SCC each instruction may write (exec::scalar_writes), per the ISA guide's
; chapter 12 descriptions: implicit VCC/EXEC/SCC, scalar destinations of vector instructions,
; register widths, and instructions without a destination.
; expect: [@0 @34]
	s_mov_b32 s5, s1                               ; writes: s5
	s_mov_b64 s[4:5], exec                         ; writes: s4 s5
	s_and_saveexec_b64 s[2:3], vcc                 ; writes: s2 s3 exec_lo exec_hi scc
	s_and_b64 vcc, exec, s[0:1]                    ; writes: vcc_lo vcc_hi scc
	s_cmp_eq_u32 s0, 1                             ; writes: scc
	s_movk_i32 m0, 0x10                            ; writes: m0
	s_cmpk_eq_i32 s3, 0x10                         ; writes: scc
	s_setreg_b32 hwreg(HW_REG_MODE), s1            ; writes: -
	s_bcnt1_i32_b64 s7, s[0:1]                     ; writes: s7 scc
	s_movreld_b32 s1, s2                           ; writes: s0-s103
	s_cselect_b32 s9, s1, s2                       ; writes: s9
	s_load_dwordx4 s[8:11], s[2:3], 0x0            ; writes: s8 s9 s10 s11
	s_memtime s[12:13]                             ; writes: s12 s13
	s_dcache_inv                                   ; writes: -
	v_readfirstlane_b32 s20, v1                    ; writes: s20
	v_readlane_b32 s21, v1, 2                      ; writes: s21
	v_writelane_b32 v1, s21, 2                     ; writes: -
	v_add_i32_e32 v1, vcc, v2, v3                  ; writes: vcc_lo vcc_hi
	v_add_i32_e64 v1, s[22:23], v2, v3             ; writes: s22 s23
	v_cmp_lt_f32_e32 vcc, v1, v2                   ; writes: vcc_lo vcc_hi
	v_cmpx_lt_f32_e32 vcc, v1, v2                  ; writes: vcc_lo vcc_hi exec_lo exec_hi
	v_cmp_lt_f32_e64 s[24:25], v1, v2              ; writes: s24 s25
	v_cmpx_lt_f32_e64 s[26:27], v1, v2             ; writes: s26 s27 exec_lo exec_hi
	v_mad_u64_u32 v[1:2], s[28:29], v3, v4, v[5:6] ; writes: s28 s29
	v_add_f32_e32 v1, v2, v3                       ; writes: -
	buffer_load_dword v1, v2, s[4:7], 0 offen      ; writes: -
	s_waitcnt 0                                    ; writes: -
	s_getpc_b64 s[30:31]                           ; writes: s30 s31
	s_swappc_b64 s[32:33], s[34:35]                ; writes: s32 s33
	s_mul_i32 s36, s1, s2                          ; writes: s36
	s_endpgm                                       ; writes: -
