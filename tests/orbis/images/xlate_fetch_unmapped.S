/* Own U3 oracle: execute once, unmap, then branch to the same cached page. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    SC 477, $0x10000000, $0x4000, $7, $0x1012, $-1, $0
    jc failed
    cmp $0x10000000, %rax
    jne failed
    movb $0xc3, (%rax)       /* Own RET instruction, executed before unmapping. */
    call *%rax
    SC 73, $0x10000000, $0x4000
    jc failed
    mov $0x10000000, %eax
    jmp *%rax
failed:
    EXIT $97
.size _start,.-_start
