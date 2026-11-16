/* S32 XI v2: our own stackless, integer-only oracle. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    lea noexec(%rip), %rax
    jmp *%rax
    EXIT $97
.size _start,.-_start

.section .rodata
readonly: .quad 0
.data
noexec: .byte 0x0f, 0x0b
