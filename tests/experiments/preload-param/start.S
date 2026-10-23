/* SPDX-License-Identifier: BSD-2-Clause */
.text
.p2align 4
.globl _start
.type _start,@function
_start:
    xor %ebp,%ebp
    and $-16,%rsp
    call main
    ud2
.size _start,.-_start
.section .note.GNU-stack,"",@progbits
