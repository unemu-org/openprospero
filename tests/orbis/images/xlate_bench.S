/* S32 XI v2: our own stackless, integer-only oracle. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    mov $100000, %r12d
1:  SC 20
    dec %r12d
    jnz 1b
    .rept 1000
    jmp 2f
    .p2align 4
2:
    .endr
    EXIT $0
.size _start,.-_start
