/* S32 XI v2: our own stackless, integer-only oracle. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    SNAP records
    mov $0x3333, %ebx
    mov $0x5555, %ebp
    mov $0x1111, %ecx
    mov $0x8888, %r8d
    mov $0x9999, %r9d
    mov $0xaaaa, %r10d
    mov $0xbbbb, %r11d
    mov $0xcccc, %r12d
    mov $0xdddd, %r13d
    mov $0xeeee, %r14d
    mov $0xffff, %r15d
    mov $0x7fffffff, %eax
    add $1, %eax
    stc
    std
    mov $1, %edi
    lea msg(%rip), %rsi
    mov $20, %edx
    mov $4, %eax
    syscall
    SNAP records+1*144
    mov $-1, %rdi
    lea msg(%rip), %rsi
    mov $20, %edx
    mov $4, %eax
    syscall
    SNAP records+2*144
    xor %edi, %edi
    xor %esi, %esi
    xor %edx, %edx
    mov $331, %eax
    syscall
    SNAP records+3*144

    mov $635, %eax
    syscall
    SNAP records+4*144
    mov $0x80, %edi
    lea fsbases(%rip), %rsi
    mov $0, %edx
    mov $165, %eax
    syscall
    SNAP records+5*144
    mov $0x81, %edi
    lea tls_ptr(%rip), %rsi
    mov $165, %eax
    syscall
    SNAP records+6*144
    mov %fs:0, %rax
    mov %fs:8, %rbx
    SNAP records+7*144
    mov $0x80, %edi
    lea fsbases+8(%rip), %rsi
    mov $165, %eax
    syscall
    SNAP records+8*144
    SC 477, $0, $0x4000, $3, $0x1002, $-1, $0
    mov %rax, mapped(%rip)
    SNAP records+9*144
    SC 73, mapped(%rip), $0x4000
    SNAP records+10*144
    cld
    lea records(%rip), %rsi
    SC 4, $1, %rsi, $1600
    EXIT $0
.size _start,.-_start

.section .rodata
msg: .ascii "xlate_regs: call ok\n"
.data
mapped: .quad 0
tls_ptr: .quad tls
tls: .quad 0x123456789abcdef0, 0x76543210fedcba98
records: .zero 11*144
/* Both pointer results are emitted after the records. Sentinels expose a
 * successful no-op GET_FSBASE, including the initially zero base. */
fsbases: .quad -1, -1
