#!/usr/bin/env python3
# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause
"""Known-answer cases for the GCN interpreter, in a form a PS4 harness can replay unchanged.

Each case is a program (assembly, assembled here by llvm-mc for gfx701, with `s_endpgm`
appended), the initial wave and memory, and the expected registers and memory. The expected
values come from the ISA guide's text for the opcode (page in `ref`), IEEE 754 for float
results, and, where the guide is ambiguous, the interpreter's documented choice with the
open question's id in `open` (docs/research/port-gcn-interp.md); those are the cases the
console run decides. Nothing here is taken from an interpreter's output.

    LLVM_MC=/opt/homebrew/opt/llvm@21/bin/llvm-mc python3 -I oracle/interp_cases.py

Writes tests/data/interp_cases.txt. Format (one item per line, `#` comments):

    case <name>
    ref <guide page>            open <question id>          (optional)
    asm <source line>           (informative; `code` is what runs)
    code <hex dwords>
    init <key> <value...>       expect <key> <value...>
    end

Keys: `exec`, `vcc` (64-bit), `scc`, `m0`, `mode`, `sN`, `vN` (every lane), `vN[l]` (one
lane), `lds_size <bytes>`, `lds <byte offset> <dwords>`, `region <va> <bytes>` (memory the
program may touch; everything else faults), `mem <va> <dwords>`, and for `expect` also
`error <reason>`. A value is hex or decimal, `lane` (the lane number), `lane*N`, `nan`
(any NaN, for results whose NaN bits are an open question), or `pc+N` (the code VA plus N).
An `expect vN` covers the lanes of the initial EXEC; other lanes must keep their initial
value. Defaults: everything zero, EXEC all ones, code at VA 0x10000000.
"""
import os
import re
import struct
import subprocess
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.dirname(HERE)
LLVM_MC = os.environ.get("LLVM_MC", "/opt/homebrew/opt/llvm@21/bin/llvm-mc")


def f(x):
    """f32 bits of x (x must be exactly representable)."""
    b = struct.unpack("<I", struct.pack("<f", x))[0]
    assert struct.unpack("<f", struct.pack("<I", b))[0] == x or x != x, x
    return b


def fr(x):
    """f32 bits of x rounded to nearest."""
    return struct.unpack("<I", struct.pack("<f", x))[0]


INF, NINF, MAXF = 0x7F800000, 0xFF800000, 0x7F7FFFFF
QNAN, SNAN = 0x7FC00001, 0x7F800001
DEN = 0x00000001  # smallest positive denormal
NZERO = 0x80000000
ALL = 0xFFFFFFFFFFFFFFFF
# MODE values (guide table 3.3): FP_DENORM single-precision field at [5:4]
M_FLUSH = 0x00          # flush input and output denorms
M_DENORM = 0x30         # allow input and output denorms
M_IEEE = 0x200
M_DX10 = 0x100

CASES = []


def C(name, ref, asm, init=None, expect=None, open_=None):
    CASES.append((name, ref, asm if isinstance(asm, list) else [asm], init or {}, expect or {}, open_))


def vsharp(base, stride=0, num=0, dfmt=4, nfmt=4, dst_sel=(4, 5, 6, 7), swizzle=False, es=1, istr=0, tid=False):
    """The four dwords of a V# (guide table 8.5)."""
    w0 = base & 0xFFFFFFFF
    w1 = (base >> 32) & 0xFFFF | (stride & 0x3FFF) << 16 | (1 << 31 if swizzle else 0)
    w2 = num
    w3 = (dst_sel[0] | dst_sel[1] << 3 | dst_sel[2] << 6 | dst_sel[3] << 9 | nfmt << 12 | dfmt << 15
          | es << 19 | istr << 21 | (1 << 23 if tid else 0))
    return [w0, w1, w2, w3]


def sgprs(base, words):
    return {f"s{base + k}": w for k, w in enumerate(words)}


