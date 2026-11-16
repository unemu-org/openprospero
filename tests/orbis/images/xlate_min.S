/* S32 XI v2: our own stackless, integer-only oracle. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    lea msg(%rip), %rsi
    SC 4, $1, %rsi, $len
    mov $1, %r12d
    jc 9f
    cmp $len, %rax
    jne 9f
    lea msg(%rip), %rsi
    SC 4, $-1, %rsi, $len
    mov $2, %r12d
    jnc 9f
    cmp $9, %rax
    jne 9f
    xor %r12d, %r12d
9:  EXIT %r12
.size _start,.-_start

.section .rodata
msg: .ascii "xlate_min: write ok\n"
.set len, . - msg
