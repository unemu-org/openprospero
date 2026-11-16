/* SPDX-License-Identifier: BSD-2-Clause
 * READ: FreeBSD vm_machdep.c:212,653-668; slice-2 section 7.
 * Eight raw guest threads. No guest stack use; native upcall writes sentinel.
 */
.include "xlate_common.inc"
.global _start
_start:
    cld
    mov $0x3333, %ebx
    mov $0x5555, %ebp
    mov $0xcccc, %r12d
    mov $0xdddd, %r13d
    mov $0xeeee, %r14d
    mov $0xffff, %r15d
    xor %eax, %eax
    SC 455, $param0, $104
    jc fail
    mov $0x3333, %ebx
    mov $0x5555, %ebp
    mov $0xcccc, %r12d
    mov $0xdddd, %r13d
    mov $0xeeee, %r14d
    mov $0xffff, %r15d
    xor %eax, %eax
    SC 455, $param1, $104
    jc fail
    mov $0x3333, %ebx
    mov $0x5555, %ebp
    mov $0xcccc, %r12d
    mov $0xdddd, %r13d
    mov $0xeeee, %r14d
    mov $0xffff, %r15d
    xor %eax, %eax
    SC 455, $param2, $104
    jc fail
    mov $0x3333, %ebx
    mov $0x5555, %ebp
    mov $0xcccc, %r12d
    mov $0xdddd, %r13d
    mov $0xeeee, %r14d
    mov $0xffff, %r15d
    xor %eax, %eax
    SC 455, $param3, $104
    jc fail
    mov $0x3333, %ebx
    mov $0x5555, %ebp
    mov $0xcccc, %r12d
    mov $0xdddd, %r13d
    mov $0xeeee, %r14d
    mov $0xffff, %r15d
    xor %eax, %eax
    SC 455, $param4, $104
    jc fail
    mov $0x3333, %ebx
    mov $0x5555, %ebp
    mov $0xcccc, %r12d
    mov $0xdddd, %r13d
    mov $0xeeee, %r14d
    mov $0xffff, %r15d
    xor %eax, %eax
    SC 455, $param5, $104
    jc fail
    mov $0x3333, %ebx
    mov $0x5555, %ebp
    mov $0xcccc, %r12d
    mov $0xdddd, %r13d
    mov $0xeeee, %r14d
    mov $0xffff, %r15d
    xor %eax, %eax
    SC 455, $param6, $104
    jc fail
    mov $0x3333, %ebx
    mov $0x5555, %ebp
    mov $0xcccc, %r12d
    mov $0xdddd, %r13d
    mov $0xeeee, %r14d
    mov $0xffff, %r15d
    xor %eax, %eax
    SC 455, $param7, $104
    jc fail
    /* Keep all eight guest records live before releasing the children. */
    movq $1, release(%rip)
    SC 454, $state0, $2
    jc fail
    cmpq $1, state0(%rip)
    jne fail
    SC 454, $state1, $2
    jc fail
    cmpq $1, state1(%rip)
    jne fail
    SC 454, $state2, $2
    jc fail
    cmpq $1, state2(%rip)
    jne fail
    SC 454, $state3, $2
    jc fail
    cmpq $1, state3(%rip)
    jne fail
    SC 454, $state4, $2
    jc fail
    cmpq $1, state4(%rip)
    jne fail
    SC 454, $state5, $2
    jc fail
    cmpq $1, state5(%rip)
    jne fail
    SC 454, $state6, $2
    jc fail
    cmpq $1, state6(%rip)
    jne fail
    SC 454, $state7, $2
    jc fail
    cmpq $1, state7(%rip)
    jne fail
    SC 4, $1, $records, $1344
    jc fail
    EXIT $0
fail:
    EXIT $1
child0:
    SNAP records+0
    mov %fs:0, %rax
    mov %rax, records+144(%rip)
    mov %rsp, %rax
    mov (%rax), %rax
    mov %rax, records+152(%rip)
wait_release0:
    cmpq $1, release(%rip)
    jne wait_release0
    SC 431, $state0
    EXIT $2
child1:
    SNAP records+160
    mov %fs:0, %rax
    mov %rax, records+304(%rip)
    mov %rsp, %rax
    mov (%rax), %rax
    mov %rax, records+312(%rip)