# ---------------------------------------------------------------- SOP2 (12-1 .. 12-12)
C("s_add_u32.carry", "12-2", "s_add_u32 s2, s0, s1", {"s0": 0xFFFFFFFF, "s1": 1}, {"s2": 0, "scc": 1})
C("s_add_u32.nocarry", "12-2", "s_add_u32 s2, s0, s1", {"s0": 5, "s1": 7, "scc": 1}, {"s2": 12, "scc": 0})
C("s_addc_u32.carry_in", "12-2", "s_addc_u32 s2, s0, s1", {"s0": 0xFFFFFFFE, "s1": 1, "scc": 1}, {"s2": 0, "scc": 1})
C("s_sub_u32.borrow", "12-11", "s_sub_u32 s2, s0, s1", {"s0": 0, "s1": 1}, {"s2": 0xFFFFFFFF, "scc": 1})
C("s_subb_u32.borrow_in", "12-11", "s_subb_u32 s2, s0, s1", {"s0": 1, "s1": 1, "scc": 1}, {"s2": 0xFFFFFFFF, "scc": 1})
C("s_add_i32.overflow", "12-2", "s_add_i32 s2, s0, s1", {"s0": 0x7FFFFFFF, "s1": 1}, {"s2": 0x80000000, "scc": 1})
C("s_add_i32.no_overflow_with_carry", "12-2", "s_add_i32 s2, s0, s1", {"s0": 0xFFFFFFFF, "s1": 1}, {"s2": 0, "scc": 0})
C("s_sub_i32.borrow_not_overflow", "12-11", "s_sub_i32 s2, s0, s1", {"s0": 0, "s1": 1}, {"s2": 0xFFFFFFFF, "scc": 0}, "Q-sub-i32-scc")
C("s_sub_i32.overflow", "12-11", "s_sub_i32 s2, s0, s1", {"s0": 0x80000000, "s1": 1}, {"s2": 0x7FFFFFFF, "scc": 1})
C("s_mul_i32.low_bits_scc_kept", "12-9", "s_mul_i32 s2, s0, s1", {"s0": 0x10000, "s1": 0x10001, "scc": 1}, {"s2": 0x10000, "scc": 1})
C("s_lshl_b32.shift_mod_32", "12-7", "s_lshl_b32 s2, s0, s1", {"s0": 1, "s1": 33}, {"s2": 2, "scc": 1})
C("s_lshr_b32.zero_result", "12-7", "s_lshr_b32 s2, s0, s1", {"s0": 1, "s1": 1, "scc": 1}, {"s2": 0, "scc": 0})
C("s_ashr_i32.negative", "12-3", "s_ashr_i32 s2, s0, s1", {"s0": 0x80000000, "s1": 4}, {"s2": 0xF8000000, "scc": 1})
C("s_lshr_b64.shift_64_is_0", "12-7", "s_lshr_b64 s[2:3], s[0:1], s4", {"s0": 0x89ABCDEF, "s1": 0x01234567, "s4": 64}, {"s2": 0x89ABCDEF, "s3": 0x01234567, "scc": 1})
C("s_lshl_b64.cross_dword", "12-7", "s_lshl_b64 s[2:3], s[0:1], 4", {"s0": 0xF0000001, "s1": 0}, {"s2": 0x10, "s3": 0xF})
C("s_bfe_u32.field", "12-5", "s_bfe_u32 s2, s0, s1", {"s0": 0xF0F0F0F0, "s1": 8 << 16 | 4}, {"s2": 0x0F, "scc": 1}, "Q-s-bfe-layout")
C("s_bfe_i32.sign", "12-4", "s_bfe_i32 s2, s0, s1", {"s0": 0x00000F00, "s1": 4 << 16 | 8}, {"s2": 0xFFFFFFFF, "scc": 1}, "Q-s-bfe-layout")
C("s_bfe_u32.width_0", "12-5", "s_bfe_u32 s2, s0, s1", {"s0": 0xFFFFFFFF, "s1": 3, "scc": 1}, {"s2": 0, "scc": 0}, "Q-s-bfe-layout")
C("s_bfm_b32.mask", "12-5", "s_bfm_b32 s2, s0, s1", {"s0": 4, "s1": 8}, {"s2": 0xF00})
C("s_bfm_b32.width_32_is_0", "12-5", "s_bfm_b32 s2, s0, s1", {"s0": 32, "s1": 0}, {"s2": 0})
C("s_min_i32.scc_s0", "12-8", "s_min_i32 s2, s0, s1", {"s0": 0xFFFFFFFF, "s1": 1}, {"s2": 0xFFFFFFFF, "scc": 1})
C("s_min_u32.equal_scc", "12-8", "s_min_u32 s2, s0, s1", {"s0": 3, "s1": 3, "scc": 1}, {"s2": 3, "scc": 0}, "Q-s-minmax-scc")
C("s_max_u32.scc_s1", "12-8", "s_max_u32 s2, s0, s1", {"s0": 1, "s1": 0xFFFFFFFF}, {"s2": 0xFFFFFFFF, "scc": 0})
C("s_cselect_b32", "12-6", "s_cselect_b32 s2, s0, s1", {"s0": 11, "s1": 22, "scc": 1}, {"s2": 11, "scc": 1})
C("s_cselect_b64.scc0", "12-6", "s_cselect_b64 s[2:3], s[4:5], s[6:7]", {"s4": 1, "s5": 2, "s6": 3, "s7": 4}, {"s2": 3, "s3": 4, "scc": 0})
C("s_and_b64.scc", "12-3", "s_and_b64 s[2:3], s[0:1], exec", {"s0": 0, "s1": 0x80000000, "exec": 0xFFFFFFFF00000000}, {"s2": 0, "s3": 0x80000000, "scc": 1})
C("s_andn2_b64.zero", "12-3", "s_andn2_b64 s[2:3], s[0:1], s[0:1]", {"s0": 7, "s1": 9, "scc": 1}, {"s2": 0, "s3": 0, "scc": 0})
C("s_xnor_b32", "12-12", "s_xnor_b32 s2, s0, s1", {"s0": 0xF0F0F0F0, "s1": 0xFF00FF00}, {"s2": 0xF00FF00F, "scc": 1})
C("s_absdiff_i32", "12-1", "s_absdiff_i32 s2, s0, s1", {"s0": 0xFFFFFFFE, "s1": 3}, {"s2": 5, "scc": 1})
C("s_mov_b64.inline_float_is_double", "12-25", "s_mov_b64 s[2:3], 1.0", {}, {"s2": 0, "s3": 0x3FF00000}, "Q-inline-float-64")
C("s_mov_b64.inline_int_sign_extends", "12-25", "s_mov_b64 s[2:3], -1", {}, {"s2": 0xFFFFFFFF, "s3": 0xFFFFFFFF})
C("s_mov_b64.literal_zero_extends", "12-25", "s_mov_b64 s[2:3], 0x80000000", {}, {"s2": 0x80000000, "s3": 0}, "Q-literal-64")
# ---------------------------------------------------------------- SOPK (12-13 .. 12-18)
C("s_movk_i32.sign_extends", "12-17", "s_movk_i32 s0, 0x8000", {}, {"s0": 0xFFFF8000})
C("s_cmovk_i32.scc0", "12-13", "s_cmovk_i32 s0, 5", {"s0": 9}, {"s0": 9})
C("s_cmpk_lt_i32.signed", "12-16", "s_cmpk_lt_i32 s0, 0xffff", {"s0": 0xFFFFFFFE}, {"scc": 1})
C("s_cmpk_lt_u32.unsigned", "12-16", "s_cmpk_lt_u32 s0, 0xffff", {"s0": 0xFFFFFFFE}, {"scc": 0})
C("s_addk_i32.overflow", "12-13", "s_addk_i32 s0, 1", {"s0": 0x7FFFFFFF}, {"s0": 0x80000000, "scc": 1})
C("s_mulk_i32.scc_kept", "12-17", "s_mulk_i32 s0, -2", {"s0": 3, "scc": 1}, {"s0": 0xFFFFFFFA, "scc": 1}, "Q-mulk-scc")
C("s_setreg.mode_and_getreg", "12-17", ["s_setreg_imm32_b32 hwreg(HW_REG_MODE, 4, 2), 3", "s_getreg_b32 s0, hwreg(HW_REG_MODE)"], {"mode": 0x200}, {"mode": 0x230, "s0": 0x230})
C("s_getreg.field", "12-16", "s_getreg_b32 s0, hwreg(HW_REG_MODE, 8, 2)", {"mode": 0x300}, {"s0": 3})
C("s_getreg.other_register", "12-16", "s_getreg_b32 s0, hwreg(HW_REG_STATUS)", {}, {"error": "unsupported"})
# ---------------------------------------------------------------- SOP1 (12-19 .. 12-31)
C("s_not_b32", "12-27", "s_not_b32 s1, s0", {"s0": 0xFFFFFFFF, "scc": 1}, {"s1": 0, "scc": 0})
C("s_wqm_b64", "12-30", "s_wqm_b64 s[2:3], s[0:1]", {"s0": 0x00000120, "s1": 0x80000000}, {"s2": 0x00000FF0, "s3": 0xF0000000, "scc": 1})
C("s_quadmask_b32", "12-28", "s_quadmask_b32 s1, s0", {"s0": 0x10000301}, {"s1": 0x85, "scc": 1})
C("s_brev_b32", "12-21", "s_brev_b32 s1, s0", {"s0": 0x00000001}, {"s1": 0x80000000})
C("s_bcnt1_i32_b64", "12-20", "s_bcnt1_i32_b64 s2, s[0:1]", {"s0": 0xFF, "s1": 0x80000000}, {"s2": 9, "scc": 1})
C("s_bcnt0_i32_b32.all_ones", "12-19", "s_bcnt0_i32_b32 s1, s0", {"s0": 0xFFFFFFFF, "scc": 1}, {"s1": 0, "scc": 0})
C("s_ff1_i32_b32.none", "12-23", "s_ff1_i32_b32 s1, s0", {"s0": 0}, {"s1": 0xFFFFFFFF})
C("s_ff1_i32_b64.high", "12-23", "s_ff1_i32_b64 s2, s[0:1]", {"s0": 0, "s1": 4}, {"s2": 34})
C("s_ff0_i32_b32", "12-23", "s_ff0_i32_b32 s1, s0", {"s0": 0x7}, {"s1": 3})
C("s_flbit_i32_b32", "12-24", "s_flbit_i32_b32 s1, s0", {"s0": 1}, {"s1": 31})
C("s_flbit_i32.positive", "12-24", "s_flbit_i32 s1, s0", {"s0": 0x40000000}, {"s1": 1})
C("s_flbit_i32.negative", "12-24", "s_flbit_i32 s1, s0", {"s0": 0xE0000000}, {"s1": 3})
C("s_flbit_i32.minus_one", "12-24", "s_flbit_i32 s1, s0", {"s0": 0xFFFFFFFF}, {"s1": 0xFFFFFFFF})
C("s_sext_i32_i16", "12-29", "s_sext_i32_i16 s1, s0", {"s0": 0x12348000}, {"s1": 0xFFFF8000})
C("s_bitset1_b64", "12-21", "s_bitset1_b64 s[2:3], s0", {"s0": 33}, {"s2": 0, "s3": 2})
C("s_abs_i32.min_int", "12-19", "s_abs_i32 s1, s0", {"s0": 0x80000000}, {"s1": 0x80000000, "scc": 1})
C("s_and_saveexec_b64", "12-19", "s_and_saveexec_b64 s[2:3], s[0:1]", {"exec": 0xFF, "s0": 0x0F0, "s1": 0}, {"s2": 0xFF, "s3": 0, "exec": 0xF0, "scc": 1})
C("s_andn2_saveexec_b64", "12-19", "s_andn2_saveexec_b64 s[2:3], s[0:1]", {"exec": 0xFF, "s0": 0x0F0F, "s1": 0}, {"s2": 0xFF, "exec": 0x0F00, "scc": 1})
C("s_or_saveexec_b64.to_vcc", "12-27", "s_or_saveexec_b64 vcc, s[0:1]", {"exec": 1, "s0": 2}, {"vcc": 1, "exec": 3, "scc": 1})
C("s_xor_saveexec_b64.empty", "12-31", "s_xor_saveexec_b64 s[2:3], exec", {"exec": 0x5}, {"s2": 5, "exec": 0, "scc": 0})
C("s_getpc_b64", "12-25", ["s_nop 0", "s_getpc_b64 s[0:1]"], {}, {"s0": "pc+8", "s1": 0})
C("s_movrels_b32", "12-26", "s_movrels_b32 s0, s4", {"m0": 2, "s6": 0x66}, {"s0": 0x66})
C("s_movreld_b32", "12-25", "s_movreld_b32 s1, s5", {"m0": 3, "s5": 0x55}, {"s4": 0x55, "s1": 0})
C("s_movrels_b32.out_of_range_reads_s0", "3-5", "s_movrels_b32 s1, s100", {"m0": 10, "s0": 0x55}, {"s1": 0x55})
# ---------------------------------------------------------------- SOPC (12-32 .. 12-36)
C("s_cmp_lt_i32", "12-35", "s_cmp_lt_i32 s0, s1", {"s0": 0xFFFFFFFF, "s1": 0}, {"scc": 1})
C("s_cmp_lt_u32", "12-35", "s_cmp_lt_u32 s0, s1", {"s0": 0xFFFFFFFF, "s1": 0, "scc": 1}, {"scc": 0})
C("s_bitcmp1_b64", "12-32", "s_bitcmp1_b64 s[0:1], s2", {"s1": 0x8000, "s2": 47}, {"scc": 1})
C("s_setvskip.skips_valu", "12-36", ["s_setvskip s0, s1", "v_mov_b32_e32 v0, 7", "s_mov_b32 s2, 9"], {"s0": 1, "s1": 0}, {"v0": 0, "s2": 9, "mode": 1 << 28})
# ---------------------------------------------------------------- branches (12-37 .. 12-39, 3.3)
C("s_cbranch_vccz.vcc_outside_exec", "12-39", ["s_cbranch_vccz skip", "s_mov_b32 s0, 1", "skip:"], {"vcc": 1 << 5, "exec": 1}, {"s0": 1})
C("s_cbranch_vccz.taken", "12-39", ["s_cbranch_vccz skip", "s_mov_b32 s0, 1", "skip:"], {"vcc": 0, "exec": 1}, {"s0": 0})
C("s_cbranch_execz.taken", "12-38", ["s_cbranch_execz skip", "s_mov_b32 s0, 1", "skip:"], {"exec": 0}, {"s0": 0})
C("s_cbranch_scc1.loop", "12-39", ["loop:", "s_add_u32 s0, s0, 1", "s_cmp_lt_u32 s0, 5", "s_cbranch_scc1 loop"], {}, {"s0": 5, "scc": 0})
C("exec_does_not_affect_scalar", "3-3", ["s_mov_b32 s0, 3", "v_mov_b32_e32 v0, 3"], {"exec": 0}, {"s0": 3, "v0": 0})
# ---------------------------------------------------------------- VOP2/VOP1/VOP3 float (12.7, 12.8, 12.10; 6.4)
C("v_add_f32.basic", "12-49", "v_add_f32_e32 v2, v0, v1", {"v0": f(1.5), "v1": f(2.25)}, {"v2": f(3.75)})
C("v_add_f32.inf_minus_inf", "12-49", "v_add_f32_e32 v2, v0, v1", {"v0": INF, "v1": NINF}, {"v2": "nan"}, "Q-nan-bits")
C("v_add_f32.nan_operand", "12-49", "v_add_f32_e32 v2, v0, v1", {"v0": f(1.0), "v1": QNAN}, {"v2": "nan"}, "Q-nan-bits")
C("v_add_f32.denorm_flushed", "6-7", "v_add_f32_e32 v2, v0, v1", {"v0": DEN, "v1": DEN, "mode": M_FLUSH}, {"v2": 0}, "Q-denorm-ops")
C("v_add_f32.denorm_kept", "6-7", "v_add_f32_e32 v2, v0, v1", {"v0": DEN, "v1": DEN, "mode": M_DENORM}, {"v2": 2})
C("v_add_f32.denorm_output_flushed", "6-7", "v_sub_f32_e32 v2, v0, v1", {"v0": 0x00800001, "v1": 0x00800000, "mode": 0x10}, {"v2": 0}, "Q-denorm-ops")
C("v_add_f32.round_mode_unmodelled", "6-7", "v_add_f32_e32 v2, v0, v1", {"v0": f(1.0), "v1": f(1.0), "mode": 1}, {"error": "mode"})
C("v_sub_f32", "12-69", "v_sub_f32_e32 v2, v0, v1", {"v0": f(1.0), "v1": f(3.0)}, {"v2": f(-2.0)})
C("v_subrev_f32", "12-71", "v_subrev_f32_e32 v2, v0, v1", {"v0": f(1.0), "v1": f(3.0)}, {"v2": f(2.0)})
C("v_mul_f32.zero_times_inf", "12-65", "v_mul_f32_e32 v2, v0, v1", {"v0": 0, "v1": INF}, {"v2": "nan"}, "Q-nan-bits")
C("v_mul_legacy_f32.zero_times_inf", "12-67", "v_mul_legacy_f32_e32 v2, v0, v1", {"v0": 0, "v1": INF}, {"v2": 0}, "Q-legacy-zero-sign")
C("v_mul_legacy_f32.zero_times_nan", "12-67", "v_mul_legacy_f32_e32 v2, v0, v1", {"v0": QNAN, "v1": NZERO}, {"v2": 0}, "Q-legacy-zero-sign")
# 1+2^-12 squared = 1 + 2^-11 + 2^-24: the product rounds (tie to even) to 1 + 2^-11.
C("v_mad_f32.two_roundings", "12-124", "v_mad_f32 v3, v0, v0, v1", {"v0": 0x3F800800, "v1": 0xBF801000}, {"v3": 0}, "Q-mad-rounding")
C("v_fma_f32.one_rounding", "12-121", "v_fma_f32 v3, v0, v0, v1", {"v0": 0x3F800800, "v1": 0xBF801000}, {"v3": 0x33800000})
C("v_mac_f32", "12-59", "v_mac_f32_e32 v2, v0, v1", {"v0": f(2.0), "v1": f(3.0), "v2": f(1.0)}, {"v2": f(7.0)})
C("v_madmk_f32", "12-60", "v_madmk_f32 v2, v0, 0x40400000, v1", {"v0": f(2.0), "v1": f(1.0)}, {"v2": f(7.0)})
C("v_madak_f32", "12-59", "v_madak_f32 v2, v0, v1, 0x3f800000", {"v0": f(2.0), "v1": f(3.0)}, {"v2": f(7.0)})
C("v_min_f32.nan_not_ieee", "12-63", "v_min_f32_e32 v2, v0, v1", {"v0": QNAN, "v1": f(1.0)}, {"v2": f(1.0)})
C("v_min_f32.snan_ieee", "12-63", "v_min_f32_e32 v2, v0, v1", {"v0": SNAN, "v1": f(1.0), "mode": M_IEEE}, {"v2": SNAN | 0x400000})
C("v_min_f32.snan_not_ieee", "12-63", "v_min_f32_e32 v2, v0, v1", {"v0": SNAN, "v1": f(1.0)}, {"v2": f(1.0)})
C("v_min_f32.signed_zeros", "12-63", "v_min_f32_e32 v2, v0, v1", {"v0": NZERO, "v1": 0}, {"v2": 0}, "Q-minmax-zero")
C("v_max_f32.signed_zeros_not_ieee", "12-60", "v_max_f32_e32 v2, v0, v1", {"v0": NZERO, "v1": 0}, {"v2": NZERO}, "Q-minmax-zero")
C("v_max_f32.signed_zeros_ieee", "12-60", "v_max_f32_e32 v2, v0, v1", {"v0": NZERO, "v1": 0, "mode": M_IEEE}, {"v2": 0}, "Q-minmax-zero")
C("v_max_legacy_f32.nan_second", "12-61", "v_max_legacy_f32_e32 v2, v0, v1", {"v0": f(1.0), "v1": QNAN}, {"v2": QNAN})
C("v_min_legacy_f32.nan_first", "12-64", "v_min_legacy_f32_e32 v2, v0, v1", {"v0": QNAN, "v1": f(1.0)}, {"v2": f(1.0)})
C("v_med3_f32", "12-128", "v_med3_f32 v3, v0, v1, v2", {"v0": f(3.0), "v1": f(1.0), "v2": f(2.0)}, {"v3": f(2.0)})
C("v_med3_f32.nan", "12-128", "v_med3_f32 v3, v0, v1, v2", {"v0": QNAN, "v1": f(1.0), "v2": f(2.0)}, {"v3": f(1.0)})
C("v_max3_f32", "12-127", "v_max3_f32 v3, v0, v1, v2", {"v0": f(-3.0), "v1": f(5.0), "v2": f(2.0)}, {"v3": f(5.0)})
C("v_floor_f32.negative_half", "12-90", "v_floor_f32_e32 v1, v0", {"v0": f(-0.5)}, {"v1": f(-1.0)})
C("v_ceil_f32.negative_half", "12-74", "v_ceil_f32_e32 v1, v0", {"v0": f(-0.5)}, {"v1": NZERO})
C("v_trunc_f32", "12-107", "v_trunc_f32_e32 v1, v0", {"v0": f(-2.75)}, {"v1": f(-2.0)})
C("v_rndne_f32.tie_even", "12-102", "v_rndne_f32_e32 v1, v0", {"v0": f(2.5)}, {"v1": f(2.0)})
C("v_rndne_f32.tie_even_negative", "12-102", "v_rndne_f32_e32 v1, v0", {"v0": f(-1.5)}, {"v1": f(-2.0)})
C("v_fract_f32.negative", "12-91", "v_fract_f32_e32 v1, v0", {"v0": f(-0.25)}, {"v1": f(0.75)})
C("v_fract_f32.inf", "12-91", "v_fract_f32_e32 v1, v0", {"v0": INF}, {"v1": "nan"}, "Q-fract-inf")
C("v_ldexp_f32", "12-56", "v_ldexp_f32_e32 v2, v0, v1", {"v0": f(1.0), "v1": 3}, {"v2": f(8.0)})
C("v_ldexp_f32.underflow", "12-56", "v_ldexp_f32_e32 v2, v0, v1", {"v0": f(1.0), "v1": 0xFFFFFF6A}, {"v2": 0})
C("v_frexp_mant_f32", "12-93", "v_frexp_mant_f32_e32 v1, v0", {"v0": f(8.0)}, {"v1": f(0.5)})
C("v_frexp_exp_i32_f32", "12-92", "v_frexp_exp_i32_f32_e32 v1, v0", {"v0": f(8.0)}, {"v1": 4})
C("v_rcp_f32.zero", "12-99", "v_rcp_f32_e32 v1, v0", {"v0": 0}, {"v1": INF})
C("v_rcp_f32.neg_zero", "12-99", "v_rcp_f32_e32 v1, v0", {"v0": NZERO}, {"v1": NINF})
C("v_rcp_f32.inf", "12-99", "v_rcp_f32_e32 v1, v0", {"v0": INF}, {"v1": 0})
C("v_rcp_f32.two", "12-99", "v_rcp_f32_e32 v1, v0", {"v0": f(2.0)}, {"v1": f(0.5)}, "Q-transcendental-precision")
C("v_rcp_legacy_f32.zero", "12-101", "v_rcp_legacy_f32_e32 v1, v0", {"v0": NZERO}, {"v1": 0})
C("v_rcp_clamp_f32.zero", "12-98", "v_rcp_clamp_f32_e32 v1, v0", {"v0": 0}, {"v1": MAXF})
C("v_rsq_f32.zero", "12-104", "v_rsq_f32_e32 v1, v0", {"v0": 0}, {"v1": INF})
C("v_rsq_f32.negative", "12-104", "v_rsq_f32_e32 v1, v0", {"v0": f(-1.0)}, {"v1": "nan"})
C("v_rsq_f32.four", "12-104", "v_rsq_f32_e32 v1, v0", {"v0": f(4.0)}, {"v1": f(0.5)}, "Q-transcendental-precision")
C("v_sqrt_f32.four", "12-106", "v_sqrt_f32_e32 v1, v0", {"v0": f(4.0)}, {"v1": f(2.0)}, "Q-transcendental-precision")
C("v_sqrt_f32.neg_zero", "12-106", "v_sqrt_f32_e32 v1, v0", {"v0": NZERO}, {"v1": NZERO})
C("v_sqrt_f32.negative", "12-106", "v_sqrt_f32_e32 v1, v0", {"v0": f(-4.0)}, {"v1": "nan"})
C("v_exp_f32.zero", "12-87", "v_exp_f32_e32 v1, v0", {"v0": NZERO}, {"v1": f(1.0)})
C("v_exp_f32.minus_inf", "12-87", "v_exp_f32_e32 v1, v0", {"v0": NINF}, {"v1": 0})
C("v_log_f32.one", "12-94", "v_log_f32_e32 v1, v0", {"v0": f(1.0)}, {"v1": 0})
C("v_log_f32.zero", "12-94", "v_log_f32_e32 v1, v0", {"v0": 0}, {"v1": NINF})
C("v_log_f32.negative", "12-94", "v_log_f32_e32 v1, v0", {"v0": f(-1.0)}, {"v1": "nan"})
C("v_log_clamp_f32.zero", "12-94", "v_log_clamp_f32_e32 v1, v0", {"v0": 0}, {"v1": 0xFF7FFFFF})
C("v_sin_f32.zero", "12-106", "v_sin_f32_e32 v1, v0", {"v0": 0}, {"v1": 0})
C("v_sin_f32.out_of_domain", "12-106", "v_sin_f32_e32 v1, v0", {"v0": f(300.0)}, {"v1": 0})
C("v_cos_f32.out_of_domain", "12-76", "v_cos_f32_e32 v1, v0", {"v0": f(-300.0)}, {"v1": f(1.0)})
C("v_cos_f32.zero", "12-76", "v_cos_f32_e32 v1, v0", {"v0": 0}, {"v1": f(1.0)}, "Q-transcendental-precision")
C("v_cubeid_sc_tc_ma", "12-116", ["v_cubeid_f32 v3, v0, v1, v2", "v_cubesc_f32 v4, v0, v1, v2", "v_cubetc_f32 v5, v0, v1, v2", "v_cubema_f32 v6, v0, v1, v2"],
  {"v0": f(1.0), "v1": f(0.5), "v2": f(0.25)}, {"v3": f(0.0), "v4": f(-0.25), "v5": f(-0.5), "v6": f(2.0)})
