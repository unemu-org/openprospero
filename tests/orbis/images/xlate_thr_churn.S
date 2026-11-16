/* SPDX-License-Identifier: BSD-2-Clause
 * ASSUMED flat-RSS threshold: <1 MiB after warmup. Sleep at 100/1000/2000
 * lets the harness sample the same process without guest-side diagnostics.
 */
.include "xlate_common.inc"
.global _start
_start:
    mov $2000, %r12d
again:
    movq $0, state(%rip)
    SC 455, $param, $104
    jc fail
    SC 454, $state, $2
    jc fail
    cmpq $1, state(%rip)
    jne fail
    dec %r12d
    cmp $1900, %r12d
    je sample
    cmp $1000, %r12d
    je sample
    test %r12d, %r12d
    jnz again
sample:
    SC 4, $1, $mark, $4
    jc fail
    SC 240, $delay
    jc fail
    test %r12d, %r12d
    jnz again
    EXIT $0
child:
    SC 431, $state
    EXIT $2
fail:
    EXIT $1
.data
.balign 8
mark: .ascii "RSS\n"
.balign 8
state: .quad 0
tid: .quad 0
delay: .quad 1, 0
param:
    .quad child, 0, stack, 16384, 0, 0, tid, tid
    .long 0, 0
    .quad 0, 0, 0, 0
.bss
.balign 16
stack: .zero 16384
