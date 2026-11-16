/* S32 XI v2: our own stackless, integer-only oracle. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    xor %r12d, %r12d
    SC 477, $0x70000000, $0x4000, $3, $0x1012, $-1
    setc %r12b
    movabs $0x7e0000000000, %rdi
    SC 477, %rdi, $0x4000, $3, $0x1012, $-1
    jnc 1f
    or $2, %r12d
1:  SC 74, $0x70000000, $0x4000, $3
    jnc 2f
    or $8, %r12d
2:  SC 75, $0x70000000, $0x4000, $0
    jnc 3f
    or $16, %r12d
3:  SC 73, $0x70000000, $0x4000
    jnc 4f
    or $4, %r12d
4:  movabs $0x7e0000010000, %rdi
    SC 477, %rdi, $0x4000, $3, $0x1002, $-1
    mov %rax, result(%rip)
    lea result(%rip), %rsi
    SC 4, $1, %rsi, $8
    EXIT %r12
.size _start,.-_start

.data
result: .quad 0
