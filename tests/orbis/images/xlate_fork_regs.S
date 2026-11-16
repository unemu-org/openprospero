/* SPDX-License-Identifier: BSD-2-Clause
 * All observations precede a C prologue or another syscall. RIP-relative
 * stores avoid reserving an architectural register as a snapshot pointer.
 */
.text
.globl ff_probe
.type ff_probe,@function
ff_probe:
    push %rbp
    push %rbx
    push %r12
    push %r13
    push %r14
    push %r15
    mov %rsp,ff_probe_sp(%rip)
    fninit
    fld1
    fldpi
    fnstenv ff_env_before(%rip)
    movl $0x12345678,ff_env_before+12(%rip)
    movw $0x23,ff_env_before+16(%rip)
    movw $0x142,ff_env_before+18(%rip)
    movl $0x34567890,ff_env_before+20(%rip)
    movw $0x2b,ff_env_before+24(%rip)
    fldenv ff_env_before(%rip)
    ldmxcsr ff_mxcsr(%rip)
    movdqu ff_vectors+0(%rip),%xmm0
    movdqu ff_vectors+32(%rip),%xmm1
    movdqu ff_vectors+64(%rip),%xmm2
    movdqu ff_vectors+96(%rip),%xmm3
    movdqu ff_vectors+128(%rip),%xmm4
    movdqu ff_vectors+160(%rip),%xmm5
    movdqu ff_vectors+192(%rip),%xmm6
    movdqu ff_vectors+224(%rip),%xmm7
    movdqu ff_vectors+256(%rip),%xmm8
    movdqu ff_vectors+288(%rip),%xmm9
    movdqu ff_vectors+320(%rip),%xmm10
    movdqu ff_vectors+352(%rip),%xmm11
    movdqu ff_vectors+384(%rip),%xmm12
    movdqu ff_vectors+416(%rip),%xmm13
    movdqu ff_vectors+448(%rip),%xmm14
    movdqu ff_vectors+480(%rip),%xmm15
    cmpl $0,ff_use_avx(%rip)
    je 1f
    vmovdqu ff_vectors+0(%rip),%ymm0
    vmovdqu ff_vectors+32(%rip),%ymm1
    vmovdqu ff_vectors+64(%rip),%ymm2
    vmovdqu ff_vectors+96(%rip),%ymm3
    vmovdqu ff_vectors+128(%rip),%ymm4
    vmovdqu ff_vectors+160(%rip),%ymm5
    vmovdqu ff_vectors+192(%rip),%ymm6
    vmovdqu ff_vectors+224(%rip),%ymm7
    vmovdqu ff_vectors+256(%rip),%ymm8
    vmovdqu ff_vectors+288(%rip),%ymm9
    vmovdqu ff_vectors+320(%rip),%ymm10
    vmovdqu ff_vectors+352(%rip),%ymm11
    vmovdqu ff_vectors+384(%rip),%ymm12
    vmovdqu ff_vectors+416(%rip),%ymm13
    vmovdqu ff_vectors+448(%rip),%ymm14
    vmovdqu ff_vectors+480(%rip),%ymm15
1:  fxsave64 ff_fp_before(%rip)
    mov %cs,ff_sel_before(%rip)
    mov %ss,ff_sel_before+2(%rip)
    mov %ds,ff_sel_before+4(%rip)
    mov %es,ff_sel_before+6(%rip)
    mov %fs,ff_sel_before+8(%rip)
    mov %gs,ff_sel_before+10(%rip)
    mov $2,%eax
    mov $0x103,%ecx
    mov $0x104,%edx
    mov $0x102,%ebx
    mov %rsp,%rbp
    mov $0x105,%esi
    mov $0x106,%edi
    mov $0x108,%r8d
    mov $0x109,%r9d
    /* Equal fast-return and IRET RCX conventions for native calibration. */
    lea ff_probe_after(%rip),%r10
    mov $0x112,%r12d
    mov $0x113,%r13d
    mov $0x114,%r14d
    mov $0x115,%r15d
    pushq $0xed7
    popfq
    mov $0xed7,%r11d
.globl ff_probe_entry
ff_probe_entry:
    syscall
.globl ff_probe_after
ff_probe_after:
    mov %rax,ff_gprs+0(%rip)
    mov %rcx,ff_gprs+8(%rip)
    mov %rdx,ff_gprs+16(%rip)
    mov %rbx,ff_gprs+24(%rip)
    mov %rsp,ff_gprs+32(%rip)
    mov %rbp,ff_gprs+40(%rip)
    mov %rsi,ff_gprs+48(%rip)
    mov %rdi,ff_gprs+56(%rip)
    mov %r8,ff_gprs+64(%rip)
    mov %r9,ff_gprs+72(%rip)
    mov %r10,ff_gprs+80(%rip)
    mov %r11,ff_gprs+88(%rip)
    mov %r12,ff_gprs+96(%rip)
    mov %r13,ff_gprs+104(%rip)
    mov %r14,ff_gprs+112(%rip)
    mov %r15,ff_gprs+120(%rip)
    pushfq
    popq ff_probe_flags(%rip)
    cld
    fxsave64 ff_fp_after(%rip)
    fnstenv ff_env_after(%rip)
    mov %cs,ff_sel_after(%rip)
    mov %ss,ff_sel_after+2(%rip)
    mov %ds,ff_sel_after+4(%rip)
    mov %es,ff_sel_after+6(%rip)
    mov %fs,ff_sel_after+8(%rip)
    mov %gs,ff_sel_after+10(%rip)
    mov %fs:0,%rax
    mov %rax,ff_fs_after(%rip)
    mov %gs:0,%rax
    mov %rax,ff_gs_after(%rip)
    cmpl $0,ff_use_avx(%rip)
    je 2f
    vmovdqu %ymm0,ff_vectors_after+0(%rip)
    vmovdqu %ymm1,ff_vectors_after+32(%rip)
    vmovdqu %ymm2,ff_vectors_after+64(%rip)
    vmovdqu %ymm3,ff_vectors_after+96(%rip)
    vmovdqu %ymm4,ff_vectors_after+128(%rip)
    vmovdqu %ymm5,ff_vectors_after+160(%rip)
    vmovdqu %ymm6,ff_vectors_after+192(%rip)
    vmovdqu %ymm7,ff_vectors_after+224(%rip)
    vmovdqu %ymm8,ff_vectors_after+256(%rip)
    vmovdqu %ymm9,ff_vectors_after+288(%rip)
    vmovdqu %ymm10,ff_vectors_after+320(%rip)
    vmovdqu %ymm11,ff_vectors_after+352(%rip)
    vmovdqu %ymm12,ff_vectors_after+384(%rip)
    vmovdqu %ymm13,ff_vectors_after+416(%rip)
    vmovdqu %ymm14,ff_vectors_after+448(%rip)
    vmovdqu %ymm15,ff_vectors_after+480(%rip)
    vzeroupper
2:  fninit
    ldmxcsr ff_default_mxcsr(%rip)
    mov ff_gprs(%rip),%rax
    pop %r15
    pop %r14
    pop %r13
    pop %r12
    pop %rbx
    pop %rbp
    ret
.size ff_probe,.-ff_probe
.section .note.GNU-stack,"",@progbits