C("v_cubeid_f32.neg_z", "12-116", "v_cubeid_f32 v3, v0, v1, v2", {"v0": f(0.125), "v1": f(0.25), "v2": f(-1.0)}, {"v3": f(5.0)})
C("v_div_fixup_f32.x_over_zero", "12-119", "v_div_fixup_f32 v3, v0, v1, v2", {"v0": f(1.0), "v1": 0, "v2": f(1.0)}, {"v3": INF})
C("v_div_fixup_f32.zero_over_zero", "12-119", "v_div_fixup_f32 v3, v0, v1, v2", {"v0": f(1.0), "v1": 0, "v2": 0}, {"v3": 0xFFC00000})
C("v_div_fixup_f32.nan_numerator", "12-119", "v_div_fixup_f32 v3, v0, v1, v2", {"v0": f(1.0), "v1": f(2.0), "v2": 0x7F800002}, {"v3": 0x7FC00002})
C("v_div_fixup_f32.passes_quotient", "12-119", "v_div_fixup_f32 v3, v0, v1, v2", {"v0": f(0.5), "v1": f(2.0), "v2": f(1.0)}, {"v3": f(0.5)})
C("v_div_scale_f32.no_scaling", "12-139", "v_div_scale_f32 v3, vcc, v1, v1, v2", {"v1": f(3.0), "v2": f(6.0), "vcc": ALL}, {"v3": f(3.0), "vcc": 0}, "Q-div-scale")
C("v_div_fmas_f32.vcc_clear", "12-120", "v_div_fmas_f32 v3, v0, v1, v2", {"v0": f(2.0), "v1": f(3.0), "v2": f(1.0)}, {"v3": f(7.0)}, "Q-div-scale")
# ---------------------------------------------------------------- VOP3 modifiers (6.2.2)
C("vop3.neg_abs_mul2", "6-3", "v_add_f32_e64 v2, -v0, |v1| mul:2", {"v0": f(1.0), "v1": f(-3.0)}, {"v2": f(4.0)})
C("vop3.div2", "6-3", "v_mul_f32_e64 v2, v0, v1 div:2", {"v0": f(3.0), "v1": f(1.0)}, {"v2": f(1.5)})
C("vop3.clamp_high", "6-3", "v_add_f32_e64 v2, v0, v1 clamp", {"v0": f(1.0), "v1": f(0.5)}, {"v2": f(1.0)}, "Q-clamp-range")
C("vop3.clamp_negative", "6-3", "v_add_f32_e64 v2, v0, v1 clamp", {"v0": f(-1.0), "v1": f(0.5)}, {"v2": 0}, "Q-clamp-range")
C("vop3.clamp_nan_dx10", "3-4", "v_add_f32_e64 v2, v0, v1 clamp", {"v0": QNAN, "v1": f(0.5), "mode": M_DX10}, {"v2": 0})
C("vop3.clamp_nan_no_dx10", "3-4", "v_add_f32_e64 v2, v0, v1 clamp", {"v0": QNAN, "v1": f(0.5)}, {"v2": "nan"})
# ---------------------------------------------------------------- conversions (12-76 .. 12-87)
C("v_cvt_i32_f32.truncates", "12-83", "v_cvt_i32_f32_e32 v1, v0", {"v0": f(-1.875)}, {"v1": 0xFFFFFFFF})
C("v_cvt_i32_f32.nan", "12-83", "v_cvt_i32_f32_e32 v1, v0", {"v0": QNAN}, {"v1": 0})
C("v_cvt_i32_f32.inf", "12-83", "v_cvt_i32_f32_e32 v1, v0", {"v0": INF}, {"v1": 0x7FFFFFFF})
C("v_cvt_i32_f32.minus_inf", "12-83", "v_cvt_i32_f32_e32 v1, v0", {"v0": NINF}, {"v1": 0x80000001}, "Q-cvt-min-int")
C("v_cvt_u32_f32.negative", "12-86", "v_cvt_u32_f32_e32 v1, v0", {"v0": f(-1.0)}, {"v1": 0})
C("v_cvt_u32_f32.large", "12-86", "v_cvt_u32_f32_e32 v1, v0", {"v0": f(5368709120.0)}, {"v1": 0xFFFFFFFF})
C("v_cvt_f32_i32", "12-78", "v_cvt_f32_i32_e32 v1, v0", {"v0": 0xFFFFFFFF}, {"v1": f(-1.0)})
C("v_cvt_f32_u32.rounds", "12-78", "v_cvt_f32_u32_e32 v1, v0", {"v0": 0xFFFFFFFF}, {"v1": f(4294967296.0)})
C("v_cvt_flr_i32_f32", "12-82", "v_cvt_flr_i32_f32_e32 v1, v0", {"v0": f(-1.5)}, {"v1": 0xFFFFFFFE})
C("v_cvt_rpi_i32_f32.half", "12-86", "v_cvt_rpi_i32_f32_e32 v1, v0", {"v0": f(-0.5)}, {"v1": 0})
C("v_cvt_rpi_i32_f32.one_half", "12-86", "v_cvt_rpi_i32_f32_e32 v1, v0", {"v0": f(1.5)}, {"v1": 2})
C("v_cvt_f16_f32.one", "12-76", "v_cvt_f16_f32_e32 v1, v0", {"v0": f(1.0)}, {"v1": 0x3C00})
C("v_cvt_f16_f32.overflow", "12-76", "v_cvt_f16_f32_e32 v1, v0", {"v0": f(65520.0)}, {"v1": 0x7C00})
C("v_cvt_pkrtz_f16_f32", "12-56", "v_cvt_pkrtz_f16_f32_e32 v2, v0, v1", {"v0": f(1.0), "v1": f(65520.0)}, {"v2": 0x7BFF3C00})
C("v_cvt_f32_f16.denormal_half", "12-77", "v_cvt_f32_f16_e32 v1, v0", {"v0": 0x0001}, {"v1": 0x33800000})
C("v_cvt_f32_f16.upper_bits_ignored", "12-77", "v_cvt_f32_f16_e32 v1, v0", {"v0": 0xFFFF3C00}, {"v1": f(1.0)})
C("v_cvt_off_f32_i4", "12-85", ["v_cvt_off_f32_i4_e32 v1, v0", "v_cvt_off_f32_i4_e32 v2, v3"], {"v0": 0x8, "v3": 0x7}, {"v1": f(-0.5), "v2": f(0.4375)})
C("v_cvt_f32_ubyte1", "12-79", "v_cvt_f32_ubyte1_e32 v1, v0", {"v0": 0x0000FF00}, {"v1": f(255.0)})
C("v_cvt_pknorm_u16_f32", "12-55", "v_cvt_pknorm_u16_f32_e32 v2, v0, v1", {"v0": f(1.0), "v1": f(0.5)}, {"v2": 0x8000FFFF}, "Q-pack-rounding")
C("v_cvt_pknorm_i16_f32", "12-55", "v_cvt_pknorm_i16_f32_e32 v2, v0, v1", {"v0": f(-1.0), "v1": f(2.0)}, {"v2": 0x7FFF8001}, "Q-pack-rounding")
C("v_cvt_pk_u16_u32", "12-54", "v_cvt_pk_u16_u32_e32 v2, v0, v1", {"v0": 0x12345, "v1": 7}, {"v2": 0x0007FFFF})
C("v_cvt_pk_i16_i32", "12-53", "v_cvt_pk_i16_i32_e32 v2, v0, v1", {"v0": 0xFFFF0000, "v1": 40000}, {"v2": 0x7FFF8000})
C("v_cvt_pk_u8_f32", "12-118", "v_cvt_pk_u8_f32 v2, v0, 1, v1", {"v0": f(255.0), "v1": 0x11223344}, {"v2": 0x1122FF44}, "Q-pack-rounding")
# ---------------------------------------------------------------- integer VALU
C("v_add_i32.carry_partial_exec", "12-49", "v_add_i32_e32 v2, vcc, v0, v1", {"exec": 0b1011, "v0": 0xFFFFFFFF, "v1": 1, "vcc": ALL}, {"v2": 0, "vcc": 0b1011}, "Q-carry-inactive")
C("v_add_i32.vop3_carry_sgpr", "12-49", "v_add_i32_e64 v2, s[4:5], v0, v1", {"exec": 1, "v0": 0x80000000, "v1": 0x80000000}, {"v2": 0, "s4": 1, "s5": 0}, "Q-carry-inactive")
C("v_addc_u32.chain", "12-50", "v_addc_u32_e32 v2, vcc, v0, v1, vcc", {"exec": 1, "v0": 0xFFFFFFFF, "v1": 0, "vcc": 1}, {"v2": 0, "vcc": 1})
C("v_sub_i32.borrow", "12-70", "v_sub_i32_e32 v2, vcc, v0, v1", {"exec": 1, "v0": 0, "v1": 1}, {"v2": 0xFFFFFFFF, "vcc": 1})
C("v_subb_u32.borrow_in", "12-70", "v_subb_u32_e32 v2, vcc, v0, v1, vcc", {"exec": 1, "v0": 5, "v1": 5, "vcc": 1}, {"v2": 0xFFFFFFFF, "vcc": 1})
C("v_subbrev_u32", "12-71", "v_subbrev_u32_e32 v2, vcc, v0, v1, vcc", {"exec": 1, "v0": 3, "v1": 5, "vcc": 1}, {"v2": 1, "vcc": 0})
C("v_cndmask_b32.partial_exec", "12-53", "v_cndmask_b32_e32 v2, v0, v1, vcc", {"exec": 0b0111, "vcc": 0b0101, "v0": 10, "v1": 20, "v2": 99},
  {"v2[0]": 20, "v2[1]": 10, "v2[2]": 20, "v2[3]": 99})
