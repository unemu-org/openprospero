/* SPDX-License-Identifier: BSD-2-Clause
 * Main exits as a guest first. Child observes the completion word, then is
 * the last guest even if the creator's internal host thread has not exited.
 * ASSUMED: a 50 ms pause after the completion wake permits native exit to
 * finish before the child's 431. Two native calibrations must confirm it.
 */
.include "xlate_common.inc"
.global _start
_start:
    SC 455, $param, $104
    jc fail
    SC 431, $state
    EXIT $2
child:
    SC 454, $state, $2
    jc fail
    cmpq $1, state(%rip)
    jne fail
    SC 240, $delay
    jc fail
    SC 431, $child_state
    jc fail
    test %rax, %rax
    jnz fail
    EXIT $0
fail:
    EXIT $1
.data
.balign 8
delay: .quad 0, 50000000
state: .quad 0
child_state: .quad 0
tid: .quad 0
param:
    .quad child, 0, stack, 16384, 0, 0, tid, tid
    .long 0, 0
    .quad 0, 0, 0, 0
.bss
.balign 16
stack: .zero 16384
