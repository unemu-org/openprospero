/* S32 XI v2: our own stackless, integer-only #SS oracle. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    lea msg(%rip), %rsi
    SC 4, $1, %rsi, $len
    movabs $0x800000000000, %rbp
trap_site:
    mov (%rbp), %rax
    EXIT $97
.size _start,.-_start

.section .rodata
msg: .ascii "xlate_trap_ss\n"
.set len, . - msg