C("v_cndmask_b32.vop3_sgpr", "12-53", "v_cndmask_b32_e64 v2, v0, v1, s[4:5]", {"exec": 3, "s4": 2, "v0": 1, "v1": 2}, {"v2[0]": 1, "v2[1]": 2})
C("v_mul_lo_u32", "12-135", "v_mul_lo_u32 v2, v0, v1", {"v0": 0x10000, "v1": 0x10001}, {"v2": 0x10000})
C("v_mul_hi_u32", "12-134", "v_mul_hi_u32 v2, v0, v1", {"v0": 0xFFFFFFFF, "v1": 0xFFFFFFFF}, {"v2": 0xFFFFFFFE})
C("v_mul_hi_i32", "12-134", "v_mul_hi_i32 v2, v0, v1", {"v0": 0xFFFFFFFF, "v1": 2}, {"v2": 0xFFFFFFFF})
C("v_mul_i32_i24.ignores_top_byte", "12-67", "v_mul_i32_i24_e32 v2, v0, v1", {"v0": 0xFF000003, "v1": 0x00FFFFFF}, {"v2": 0xFFFFFFFD})
C("v_mul_hi_i32_i24", "12-66", "v_mul_hi_i32_i24_e32 v2, v0, v1", {"v0": 0x00800000, "v1": 0x00800000}, {"v2": 0x00004000})
C("v_mul_u32_u24", "12-68", "v_mul_u32_u24_e32 v2, v0, v1", {"v0": 0xFF000002, "v1": 0x00000003}, {"v2": 6})
C("v_mad_u32_u24", "12-126", "v_mad_u32_u24 v3, v0, v1, v2", {"v0": 0x01000005, "v1": 2, "v2": 1}, {"v3": 11})
C("v_mad_u64_u32", "12-126", "v_mad_u64_u32 v[2:3], s[4:5], v0, v1, v[2:3]", {"exec": 1, "v0": 0xFFFFFFFF, "v1": 0xFFFFFFFF, "v2": 0xFFFFFFFF, "v3": 0xFFFFFFFF},
  {"v2": 0, "v3": 0xFFFFFFFE, "s4": 1, "s5": 0}, "Q-carry-inactive")
