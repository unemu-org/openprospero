/* S32 XI v2: our own stackless, integer-only oracle. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    movabs $0xffff800000000000, %rax
    mov (%rax), %rax
    EXIT $97
.size _start,.-_start

.section .rodata
readonly: .quad 0
.data
noexec: .byte 0x0f, 0x0b
