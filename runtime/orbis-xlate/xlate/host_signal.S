/* SPDX-License-Identifier: BSD-2-Clause */
/* K enters with RDI=event and a 16-aligned registered host stack. */
    .text
    .globl orbis_xlate_host_trampoline
    .type orbis_xlate_host_trampoline,@function
orbis_xlate_host_trampoline:
#if defined(__x86_64__)
    cld
    andq $-16, %rsp
    subq $16, %rsp
    movq %rdi, (%rsp)
    call orbis_xlate_host_upcall
    movq (%rsp), %rdi
    call orbis_xlate_host_return
    ud2
#elif defined(__aarch64__)
    sub sp, sp, #16
    str x0, [sp]
    bl orbis_xlate_host_upcall
    ldr x0, [sp]
    bl orbis_xlate_host_return
    brk #0
#else
#error "unsupported host"
#endif
    .size orbis_xlate_host_trampoline,.-orbis_xlate_host_trampoline
/* SPDX-License-Identifier: BSD-2-Clause */
/* K enters with RDI=event and a 16-aligned registered host stack. */
    .text
    .globl orbis_xlate_child_trampoline
    .type orbis_xlate_child_trampoline,@function
orbis_xlate_child_trampoline:
#if defined(__x86_64__)
    cld
    andq $-16, %rsp
    subq $16, %rsp
    movq %rdi, (%rsp)
    call orbis_xlate_child_upcall
    movq (%rsp), %rdi
    call orbis_xlate_child_return
    ud2
#elif defined(__aarch64__)
    sub sp, sp, #16
    str x0, [sp]
    bl orbis_xlate_child_upcall
    ldr x0, [sp]
    bl orbis_xlate_child_return
    brk #0
#else
#error "unsupported host"
#endif
    .size orbis_xlate_child_trampoline,.-orbis_xlate_child_trampoline
    .section .note.GNU-stack,"",@progbits