C("v_bfe_u32", "12-115", "v_bfe_u32 v3, v0, v1, v2", {"v0": 0xF0F0F0F0, "v1": 4, "v2": 8}, {"v3": 0x0F})
C("v_bfe_u32.past_msb", "12-115", "v_bfe_u32 v3, v0, v1, v2", {"v0": 0xF0000000, "v1": 28, "v2": 8}, {"v3": 0xF})
C("v_bfe_i32.sign", "12-114", "v_bfe_i32 v3, v0, v1, v2", {"v0": 0x00000080, "v1": 4, "v2": 4}, {"v3": 0xFFFFFFF8})
C("v_bfe_i32.width_0", "12-114", "v_bfe_i32 v3, v0, v1, v2", {"v0": 0xFFFFFFFF, "v1": 4, "v2": 32}, {"v3": 0})
C("v_bfi_b32", "12-115", "v_bfi_b32 v3, v0, v1, v2", {"v0": 0x00FF00FF, "v1": 0x11111111, "v2": 0x22222222}, {"v3": 0x22112211})
C("v_bfm_b32", "12-52", "v_bfm_b32_e32 v2, v0, v1", {"v0": 3, "v1": 4}, {"v2": 0x70})
C("v_alignbit_b32", "12-113", "v_alignbit_b32 v3, v0, v1, v2", {"v0": 0x11223344, "v1": 0x55667788, "v2": 8}, {"v3": 0x44556677})
C("v_alignbyte_b32", "12-113", "v_alignbyte_b32 v3, v0, v1, v2", {"v0": 0x11223344, "v1": 0x55667788, "v2": 2}, {"v3": 0x33445566}, "Q-alignbyte")
C("v_lshlrev_b32.shift_32", "12-57", "v_lshlrev_b32_e32 v2, v0, v1", {"v0": 32, "v1": 5}, {"v2": 5})
C("v_ashr_i32", "12-51", "v_ashr_i32_e32 v2, v0, v1", {"v0": 0x80000000, "v1": 31}, {"v2": 0xFFFFFFFF})
C("v_lshl_b64.by_32", "12-124", "v_lshl_b64 v[2:3], v[0:1], v4", {"v0": 0x12345678, "v1": 0, "v4": 32}, {"v2": 0, "v3": 0x12345678}, "Q-shift64-bits")
C("v_bcnt_u32_b32", "12-52", "v_bcnt_u32_b32_e64 v2, v0, v1", {"v0": 0xF0, "v1": 10}, {"v2": 14})
C("v_mbcnt_lo_hi", "12-62", ["v_mbcnt_lo_u32_b32_e64 v1, -1, 0", "v_mbcnt_hi_u32_b32_e64 v1, -1, v1"], {}, {"v1": "lane"})
C("v_mbcnt_lo_u32_b32.mask", "12-63", "v_mbcnt_lo_u32_b32_e64 v1, s0, 0", {"s0": 0x5, "exec": 0b1000}, {"v1[3]": 2})
C("v_ffbh_u32.zero", "12-89", "v_ffbh_u32_e32 v1, v0", {"v0": 0}, {"v1": 0xFFFFFFFF})
C("v_ffbh_u32", "12-89", "v_ffbh_u32_e32 v1, v0", {"v0": 0x00010000}, {"v1": 15})
C("v_ffbl_b32", "12-89", "v_ffbl_b32_e32 v1, v0", {"v0": 0x00010000}, {"v1": 16})
C("v_ffbh_i32.negative", "12-88", "v_ffbh_i32_e32 v1, v0", {"v0": 0xF0000000}, {"v1": 4})
C("v_bfrev_b32", "12-74", "v_bfrev_b32_e32 v1, v0", {"v0": 0x80000001}, {"v1": 0x80000001})
C("v_min3_i32", "12-131", "v_min3_i32 v3, v0, v1, v2", {"v0": 5, "v1": 0xFFFFFFFF, "v2": 3}, {"v3": 0xFFFFFFFF})
C("v_med3_u32", "12-129", "v_med3_u32 v3, v0, v1, v2", {"v0": 5, "v1": 0xFFFFFFFF, "v2": 3}, {"v3": 5})
C("v_sad_u8", "12-136", "v_sad_u8 v3, v0, v1, v2", {"v0": 0x01020304, "v1": 0x04030201, "v2": 100}, {"v3": 108})
C("v_sad_hi_u8", "12-136", "v_sad_hi_u8 v3, v0, v1, v2", {"v0": 0x01020304, "v1": 0x04030201, "v2": 1}, {"v3": 0x80001})
C("v_sad_u16", "12-137", "v_sad_u16 v3, v0, v1, v2", {"v0": 0x00010005, "v1": 0x00030002, "v2": 0}, {"v3": 5})
C("v_lerp_u8", "12-123", "v_lerp_u8 v3, v0, v1, v2", {"v0": 0x01020304, "v1": 0x02020202, "v2": 0x01000001}, {"v3": 0x02020203})
C("v_readlane_b32.ignores_exec", "12-69", "v_readlane_b32 s0, v0, 5", {"exec": 0, "v0[5]": 0x55}, {"s0": 0x55})
C("v_writelane_b32.ignores_exec", "12-72", "v_writelane_b32 v0, s0, 7", {"exec": 0, "s0": 0x77}, {"v0[7]": 0x77})
C("v_readfirstlane_b32", "12-102", "v_readfirstlane_b32 s0, v0", {"exec": 0b1100, "v0": "lane"}, {"s0": 2})
C("v_readfirstlane_b32.exec_zero", "12-102", "v_readfirstlane_b32 s0, v0", {"exec": 0, "v0[0]": 9}, {"s0": 9})
C("v_movrels_b32", "6-5", "v_movrels_b32_e32 v0, v1", {"m0": 2, "v3": 0x33}, {"v0": 0x33})
C("v_movreld_b32", "12-96", "v_movreld_b32_e32 v0, v1", {"m0": 2, "v1": 0x11}, {"v2": 0x11, "v0": 0})
# v_and_b32_e64 v2, v0, v1 with CLAMP set (LLVM refuses to write the form).
C("vop3.int_modifier_refused", "6-2", [".long 0xd2360802", ".long 0x00020300"], {}, {"error": "unsupported"})
# ---------------------------------------------------------------- compares (12.9)
C("v_cmp_lt_f32.nan", "12-109", "v_cmp_lt_f32_e32 vcc, v0, v1", {"exec": 3, "v0[0]": f(1.0), "v1[0]": f(2.0), "v0[1]": QNAN, "v1[1]": f(2.0)}, {"vcc": 1})
C("v_cmp_nge_f32.nan", "12-109", "v_cmp_nge_f32_e32 vcc, v0, v1", {"exec": 1, "v0": QNAN, "v1": f(2.0)}, {"vcc": 1})
C("v_cmp_u_f32", "12-109", "v_cmp_u_f32_e32 vcc, v0, v1", {"exec": 3, "v0[0]": f(1.0), "v0[1]": QNAN}, {"vcc": 2}, "Q-cmp-u")
C("v_cmp_o_f32", "12-109", "v_cmp_o_f32_e32 vcc, v0, v1", {"exec": 3, "v0[0]": f(1.0), "v0[1]": QNAN}, {"vcc": 1})
C("v_cmp_lg_f32.zeros", "12-109", "v_cmp_lg_f32_e32 vcc, v0, v1", {"exec": 1, "v0": NZERO, "v1": 0}, {"vcc": 0})
C("v_cmp_eq_u32.partial_exec", "12-109", "v_cmp_eq_u32_e32 vcc, v0, v1", {"exec": 0b0110, "vcc": ALL}, {"vcc": 0b0110})
C("v_cmp_lt_i32.vop3", "12-109", "v_cmp_lt_i32_e64 s[4:5], v0, v1", {"exec": 3, "v0[0]": 0xFFFFFFFF, "v0[1]": 1}, {"s4": 1, "s5": 0})
C("v_cmp_gt_u64", "12-110", "v_cmp_gt_u64_e32 vcc, v[0:1], v[2:3]", {"exec": 1, "v1": 1, "v2": 0xFFFFFFFF}, {"vcc": 1})
C("v_cmp_lt_i64", "12-110", "v_cmp_lt_i64_e32 vcc, v[0:1], v[2:3]", {"exec": 1, "v1": 0xFFFFFFFF, "v2": 0}, {"vcc": 1})
C("v_cmpx_gt_f32.writes_exec", "12-109", "v_cmpx_gt_f32_e32 vcc, v0, v1", {"exec": 0b111, "v0[0]": 0, "v0[1]": f(1.0), "v0[2]": f(2.0), "v1": 0}, {"vcc": 0b110, "exec": 0b110})
C("v_cmp_class_f32", "12-111", "v_cmp_class_f32_e32 vcc, v0, v1", {"exec": 0xF, "v0[0]": SNAN, "v0[1]": QNAN, "v0[2]": NINF, "v0[3]": DEN, "v1": 0x081, "mode": M_DENORM}, {"vcc": 0b1001}, "Q-class-bits")
C("v_cmp_class_f32.denorm_flushed", "12-111", "v_cmp_class_f32_e32 vcc, v0, v1", {"exec": 1, "v0": DEN, "v1": 1 << 6, "mode": M_FLUSH}, {"vcc": 1}, "Q-denorm-ops")
# ---------------------------------------------------------------- SMRD (12-44 .. 12-48)
C("s_load_dwordx2", "12-47", "s_load_dwordx2 s[2:3], s[0:1], 0x1", {"s0": 0x2000, "region": (0x2000, 16), "mem": (0x2000, [1, 2, 3, 4])}, {"s2": 2, "s3": 3})
C("s_load_dword.sgpr_byte_offset", "12-47", "s_load_dword s2, s[0:1], s4", {"s0": 0x2000, "s4": 6, "region": (0x2000, 16), "mem": (0x2000, [1, 2, 3, 4])}, {"s2": 2})
C("s_load_dword.literal_offset", "7-2", "s_load_dword s2, s[0:1], 0x100", {"s0": 0x2000, "region": (0x2400, 4), "mem": (0x2400, [0x77])}, {"s2": 0x77}, "Q-smrd-literal-units")
C("s_load_dword.unmapped", "12-47", "s_load_dword s2, s[0:1], 0x0", {"s0": 0x9000}, {"error": "memory"})
C("s_buffer_load_dwordx4.out_of_range", "12-45", "s_buffer_load_dwordx4 s[8:11], s[4:7], 0x0",
  {**sgprs(4, vsharp(0x3000, num=8)), "s10": 0xAA, "s11": 0xBB, "region": (0x3000, 16), "mem": (0x3000, [5, 6, 7, 8])}, {"s8": 5, "s9": 6, "s10": 0, "s11": 0})
