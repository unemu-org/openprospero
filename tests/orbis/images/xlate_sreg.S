/* S32 M2t-1: our own stackless selector reads; expects A's selector seeding. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    mov %cs, records(%rip)
    mov %ss, records+2(%rip)
    mov %ds, records+4(%rip)
    mov %es, records+6(%rip)
    mov %fs, records+8(%rip)
    mov %gs, records+10(%rip)
    lea records(%rip), %rsi
    SC 4, $1, %rsi, $12
    EXIT $0
.size _start,.-_start
.data
records: .zero 12