wait_release1:
    cmpq $1, release(%rip)
    jne wait_release1
    SC 431, $state1
    EXIT $2
child2:
    SNAP records+320
    mov %fs:0, %rax
    mov %rax, records+464(%rip)
    mov %rsp, %rax
    mov (%rax), %rax
    mov %rax, records+472(%rip)
wait_release2:
    cmpq $1, release(%rip)
    jne wait_release2
    SC 431, $state2
    EXIT $2
child3:
    SNAP records+480
    mov %fs:0, %rax
    mov %rax, records+624(%rip)
    mov %rsp, %rax
    mov (%rax), %rax
    mov %rax, records+632(%rip)
wait_release3:
    cmpq $1, release(%rip)
    jne wait_release3
    SC 431, $state3
    EXIT $2
child4:
    SNAP records+640
    mov %fs:0, %rax
    mov %rax, records+784(%rip)
    mov %rsp, %rax
    mov (%rax), %rax
    mov %rax, records+792(%rip)
wait_release4:
    cmpq $1, release(%rip)
    jne wait_release4
    SC 431, $state4
    EXIT $2
child5:
    SNAP records+800
    mov %fs:0, %rax
    mov %rax, records+944(%rip)
    mov %rsp, %rax
    mov (%rax), %rax
    mov %rax, records+952(%rip)
wait_release5:
    cmpq $1, release(%rip)
    jne wait_release5
    SC 431, $state5
    EXIT $2
child6:
    SNAP records+960
    mov %fs:0, %rax
    mov %rax, records+1104(%rip)
    mov %rsp, %rax
    mov (%rax), %rax
    mov %rax, records+1112(%rip)
wait_release6:
    cmpq $1, release(%rip)
    jne wait_release6
    SC 431, $state6
    EXIT $2
child7:
    SNAP records+1120
    mov %fs:0, %rax
    mov %rax, records+1264(%rip)
    mov %rsp, %rax
    mov (%rax), %rax
    mov %rax, records+1272(%rip)
wait_release7:
    cmpq $1, release(%rip)
    jne wait_release7
    SC 431, $state7
    EXIT $2

.data
.balign 8
records: .zero 1280
tids: .zero 64
state0: .quad 0
tls0: .quad 0x12340000+0
param0:
    .quad child0, 0x1230+0, stack0, 16384, tls0, 8, tids+0, tids+0
    .long 0, 0
    .quad 0, 0, 0, 0
state1: .quad 0
tls1: .quad 0x12340000+1
param1:
    .quad child1, 0x1230+1, stack1, 16384, tls1, 8, tids+8, tids+8
    .long 0, 0
    .quad 0, 0, 0, 0
state2: .quad 0
tls2: .quad 0x12340000+2
param2:
    .quad child2, 0x1230+2, stack2, 16384, tls2, 8, tids+16, tids+16
    .long 0, 0
    .quad 0, 0, 0, 0
state3: .quad 0
tls3: .quad 0x12340000+3
param3:
    .quad child3, 0x1230+3, stack3, 16384, tls3, 8, tids+24, tids+24
    .long 0, 0
    .quad 0, 0, 0, 0
state4: .quad 0
tls4: .quad 0x12340000+4
param4:
    .quad child4, 0x1230+4, stack4, 16384, tls4, 8, tids+32, tids+32
    .long 0, 0
    .quad 0, 0, 0, 0
state5: .quad 0
tls5: .quad 0x12340000+5
param5:
    .quad child5, 0x1230+5, stack5, 16384, tls5, 8, tids+40, tids+40
    .long 0, 0
    .quad 0, 0, 0, 0
state6: .quad 0
tls6: .quad 0x12340000+6
param6:
    .quad child6, 0x1230+6, stack6, 16384, tls6, 8, tids+48, tids+48
    .long 0, 0
    .quad 0, 0, 0, 0
state7: .quad 0
tls7: .quad 0x12340000+7
param7:
    .quad child7, 0x1230+7, stack7, 16384, tls7, 8, tids+56, tids+56
    .long 0, 0
    .quad 0, 0, 0, 0

.bss
.balign 16
stack0: .zero 16384
stack1: .zero 16384
stack2: .zero 16384
stack3: .zero 16384
stack4: .zero 16384
stack5: .zero 16384
stack6: .zero 16384
stack7: .zero 16384
release: .quad 0
