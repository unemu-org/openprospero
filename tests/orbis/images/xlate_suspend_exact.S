/* SPDX-License-Identifier: BSD-2-Clause
 * Each exported label is an architectural boundary, not a sampled range.
 * Only the heartbeat and flags change inside the loop. */
.text
.globl sf_exact_spin
.type sf_exact_spin,@function
sf_exact_spin:
    push %rbp
    push %rbx
    push %r12
    push %r13
    push %r14
    push %r15
    mov %rsp,sf_exact_sp(%rip)
    fninit
    fld1
    fldpi
    fnstenv sf_env_before(%rip)
    /* Authored latent AMD environment, including legacy selectors. */
    movl $0x12345678,sf_env_before+12(%rip)
    movw $0x23,sf_env_before+16(%rip)
    movw $0x142,sf_env_before+18(%rip)
    movl $0x34567890,sf_env_before+20(%rip)
    movw $0x2b,sf_env_before+24(%rip)
    /* Calibrate the mode actually measured, including pending ES. Do not
     * reinject latent fields after the scheduling baseline has been read. */
    cmpl $0,sf_exact_es(%rip)
    je 1f
    andw $0xfffe,sf_env_before(%rip)
    orw $0x8081,sf_env_before+4(%rip)
1:
    fldenv sf_env_before(%rip)
    /* Calibrate ordinary native scheduling before testing suspend. AMD wide
     * XSAVE/restore can discard ES-clear latent pointers and legacy selectors;
     * XI ordinary syscall completion deliberately retains them. This baseline
     * is measured by this same target, never imported from a 634 snapshot. */
    mov $240,%eax
    lea sf_exact_delay(%rip),%rdi
    xor %esi,%esi
    syscall
    setc sf_calibration_failed(%rip)
    fnstenv sf_env_before(%rip)
    xor %eax,%eax
    cmpl $0x12345678,sf_env_before+12(%rip)
    jne 4f
    cmpw $0x23,sf_env_before+16(%rip)
    jne 4f
    cmpw $0x142,sf_env_before+18(%rip)
    jne 4f
    cmpl $0x34567890,sf_env_before+20(%rip)
    jne 4f
    cmpw $0x2b,sf_env_before+24(%rip)
    jne 4f
    inc %eax
4:  mov %eax,sf_calibration_retained(%rip)
    /* Clear the live pending exception before the waiting FLDENV. Reload
     * the complete measured baseline, preserving ES in the measured loop. */
    fnclex
    fldenv sf_env_before(%rip)
    ldmxcsr sf_mxcsr(%rip)
    movdqu sf_vectors(%rip),%xmm0
    movdqu sf_vectors+32(%rip),%xmm1
    movdqu sf_vectors+64(%rip),%xmm2
    movdqu sf_vectors+96(%rip),%xmm3
    movdqu sf_vectors+128(%rip),%xmm4
    movdqu sf_vectors+160(%rip),%xmm5
    movdqu sf_vectors+192(%rip),%xmm6
    movdqu sf_vectors+224(%rip),%xmm7
    movdqu sf_vectors+256(%rip),%xmm8
    movdqu sf_vectors+288(%rip),%xmm9
    movdqu sf_vectors+320(%rip),%xmm10
    movdqu sf_vectors+352(%rip),%xmm11
    movdqu sf_vectors+384(%rip),%xmm12
    movdqu sf_vectors+416(%rip),%xmm13
    movdqu sf_vectors+448(%rip),%xmm14
    movdqu sf_vectors+480(%rip),%xmm15
    cmpl $0,sf_exact_avx(%rip)
    je 2f
    vmovdqu sf_vectors(%rip),%ymm0
    vmovdqu sf_vectors+32(%rip),%ymm1
    vmovdqu sf_vectors+64(%rip),%ymm2
    vmovdqu sf_vectors+96(%rip),%ymm3
    vmovdqu sf_vectors+128(%rip),%ymm4
    vmovdqu sf_vectors+160(%rip),%ymm5
    vmovdqu sf_vectors+192(%rip),%ymm6
    vmovdqu sf_vectors+224(%rip),%ymm7
    vmovdqu sf_vectors+256(%rip),%ymm8
    vmovdqu sf_vectors+288(%rip),%ymm9
    vmovdqu sf_vectors+320(%rip),%ymm10
    vmovdqu sf_vectors+352(%rip),%ymm11
    vmovdqu sf_vectors+384(%rip),%ymm12
    vmovdqu sf_vectors+416(%rip),%ymm13
    vmovdqu sf_vectors+448(%rip),%ymm14
    vmovdqu sf_vectors+480(%rip),%ymm15