C("s_memtime", "12-48", "s_memtime s[0:1]", {}, {"s0": 0, "s1": 0})
# ---------------------------------------------------------------- MUBUF/MTBUF (8.1, 12-149)
C("buffer_load_dword.offen", "8-7", "buffer_load_dword v1, v0, s[4:7], 0 offen offset:4",
  {**sgprs(4, vsharp(0x4000, num=64)), "v0": "lane*4", "exec": 3, "region": (0x4000, 64), "mem": (0x4000, list(range(16)))}, {"v1[0]": 1, "v1[1]": 2})
C("buffer_load_dword.out_of_range", "8-8", "buffer_load_dword v1, v0, s[4:7], 0 offen",
  {**sgprs(4, vsharp(0x4000, num=8)), "v0": 8, "v1": 0x99, "exec": 1, "region": (0x4000, 64)}, {"v1": 0})
C("buffer_load_dword.idxen_stride", "8-7", "buffer_load_dword v1, v0, s[4:7], 0 idxen offset:4",
  {**sgprs(4, vsharp(0x4000, stride=8, num=4)), "v0": 2, "exec": 1, "region": (0x4000, 64), "mem": (0x4000, list(range(16)))}, {"v1": 5})
C("buffer_load_dword.index_out_of_range", "8-8", "buffer_load_dword v1, v0, s[4:7], 0 idxen",
  {**sgprs(4, vsharp(0x4000, stride=8, num=4)), "v0": 4, "v1": 9, "exec": 1, "region": (0x4000, 64)}, {"v1": 0})
C("buffer_load_dword.soffset", "8-7", "buffer_load_dword v1, off, s[4:7], s8 offset:4",
  {**sgprs(4, vsharp(0x4000, num=64)), "s8": 8, "exec": 1, "region": (0x4000, 64), "mem": (0x4000, list(range(16)))}, {"v1": 3})
C("buffer_load_dword.swizzled", "8-7", "buffer_load_dword v1, v[0:1], s[4:7], 0 idxen offen",
  {**sgprs(4, vsharp(0x4000, stride=8, num=64, swizzle=True, es=1, istr=0)), "exec": 1, "v0": 9, "v1": 4, "region": (0x4000, 256), "mem": (0x4000, list(range(64)))},
  {"v1": 25}, "Q-swizzle-fields")
C("buffer_load_dword.add_tid", "8-6", "buffer_load_dword v1, off, s[4:7], 0",
  {**sgprs(4, vsharp(0x4000, stride=4, num=64, tid=True)), "exec": 0b110, "region": (0x4000, 256), "mem": (0x4000, list(range(64)))}, {"v1[1]": 1, "v1[2]": 2})
C("buffer_load_ubyte_sbyte", "12-150", ["buffer_load_ubyte v1, off, s[4:7], 0 offset:1", "buffer_load_sbyte v2, off, s[4:7], 0 offset:1"],
  {**sgprs(4, vsharp(0x4000, num=64)), "exec": 1, "region": (0x4000, 16), "mem": (0x4000, [0x0000F000])}, {"v1": 0xF0, "v2": 0xFFFFFFF0})
C("buffer_store_dword", "12-150", "buffer_store_dword v1, v0, s[4:7], 0 offen",
  {**sgprs(4, vsharp(0x4000, num=64)), "v0": "lane*4", "v1": "lane", "exec": 0b101, "region": (0x4000, 16)}, {"mem": (0x4000, [0, 0, 2, 0])})
