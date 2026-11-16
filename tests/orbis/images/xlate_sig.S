/* S32 XI v2: our own stackless, integer-only oracle. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    mov $1, %r12d
    lea actions(%rip), %r13
1:  SC 416, %r12, $0, %r13
    add $32, %r13
    inc %r12d
    cmp $129, %r12d
    jne 1b
    lea oldmask(%rip), %rdx
    SC 340, $1, $0, %rdx
    lea oldstack(%rip), %rsi
    SC 53, $0, %rsi
    lea ignore(%rip), %rsi
    SC 416, $30, %rsi
    lea action(%rip), %rsi
    SC 416, $31, %rsi
    lea queried(%rip), %rdx
    SC 416, $30, $0, %rdx
    lea queried+32(%rip), %rdx
    SC 416, $31, $0, %rdx
    lea mask(%rip), %rsi
    SC 340, $1, %rsi
    lea blocked(%rip), %rdx
    SC 340, $1, $0, %rdx
    lea actions(%rip), %rsi
    SC 4, $1, %rsi, $4216
    EXIT $0
handler:
    EXIT $99
.size _start,.-_start

.data
ignore: .quad 1
    .long 0
    .zero 20
action: .quad handler
    .long 0x40, 0x20000000, 0, 0, 0, 0
mask: .long 0x20000000, 0, 0, 0
actions: .zero 128*32
oldmask: .zero 16
oldstack: .zero 24
queried: .zero 64
blocked: .zero 16
