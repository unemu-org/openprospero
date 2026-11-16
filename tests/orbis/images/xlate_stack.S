/* S32 XI v2: intentional stack canary, exempt only from the stackless lint. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    push %rax
    pop %rax
    call 1f
    EXIT $0
1:  ret
.size _start,.-_start
