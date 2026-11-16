/* SPDX-License-Identifier: BSD-2-Clause
 * Entirely authored C1 work. Compile exactly one leaf payload per ELF.
 * No libc, allocation, clock, CPUID, rdtsc or syscall in xlate_c1_payload.
 */
#include "xlate_c1_protocol.h"
#if C1_ITERATIONS < 1 || C1_ITERATIONS > 2147483647
#error C1_ITERATIONS must fit a positive signed 32-bit loop counter
#endif
#if C1_WARMUP != 0 && C1_WARMUP != 1
#error C1_WARMUP must be 0 or 1
#endif

.macro MARK sequence
    mov $C1_MAGIC, %edi
    mov $\sequence, %esi
    mov $C1_WORKLOAD, %edx
    mov $C1_ITERATIONS, %r10d
    mov $C1_WARMUP, %r8d
    mov $C1_VERSION, %r9d
    mov $39, %eax
    syscall
.endm

#if C1_WORKLOAD == C1_CONTENTION
.macro TMARK sequence
    mov $C1_MAGIC, %edi
    mov $\sequence, %esi
    mov $C1_WORKLOAD, %edx
    mov $C1_ITERATIONS, %r10d
    mov $C1_WARMUP, %r8d
    mov %r12, %r9
    shl $32, %r9
    or $2, %r9
    mov $39, %eax
    syscall
.endm
.macro TCALL
    test %r12, %r12
    jnz 8f
    call xlate_c1_payload
    jmp 9f
8:  call xlate_c1_payload_second
9:
.endm
.text
.globl xlate_c1_run
.hidden xlate_c1_run
.type xlate_c1_run,@function
xlate_c1_run:
    push %r12
    push %r13
    sub $88, %rsp
    mov %rdi, %r12
    mov %rsp, %r13
    /* Each thread owns its record on its separate guest stack. */
    movq $C1_MAGIC, 0(%r13)
    movq $2, 8(%r13)
    movq $C1_WORKLOAD, 16(%r13)
    movq $C1_ITERATIONS, 24(%r13)
    movq $C1_WARMUP, 32(%r13)
    movabs $C1_EXPECTED, %rax
    mov %rax, 48(%r13)
    movq $0, 56(%r13)
    movabs $C1_WORK_ITEMS, %rax
    mov %rax, 64(%r13)
    mov %r12, 72(%r13)
    TMARK 1
#if C1_WARMUP
    TCALL
#endif
    call xlate_c1_barrier
    test %eax, %eax
    jnz 7f
    TMARK 2
    TCALL
    mov %rax, 40(%r13)
    TMARK 3
    xor %eax, %eax
    mov 48(%r13), %rdx
    cmp %rdx, 40(%r13)
    setne %al
    mov %rax, 56(%r13)
    mov $1, %edi
    mov %r13, %rsi
    mov $80, %edx
    mov $4, %eax
    syscall
    jc 7f
    cmp $80, %rax
    jne 7f
    mov 56(%r13), %eax
    jmp 6f
7:  mov $2, %eax
6:  add $88, %rsp
    pop %r13
    pop %r12
    ret
.size xlate_c1_run,.-xlate_c1_run

/* Distinct guest PCs and leaf bodies. No shared code in either cold chain. */
.macro COLD_CHAIN name
.globl \name
.hidden \name
.type \name,@function
\name:
    mov $C1_INTEGER_SEED, %eax
    mov $C1_ITERATIONS, %ecx
1:
    .rept C1_LARGE_BLOCKS
    add $1, %rax
    jmp 2f
    .p2align 4
2:
    .endr
    dec %ecx
    jnz 1b
    ret
.size \name,.-\name
.endm
COLD_CHAIN xlate_c1_payload
COLD_CHAIN xlate_c1_payload_second
#else
.text
.globl xlate_c1_run
.hidden xlate_c1_run
.type xlate_c1_run,@function
xlate_c1_run:
    /* SysV entry rsp=8 mod 16; align for the leaf call. */
    sub $8, %rsp
    MARK 1
#if C1_WARMUP
    call xlate_c1_payload
