/* S32 M2t-1: our own entry-stack oracle; intentionally uses the real stack. */
#include "xlate_common.inc"
.text
.globl _start
.type _start,@function
_start:
    mov %rsp, %rax
    and $15, %eax
    mov %rax, alignment(%rip)
    mov (%rdi), %rax
    mov %rax, argc(%rip)
    mov 8(%rdi), %r12
    lea 16(%rdi,%rax,8), %r13  /* First envp, after argv's NULL. */
1:  cmpq $0, (%r13)
    lea 8(%r13), %r13
    jne 1b
    mov %r13, %r14
2:  cmpq $0, (%r14)
    lea 16(%r14), %r14
    jne 2b
    sub %r13, %r14            /* Include the complete AT_NULL pair. */
    xor %r15d, %r15d
3:  inc %r15
    cmpb $0, -1(%r12,%r15)
    jne 3b
    lea argc(%rip), %rsi
    SC 4, $1, %rsi, $8
    SC 4, $1, %r12, %r15
    SC 4, $1, %r13, %r14
    lea alignment(%rip), %rsi
    SC 4, $1, %rsi, $8
    mov %rsp, %r12
    movabs $0x123456789abcdef0, %rax
    push %rax
    xor %eax, %eax            /* Omitting both PUSH and POP must fail. */
    pop %rax
    mov %rax, results(%rip)
    call stack_call
    mov %rax, results+8(%rip)
    xor %eax, %eax
    cmp %rsp, %r12
    sete %al
    mov %rax, results+16(%rip)
    lea results(%rip), %rsi
    SC 4, $1, %rsi, $24
    EXIT $0
stack_call:
    mov $0x4f50, %eax
    ret
.size _start,.-_start
.data
argc: .quad 0
alignment: .quad 0
results: .zero 24
