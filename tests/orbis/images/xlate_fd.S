/* S32 XI v2: our own stackless, integer-only oracle. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    SC 92, $0, $0, $0
    SC 6, %rax
    xor %r12d, %r12d
1:  SC 92, %r12, $1
    inc %r12d
    cmp $64, %r12d
    jne 1b
    EXIT $0
.size _start,.-_start