#endif
    MARK 2
    call xlate_c1_payload
    /* Save before END overwrites caller-saved syscall registers. */
    mov %rax, c1_record+40(%rip)
    MARK 3
    movabs $C1_EXPECTED, %rdx
    xor %eax, %eax
    cmp %rdx, c1_record+40(%rip)
    setne %al
    mov %rax, c1_record+56(%rip)
    mov $1, %edi
    lea c1_record(%rip), %rsi
    mov $80, %edx
    mov $4, %eax
    syscall
    /* A failed/short record write is a failed run. No retry syscalls. */
    jc .Lwrite_failed
    cmp $80, %rax
    jne .Lwrite_failed
    mov c1_record+56(%rip), %eax
    add $8, %rsp
    ret
.Lwrite_failed:
    mov $2, %eax
    add $8, %rsp
    ret
.size xlate_c1_run,.-xlate_c1_run

.globl xlate_c1_payload
.hidden xlate_c1_payload
.type xlate_c1_payload,@function
xlate_c1_payload:
#if C1_WORKLOAD == C1_INTEGER
    mov $C1_INTEGER_SEED, %eax
    mov $C1_ITERATIONS, %ecx
.Lint:
    add $3, %rax
    test $1, %al
    jz .Lint_even
    add $2, %rax
.Lint_even:
    dec %ecx
    jnz .Lint
#elif C1_WORKLOAD == C1_MEMORY
    /* Reseed on every invocation: warmup cannot change retained work. */
    lea c1_array(%rip), %rdi
    xor %eax, %eax
    mov $C1_ARRAY_WORDS, %ecx
.Lseed:
    mov %rax, (%rdi,%rax,8)
    inc %eax
    dec %ecx
    jnz .Lseed
    xor %eax, %eax
    xor %r8d, %r8d
    mov $C1_ITERATIONS, %ecx
.Lmemory:
    mov (%rdi,%r8,8), %rdx
    add $3, %rdx
    mov %rdx, (%rdi,%r8,8)
    add %rdx, %rax
    inc %r8d
    and $255, %r8d
    dec %ecx
    jnz .Lmemory
#elif C1_WORKLOAD == C1_SSE2
    /* Distinct lane increments make swaps observable even at even N.
     * Fold both lanes into an integer sum EVERY iteration: no final-state
     * cancellation, and no binary64 accumulator exceeding exact range. */
    movapd c1_fp_seed(%rip), %xmm0
    movapd c1_fp_step(%rip), %xmm1
    xor %r8d, %r8d
    mov $C1_ITERATIONS, %ecx
.Lsse2:
    addpd %xmm1, %xmm0
    shufpd $1, %xmm0, %xmm0
    cvttsd2si %xmm0, %rax
    movapd %xmm0, %xmm2
    unpckhpd %xmm2, %xmm2
    cvttsd2si %xmm2, %rdx
    imul $3, %rdx, %rdx
    add %rdx, %rax
    add %rax, %r8
    dec %ecx
    jnz .Lsse2
    mov %r8, %rax
#elif C1_WORKLOAD == C1_CHAIN_TINY || C1_WORKLOAD == C1_CHAIN_LARGE
    mov $C1_INTEGER_SEED, %eax
    mov $C1_ITERATIONS, %ecx
.Lchain:
#if C1_WORKLOAD == C1_CHAIN_TINY
    .rept C1_TINY_BLOCKS
#else
    .rept C1_LARGE_BLOCKS
#endif
    add $1, %rax
    jmp 1f
    .p2align 4
1:
    .endr
    dec %ecx
    jnz .Lchain
#elif C1_WORKLOAD == C1_EMPTY
    mov $C1_INTEGER_SEED, %eax
#else
#error Unknown C1_WORKLOAD
#endif
    ret
.size xlate_c1_payload,.-xlate_c1_payload

.section .rodata
.balign 16
c1_fp_seed: .double 1.0, 2.0
c1_fp_step: .double 1.0, 2.0
.data
.balign 16
c1_record:
    .quad C1_MAGIC, C1_VERSION, C1_WORKLOAD, C1_ITERATIONS, C1_WARMUP
    .quad 0, C1_EXPECTED, 0, C1_WORK_ITEMS, 0
#if C1_WORKLOAD == C1_MEMORY
.balign 16
c1_array: .zero 8*C1_ARRAY_WORDS
#endif
.section .note.GNU-stack,"",@progbits

#endif
