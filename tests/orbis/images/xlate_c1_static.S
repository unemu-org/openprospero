/* SPDX-License-Identifier: BSD-2-Clause -- our static C1 entry only. */
#include "xlate_common.inc"
#include "xlate_c1_protocol.h"
.text
.globl _start
.type _start,@function
_start:
    and $-16, %rsp
    /* c1run seeds rdi with the approved thread ID for contention only. */
    call xlate_c1_run
    mov %eax, %edi
    mov $1, %eax
    syscall
    hlt
.size _start,.-_start

#if C1_WORKLOAD == C1_CONTENTION
/* Own runner-only rendezvous. No host syscall is forwarded. */
.text
.globl xlate_c1_barrier
.hidden xlate_c1_barrier
xlate_c1_barrier:
    mov $C1_MAGIC, %edi
    mov $4, %esi
    mov $C1_WORKLOAD, %edx
    mov $C1_ITERATIONS, %r10d
    mov $C1_WARMUP, %r8d
    mov %r12, %r9
    shl $32, %r9
    or $2, %r9
    mov $39, %eax
    syscall
    ret
#endif
