/* S32 XI v2: our own stackless, integer-only oracle. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    lea action(%rip), %rsi
    SC 416, $31, %rsi
    lea tid(%rip), %rdi
    SC 432, %rdi
    SC 433, tid(%rip), $31
    EXIT $98
handler:
    lea caught(%rip), %rsi
    SC 4, $1, %rsi, $6
    EXIT $0
.size _start,.-_start

.section .rodata
caught: .ascii "caught"
.data
action: .quad handler
    .long 0x40
    .zero 20
tid: .quad 0