C("buffer_store_dword.out_of_range_dropped", "8-8", "buffer_store_dword v1, v0, s[4:7], 0 offen",
  {**sgprs(4, vsharp(0x4000, num=4)), "v0": 4, "v1": 7, "exec": 1, "region": (0x4000, 16)}, {"mem": (0x4000, [0, 0, 0, 0])})
C("buffer_store_byte", "12-150", "buffer_store_byte v1, off, s[4:7], 0 offset:2",
  {**sgprs(4, vsharp(0x4000, num=64)), "v1": 0x1234, "exec": 1, "region": (0x4000, 4)}, {"mem": (0x4000, [0x00340000])})
C("buffer_load_format_xyzw.unorm8", "8-5", "buffer_load_format_xyzw v[0:3], off, s[4:7], 0",
  {**sgprs(4, vsharp(0x4000, num=64, dfmt=10, nfmt=0)), "exec": 1, "region": (0x4000, 4), "mem": (0x4000, [0xFF000033])},
  {"v0": fr(51 / 255), "v1": 0, "v2": 0, "v3": f(1.0)}, "Q-unorm-convert")
C("buffer_load_format_xy.dst_sel", "8-9", "buffer_load_format_xy v[0:1], off, s[4:7], 0",
  {**sgprs(4, vsharp(0x4000, num=64, dfmt=11, nfmt=4, dst_sel=(5, 1, 0, 0))), "exec": 1, "region": (0x4000, 8), "mem": (0x4000, [7, 9])},
  {"v0": 9, "v1": 1}, "Q-dst-sel-one")
C("buffer_load_format.unbound", "8-9", "buffer_load_format_xyzw v[0:3], off, s[4:7], 0", {"exec": 1, "v0": 5}, {"v0": 0, "v1": 0, "v2": 0, "v3": 0})
C("tbuffer_load_format_xy.sint16", "12-152", "tbuffer_load_format_xy v[1:2], off, s[4:7], 0 format:[BUF_DATA_FORMAT_16_16,BUF_NUM_FORMAT_SINT]",
  {**sgprs(4, vsharp(0x4000, num=64)), "exec": 1, "region": (0x4000, 4), "mem": (0x4000, [0x8000FFFF])}, {"v1": 0xFFFFFFFF, "v2": 0xFFFF8000})
C("tbuffer_load_format_x.snorm16", "12-152", "tbuffer_load_format_x v1, off, s[4:7], 0 format:[BUF_DATA_FORMAT_16,BUF_NUM_FORMAT_SNORM]",
  {**sgprs(4, vsharp(0x4000, num=64)), "exec": 1, "region": (0x4000, 4), "mem": (0x4000, [0x8000])}, {"v1": f(-1.0)}, "Q-snorm-min")
C("tbuffer_store_format_x.unorm8", "12-153", "tbuffer_store_format_x v1, off, s[4:7], 0 format:[BUF_DATA_FORMAT_8,BUF_NUM_FORMAT_UNORM]",
  {**sgprs(4, vsharp(0x4000, num=64)), "v1": f(0.5), "exec": 1, "region": (0x4000, 4)}, {"mem": (0x4000, [0x80])}, "Q-pack-rounding")
C("buffer_atomic_add.glc", "12-150", "buffer_atomic_add v1, off, s[4:7], 0 glc",
  {**sgprs(4, vsharp(0x4000, num=64)), "v1": 5, "exec": 1, "region": (0x4000, 4), "mem": (0x4000, [10])}, {"v1": 10, "mem": (0x4000, [15])})
C("buffer_atomic_cmpswap", "12-150", "buffer_atomic_cmpswap v[1:2], off, s[4:7], 0 glc",
  {**sgprs(4, vsharp(0x4000, num=64)), "v1": 7, "v2": 10, "exec": 1, "region": (0x4000, 4), "mem": (0x4000, [10])}, {"v1": 10, "mem": (0x4000, [7])})
# ---------------------------------------------------------------- DS (12.13, 3.6.1)
C("ds_write_read_b32", "12-142", ["ds_write_b32 v0, v1 offset:4", "ds_read_b32 v2, v0 offset:4"], {"m0": 0xFFFFFFFF, "lds_size": 256, "v0": "lane*4", "v1": "lane", "exec": 3}, {"v2[0]": 0, "v2[1]": 1, "lds": (4, [0, 1])})
C("ds_read.m0_limit", "3-5", "ds_read_b32 v2, v0", {"m0": 4, "lds_size": 256, "v0": 4, "v2": 9, "exec": 1, "lds": (4, [7])}, {"v2": 0})
C("ds_write.out_of_range_dropped", "3-5", "ds_write_b32 v0, v1", {"m0": 0xFFFFFFFF, "lds_size": 8, "v0": 8, "v1": 7, "exec": 1}, {"lds": (0, [0, 0])})
C("ds_write2_read2_b32", "12-142", ["ds_write2_b32 v0, v1, v2 offset0:1 offset1:3", "ds_read2_b32 v[3:4], v0 offset0:3 offset1:1"], {"m0": 0xFFFFFFFF, "lds_size": 64, "v1": 0x11, "v2": 0x33, "exec": 1}, {"v3": 0x33, "v4": 0x11, "lds": (0, [0, 0x11, 0, 0x33])})
C("ds_write2st64_b32", "12-143", "ds_write2st64_b32 v0, v1, v2 offset1:1", {"m0": 0xFFFFFFFF, "lds_size": 512, "v1": 1, "v2": 2, "exec": 1}, {"lds": (256, [2])})
C("ds_add_rtn_u32", "12-143", "ds_add_rtn_u32 v2, v0, v1", {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 3, "exec": 1, "lds": (0, [10])}, {"v2": 10, "lds": (0, [13])})
C("ds_inc_u32.wraps", "12-142", "ds_inc_u32 v0, v1", {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 10, "exec": 1, "lds": (0, [10])}, {"lds": (0, [0])})
C("ds_dec_u32", "12-142", "ds_dec_u32 v0, v1", {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 5, "exec": 1, "lds": (0, [0])}, {"lds": (0, [5])})
C("ds_cmpst_b32", "12-143", "ds_cmpst_b32 v0, v1, v2", {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 10, "v2": 20, "exec": 1, "lds": (0, [10])}, {"lds": (0, [20])})
C("ds_read_i8", "12-145", "ds_read_i8 v2, v0 offset:1", {"m0": 0xFFFFFFFF, "lds_size": 16, "exec": 1, "lds": (0, [0x8000])}, {"v2": 0xFFFFFF80})
C("ds_swizzle_b32.quad_perm", "12-145", "ds_swizzle_b32 v1, v0 offset:swizzle(QUAD_PERM,3,2,1,0)", {"exec": 0xF, "v0": "lane"}, {"v1[0]": 3, "v1[1]": 2, "v1[2]": 1, "v1[3]": 0})
C("ds_swizzle_b32.inactive_source", "12-145", "ds_swizzle_b32 v1, v0 offset:swizzle(BITMASK_PERM,\"00001\")", {"exec": 0b0001, "v0": "lane", "v1": 9}, {"v1[0]": 0})
# S35 batch 8a/8b (docs/research/s35-lds-workgroups.md). MSKOR: chapter 13 (13-36), the SI
# guide's chapter 13 and RDNA2's pseudo-code give "(DS[A] & ~D0) | D1"; table 12.7's "^ ~D0" is
# the misprint (Q-ds-mskor).
C("ds_mskor_b32", "13-36", "ds_mskor_b32 v0, v1, v2", {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 0xFF00FF00, "v2": 0x00120034, "exec": 1, "lds": (0, [0xF0F0F0F0])}, {"lds": (0, [0x00F200F4])}, "Q-ds-mskor")
C("ds_mskor_rtn_b32", "13-36", "ds_mskor_rtn_b32 v3, v0, v1, v2", {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 0xFFFF0000, "v2": 0x00050000, "exec": 1, "lds": (0, [0x12345678])}, {"v3": 0x12345678, "lds": (0, [0x00055678])}, "Q-ds-mskor")
C("ds_write_b8_b16.read_u8_u16_i16", "12-142", ["ds_write_b8 v0, v1 offset:1", "ds_write_b16 v0, v2 offset:2", "ds_read_u8 v3, v0 offset:1", "ds_read_u16 v4, v0 offset:2", "ds_read_i16 v5, v0 offset:2"],
  {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 0x1234AB, "v2": 0x5678F00D, "exec": 1, "lds": (0, [0x11111111])}, {"v3": 0xAB, "v4": 0xF00D, "v5": 0xFFFFF00D, "lds": (0, [0xF00DAB11])})
