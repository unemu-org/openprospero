/* S32 M2t-1: our own stackless CPU snapshot; expects A's host pass-through.
 * Only leaf 1 EBX[31:24] is masked: the APIC ID varies with scheduling. */
#include "xlate_common.inc"
.macro LEAF leaf, subleaf, offset, mask=0
    mov $\leaf, %eax
    mov $\subleaf, %ecx
    cpuid
    .if \mask
    and $0x00ffffff, %ebx
    .endif
    mov %eax, records+\offset(%rip)
    mov %ebx, records+\offset+4(%rip)
    mov %ecx, records+\offset+8(%rip)
    mov %edx, records+\offset+12(%rip)
.endm
.text
.globl _start
.type _start,@function
_start:
    LEAF 0, 0, 0
    LEAF 1, 0, 16, 1
    LEAF 7, 0, 32
    LEAF 0xd, 0, 48
    LEAF 0xd, 1, 64
    LEAF 0x80000000, 0, 80
    LEAF 0x80000001, 0, 96
    LEAF 0x80000008, 0, 112
    xor %ecx, %ecx
    xgetbv
    mov %eax, records+128(%rip)
    mov %edx, records+132(%rip)
    lea records(%rip), %rsi
    SC 4, $1, %rsi, $136
    EXIT $0
.size _start,.-_start
.data
records: .zero 136
