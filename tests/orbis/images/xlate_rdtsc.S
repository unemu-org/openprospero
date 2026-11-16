/* S32: our own stackless CPU-source oracle; expects A's CpuSource.
 * Emit predicates only, never counters, deltas, random values or TSC_AUX.
 * M2t-3: eight words (64 bytes). The first four retain M2t-1's schema;
 * appended: RDTSC progress, RDTSCP adjacent non-decrease, RDTSCP progress,
 * ordered RDTSCP -> RDTSC non-decrease. Each appended predicate must be 1. */
#include "xlate_common.inc"
/* FreeBSD sys/dev/random/ivy.c: RETRY_COUNT=10, stop at the first CF=1.
 * Emit only success within the bound, never an attempt count or value.
 * Ten consecutive failures are a hardware fault: exit 71 without output. */
.macro RANDOM_SUCCESS offset
    mov $10, %ecx
.Lrandom_retry\@:
    rdrand %rax
    jc .Lrandom_success\@
    dec %ecx
    jnz .Lrandom_retry\@
    jmp random_exhausted
.Lrandom_success\@:
    movq $1, records+\offset(%rip)
.endm
.text
.globl _start
.type _start,@function
_start:
    rdtsc
    shl $32, %rdx
    or %rdx, %rax
    mov %rax, %r12
    rdtsc
    shl $32, %rdx
    or %rdx, %rax
    mov %rax, %r13
    cmp %r12, %r13
    setae %al                /* Back-to-back ticks may be equal on TCG. */
    movzbq %al, %rax
    mov %rax, records(%rip)
    mov $0x100000, %ecx
1:  dec %ecx
    jnz 1b
    rdtscp
    shl $32, %rdx
    or %rdx, %rax
    mov %rax, %r14
    cmp %r13, %rax
    seta %al                 /* Strict only across the long spin. */
    movzbq %al, %rax
    mov %rax, records+8(%rip)
    rdtscp
    shl $32, %rdx
    or %rdx, %rax
    mov %rax, %r15
    cmp %r14, %rax
    setae %al
    movzbq %al, %rax
    mov %rax, records+40(%rip) /* Adjacent RDTSCP may also be equal. */
    mov $0x100000, %ecx
2:  dec %ecx
    jnz 2b
    rdtsc
    shl $32, %rdx
    or %rdx, %rax
    mov %rax, %r14
    cmp %r13, %rax
    seta %al
    movzbq %al, %rax
    mov %rax, records+32(%rip) /* Reject a constant RDTSC source alone. */
    cmp %r15, %r14
    setae %al
    movzbq %al, %rax
    mov %rax, records+56(%rip) /* Ordered RDTSCP -> RDTSC. */
    mov $0x100000, %ecx
3:  dec %ecx
    jnz 3b
    rdtscp
    shl $32, %rdx
    or %rdx, %rax
    cmp %r15, %rax
    seta %al
    movzbq %al, %rax
    mov %rax, records+48(%rip) /* Reject a constant RDTSCP source alone. */
    mov $1, %eax
    xor %ecx, %ecx
    cpuid
    test $0x40000000, %ecx
    jz no_random
    RANDOM_SUCCESS 16
    RANDOM_SUCCESS 24
    jmp emit
no_random:
    movq $2, records+16(%rip)
emit:
    lea records(%rip), %rsi
    SC 4, $1, %rsi, $64
    EXIT $0
random_exhausted:
    EXIT $71                /* xlate_trace.RDRAND_EXHAUSTED */
.size _start,.-_start
.data
records: .zero 64