C("ds_write_read_b64", "12-146", ["ds_write_b64 v0, v[1:2] offset:8", "ds_read_b64 v[3:4], v0 offset:8"], {"m0": 0xFFFFFFFF, "lds_size": 32, "v1": 0x11112222, "v2": 0x33334444, "exec": 1}, {"v3": 0x11112222, "v4": 0x33334444, "lds": (8, [0x11112222, 0x33334444])})
C("ds_write_read_b128", "12-148", ["ds_write_b128 v0, v[1:4] offset:16", "ds_read_b96 v[5:7], v0 offset:16"], {"m0": 0xFFFFFFFF, "lds_size": 64, "v1": 1, "v2": 2, "v3": 3, "v4": 4, "exec": 1}, {"v5": 1, "v6": 2, "v7": 3, "lds": (16, [1, 2, 3, 4])})
C("ds_write2_read2st64_b64", "12-146", ["ds_write2_b64 v0, v[1:2], v[3:4] offset0:1 offset1:2", "ds_read2st64_b64 v[5:8], v0 offset1:1"], {"m0": 0xFFFFFFFF, "lds_size": 1024, "v0": 0, "v1": 0xA, "v2": 0xB, "v3": 0xC, "v4": 0xD, "exec": 1, "lds": (512, [0x77, 0x88])}, {"v5": 0, "v6": 0, "v7": 0x77, "v8": 0x88, "lds": (8, [0xA, 0xB, 0xC, 0xD])})
C("ds_write2_b32.equal_offsets_use_data0", "10-7", "ds_write2_b32 v0, v1, v2 offset0:2 offset1:2", {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 0x11, "v2": 0x22, "exec": 1}, {"lds": (8, [0x11])})
C("ds_read2_b32.equal_offsets_refused", "10-7", "ds_read2_b32 v[3:4], v0 offset0:1 offset1:1", {"m0": 0xFFFFFFFF, "lds_size": 16, "exec": 1}, {"error": "unsupported"})
C("ds_read_b32.misaligned_refused", "3-9", "ds_read_b32 v2, v0 offset:2", {"m0": 0xFFFFFFFF, "lds_size": 16, "exec": 1}, {"error": "unsupported"}, "Q-lds-unaligned")
C("ds_write_b64.dword_aligned_refused", "3-9", "ds_write_b64 v0, v[1:2] offset:4", {"m0": 0xFFFFFFFF, "lds_size": 16, "exec": 1}, {"error": "unsupported"}, "Q-lds-unaligned")
C("ds_read_b128.qword_aligned_refused", "3-9", "ds_read_b128 v[2:5], v0 offset:8", {"m0": 0xFFFFFFFF, "lds_size": 32, "exec": 1}, {"error": "unsupported"}, "Q-lds-unaligned")
C("ds_read.m0_size_field_17_bits", "3-6", "ds_read_b32 v2, v0", {"m0": 0x00020000, "lds_size": 16, "v2": 9, "exec": 1, "lds": (0, [7])}, {"v2": 0}, "Q-lds-m0-bits")
C("ds_read.m0_65536_reaches_last_dword", "3-6", "ds_read_b32 v2, v0", {"m0": 0x10000, "lds_size": 65536, "v0": 65532, "exec": 1, "lds": (65532, [7])}, {"v2": 7})
C("ds_read_b64.partly_past_limit_reads_zero", "3-5", "ds_read_b64 v[2:3], v0", {"m0": 0xFFFFFFFF, "lds_size": 12, "v0": 8, "v2": 9, "v3": 9, "exec": 1, "lds": (8, [7])}, {"v2": 0, "v3": 0}, "Q-lds-unaligned")
C("ds_wrxchg_rtn_b32", "12-143", "ds_wrxchg_rtn_b32 v2, v0, v1", {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 5, "exec": 1, "lds": (0, [9])}, {"v2": 9, "lds": (0, [5])})
C("ds_wrxchg2st64_rtn_b32", "12-143", "ds_wrxchg2st64_rtn_b32 v[3:4], v0, v1, v2 offset1:1", {"m0": 0xFFFFFFFF, "lds_size": 512, "v1": 5, "v2": 6, "exec": 1, "lds": (0, [9])}, {"v3": 9, "v4": 0, "lds": (0, [5])})
C("ds_max_rtn_i32.negative", "12-143", "ds_max_rtn_i32 v2, v0, v1", {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 0xFFFFFFFE, "exec": 1, "lds": (0, [0xFFFFFFF0])}, {"v2": 0xFFFFFFF0, "lds": (0, [0xFFFFFFFE])})
C("ds_min_u32", "12-142", "ds_min_u32 v0, v1", {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 3, "exec": 1, "lds": (0, [0xFFFFFFF0])}, {"lds": (0, [3])})
C("ds_cmpst_rtn_b32.miss", "12-143", "ds_cmpst_rtn_b32 v3, v0, v1, v2", {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 1, "v2": 2, "exec": 1, "lds": (0, [7])}, {"v3": 7, "lds": (0, [7])})
C("ds_wrap_rtn_b32", "12-143", "ds_wrap_rtn_b32 v3, v0, v1, v2", {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 10, "v2": 3, "exec": 1, "lds": (0, [4])}, {"v3": 4, "lds": (0, [7])})
# Four lanes add 1 at one address: each lane's read-modify-write completes before the next,
# so the returned old values are unique; their assignment to lanes (lane order) is the
# interpreter's choice (Q-ds-lane-order).
C("ds_add_rtn_u32.same_address_unique_returns", "12-143", "ds_add_rtn_u32 v2, v0, v1", {"m0": 0xFFFFFFFF, "lds_size": 16, "v1": 1, "exec": 0xF, "lds": (0, [100])}, {"v2[0]": 100, "v2[1]": 101, "v2[2]": 102, "v2[3]": 103, "lds": (0, [104])}, "Q-ds-lane-order")
C("ds_add_u64.unimplemented_without_lanes", "12-145", "ds_add_u64 v0, v[1:2]", {"m0": 0xFFFFFFFF, "lds_size": 16, "exec": 0}, {"error": "unimplemented"})
# ---------------------------------------------------------------- VINTRP (10.3.2)
# Attribute 0, one primitive at lds_param_offset 0: P0 = 1, P10 = 2, P20 = 4 for channel x.
C("v_interp_p1_p2", "10-4", ["v_interp_p1_f32 v2, v0, attr0.x", "v_interp_p2_f32 v2, v1, attr0.x"],
  {"m0": 0, "lds_size": 64, "lds": (0, [f(1.0), 0, 0, 0, f(2.0), 0, 0, 0, f(4.0), 0, 0, 0]), "v0": f(0.5), "v1": f(0.25), "exec": 1}, {"v2": f(3.0)}, "Q-interp-layout")
C("v_interp_mov_f32", "10-4", ["v_interp_mov_f32 v2, p0, attr0.y", "v_interp_mov_f32 v3, p20, attr0.y"],
  {"m0": 0, "lds_size": 64, "lds": (0, [0, f(5.0), 0, 0, 0, 0, 0, 0, 0, f(6.0), 0, 0]), "exec": 1}, {"v2": f(5.0), "v3": f(6.0)}, "Q-interp-layout")
# ---------------------------------------------------------------- LDS direct (10.3.1)
C("lds_direct.signed_byte", "10-3", "v_mov_b32_e32 v1, src_lds_direct", {"m0": 4 << 16 | 4, "lds_size": 16, "lds": (4, [0x80]), "exec": 1}, {"v1": 0xFFFFFF80})
# ---------------------------------------------------------------- not implemented: named errors
C("v_add_f64.unimplemented", "12-133", "v_add_f64 v[0:1], v[2:3], v[4:5]", {}, {"error": "unimplemented"})
C("flat_load_dword.unimplemented", "9-1", "flat_load_dword v0, v[2:3]", {}, {"error": "unimplemented"})


def assemble(lines, tmp):
    src = os.path.join(tmp, "c.s")
    obj = os.path.join(tmp, "c.o")
    binf = os.path.join(tmp, "c.bin")
    open(src, "w").write("\n".join(lines + ["s_endpgm"]) + "\n")
    subprocess.run([LLVM_MC, "-triple=amdgcn", "-mcpu=gfx701", "-filetype=obj", src, "-o", obj], check=True)
    objcopy = os.path.join(os.path.dirname(LLVM_MC), "llvm-objcopy")
    subprocess.run([objcopy, "-O", "binary", "--only-section=.text", obj, binf], check=True)
    b = open(binf, "rb").read()
    return [int.from_bytes(b[i:i + 4], "little") for i in range(0, len(b), 4)]


def val(v):
    if isinstance(v, str):
        return v
    return f"{v:#x}"


def lines_of(kind, d):
    out = []
    for k, v in d.items():
        if k in ("region", "mem", "lds"):
            base, x = v
            if k == "region":
                out.append(f"{kind} region {base:#x} {x}")
            else:
                out.append(f"{kind} {k} {base:#x} " + " ".join(f"{w:#x}" for w in x))
        elif k == "lds_size":
            out.append(f"{kind} lds_size {v}")
        elif k == "error":
            out.append(f"{kind} error {v}")
        else:
            out.append(f"{kind} {k} {val(v)}")
    return out


def main():
    names = [c[0] for c in CASES]
    assert len(names) == len(set(names)), "duplicate case names"
    out = ["# generated by graphics/gcn/oracle/interp_cases.py (assembled by llvm-mc -mcpu=gfx701)",
           "# see the generator's docstring for the format"]
    with tempfile.TemporaryDirectory() as tmp:
        for name, ref, asm, init, expect, open_ in CASES:
            code = assemble(asm, tmp)
            out.append(f"case {name}")
            out.append(f"ref {ref}" + (f" open {open_}" if open_ else ""))
            out += [f"asm {a}" for a in asm]
            out.append("code " + " ".join(f"{w:08x}" for w in code))
            out += lines_of("init", init)
            out += lines_of("expect", expect)
            out.append("end")
    open(os.path.join(CRATE, "tests/data/interp_cases.txt"), "w").write("\n".join(out) + "\n")
    print(len(CASES), "cases")


if __name__ == "__main__":
    main()
