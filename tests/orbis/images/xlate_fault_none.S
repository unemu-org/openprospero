/* S32 XI v2: our own stackless, integer-only oracle. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    SC 477, $0, $0x4000, $0, $0x1002, $-1
    mov (%rax), %rax
    EXIT $97
.size _start,.-_start

.section .rodata
readonly: .quad 0
.data
noexec: .byte 0x0f, 0x0b
