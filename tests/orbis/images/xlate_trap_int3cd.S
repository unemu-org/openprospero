/* S32 XI v2: our own stackless, integer-only oracle. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    lea msg(%rip), %rsi
    SC 4, $1, %rsi, $18
trap_site:
    .byte 0xcd, 3
    EXIT $97
.size _start,.-_start

.section .rodata
msg: .ascii "xlate_trap_int3cd\n"