2:  fxsave64 sf_fp_before(%rip)
    mov %cs,sf_selectors(%rip)
    mov %ss,sf_selectors+2(%rip)
    mov %ds,sf_selectors+4(%rip)
    mov %es,sf_selectors+6(%rip)
    mov %fs,sf_selectors+8(%rip)
    mov %gs,sf_selectors+10(%rip)
    mov $0x101,%eax
    mov $0x102,%ebx
    mov $0x103,%ecx
    mov $0x104,%edx
    mov $0x105,%esi
    mov $0x106,%edi
    mov %rsp,%rbp
    mov $0x108,%r8d
    mov $0x109,%r9d
    mov $0x110,%r10d
    mov $0x111,%r11d
    mov $0x112,%r12d
    mov $0x113,%r13d
    mov $0x114,%r14d
    mov $0x115,%r15d
    cld
    cmpq $0,sf_exact_stop(%rip)
.globl sf_exact_inc
sf_exact_inc:
    incq sf_exact_heartbeat(%rip)
.globl sf_exact_cmp
sf_exact_cmp:
    cmpq $0,sf_exact_stop(%rip)
.globl sf_exact_branch
sf_exact_branch:
    je sf_exact_inc
.globl sf_exact_end
sf_exact_end:
    /* Observe before any C prologue or other FP operation. */
    mov %rax,sf_gprs_after(%rip)
    mov %rcx,sf_gprs_after+8(%rip)
    mov %rdx,sf_gprs_after+16(%rip)
    mov %rbx,sf_gprs_after+24(%rip)
    mov %rsp,sf_gprs_after+32(%rip)
    mov %rbp,sf_gprs_after+40(%rip)
    mov %rsi,sf_gprs_after+48(%rip)
    mov %rdi,sf_gprs_after+56(%rip)
    mov %r8,sf_gprs_after+64(%rip)
    mov %r9,sf_gprs_after+72(%rip)
    mov %r10,sf_gprs_after+80(%rip)
    mov %r11,sf_gprs_after+88(%rip)
    mov %r12,sf_gprs_after+96(%rip)
    mov %r13,sf_gprs_after+104(%rip)
    mov %r14,sf_gprs_after+112(%rip)
    mov %r15,sf_gprs_after+120(%rip)
    pushfq
    popq sf_flags_after(%rip)
    fxsave64 sf_fp_after(%rip)
    fnstenv sf_env_after(%rip)
    mov %fs:0,%rax
    mov %rax,sf_fs_after(%rip)
    mov %gs:0,%rax
    mov %rax,sf_gs_after(%rip)
    cmpl $0,sf_exact_avx(%rip)
    je 3f
    vmovdqu %ymm0,sf_vectors_after(%rip)
    vmovdqu %ymm1,sf_vectors_after+32(%rip)
    vmovdqu %ymm2,sf_vectors_after+64(%rip)
    vmovdqu %ymm3,sf_vectors_after+96(%rip)
    vmovdqu %ymm4,sf_vectors_after+128(%rip)
    vmovdqu %ymm5,sf_vectors_after+160(%rip)
    vmovdqu %ymm6,sf_vectors_after+192(%rip)
    vmovdqu %ymm7,sf_vectors_after+224(%rip)
    vmovdqu %ymm8,sf_vectors_after+256(%rip)
    vmovdqu %ymm9,sf_vectors_after+288(%rip)
    vmovdqu %ymm10,sf_vectors_after+320(%rip)
    vmovdqu %ymm11,sf_vectors_after+352(%rip)
    vmovdqu %ymm12,sf_vectors_after+384(%rip)
    vmovdqu %ymm13,sf_vectors_after+416(%rip)
    vmovdqu %ymm14,sf_vectors_after+448(%rip)
    vmovdqu %ymm15,sf_vectors_after+480(%rip)
    vzeroupper
3:  fninit
    ldmxcsr sf_default_mxcsr(%rip)
    pop %r15
    pop %r14
    pop %r13
    pop %r12
    pop %rbx
    pop %rbp
    ret
.size sf_exact_spin,.-sf_exact_spin
.section .rodata
.p2align 3
sf_exact_delay: .quad 0,1000000
.section .note.GNU-stack,"",@progbits
