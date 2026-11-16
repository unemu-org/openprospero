/* SPDX-License-Identifier: BSD-2-Clause
 * Own stackless MXCSR witness. Output is nine little-endian u32 words:
 * entry MXCSR; gradual RC-up result, DAZ-off result, FTZ-off result, MXCSR;
 * flush RC-up result, DAZ-on result, FTZ-on result, MXCSR.
 * All six sticky bits are deliberately pre-set: b874ce2 preserves written
 * flags but does not generate arithmetic flags. This checks preservation and
 * numerical controls, not fresh exception reporting (XI.md N1).
 */
#include "xlate_common.inc"
.macro PROBE mode, offset
    ldmxcsr \mode(%rip)
    movss one(%rip), %xmm0
    addss half_ulp(%rip), %xmm0  /* RC-up: 1 + 2^-24 -> 0x3f800001. */
    movss %xmm0, records+\offset(%rip)
    movss tiny(%rip), %xmm0
    mulss scale(%rip), %xmm0     /* DAZ: min-subnormal * 2^23. */
    movss %xmm0, records+\offset+4(%rip)
    movss min_normal(%rip), %xmm0
    mulss half(%rip), %xmm0      /* FTZ: min-normal * 0.5. */
    movss %xmm0, records+\offset+8(%rip)
    stmxcsr records+\offset+12(%rip)
.endm
.text
.globl _start
.type _start,@function
_start:
    stmxcsr records(%rip)
    lea records(%rip), %rsi
    SC 4, $1, %rsi, $4
    PROBE gradual, 4
    PROBE flush, 20
    lea records+4(%rip), %rsi
    SC 4, $1, %rsi, $32
    EXIT $0
.size _start,.-_start
.data
records: .zero 36
mxcsr_results = records+4
gradual: .long 0x5fbf             /* RC=up, FTZ=DAZ=0, masks=flags=all. */
flush: .long 0xdfff               /* RC=up, FTZ=DAZ=1, masks=flags=all. */
one: .long 0x3f800000
half_ulp: .long 0x33800000
tiny: .long 1
scale: .long 0x4b000000
min_normal: .long 0x00800000
half: .long 0x3f000000
