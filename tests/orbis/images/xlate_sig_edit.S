/* SPDX-License-Identifier: BSD-2-Clause
 * Snapshot before any C prologue, especially before CLD or flag writers. */
.text
.globl m3_edit_probe
.type m3_edit_probe,@function
m3_edit_probe:
    push %r12
    mov %rsp,m3_edit_old_rsp(%rip)
    fninit
    fld1
    /* Author FIP/FDP/FOP via FLDENV. AMD non-exception pointer saving is
     * not an oracle for instruction-updated pointers on this VM. */
    fnstenv m3_edit_env(%rip)
    movq $0,m3_edit_env+12(%rip)
    movq $0,m3_edit_env+20(%rip)
    fldenv m3_edit_env(%rip)
    mov $0x121212,%r12d
    cld
.globl m3_edit_fault
m3_edit_fault:
    ud2
    ud2
.globl m3_edit_resume
m3_edit_resume:
    mov %r12,m3_edit_gpr(%rip)
    mov %rsp,m3_edit_rsp(%rip)
    pushfq
    popq m3_edit_flags(%rip)
    cld
    mov %fs:0,%rax
    mov %rax,m3_edit_fs(%rip)
    mov %gs:0,%rax
    mov %rax,m3_edit_gs(%rip)
    fxsave64 m3_edit_fp(%rip)
    cmpl $0,m3_edit_avx(%rip)
    je 1f
    vmovdqu %ymm15,m3_edit_vector(%rip)
    vzeroupper
1:
    /* Public libkernel dispatch uses FS-based TLS before calling our second
     * handler. Never enter that code with the deliberately edited test FS. */
    mov $165,%eax
    mov $129,%edi
    lea m3_edit_saved_fs(%rip),%rsi
    xor %edx,%edx
    xor %r10d,%r10d
    xor %r8d,%r8d
    xor %r9d,%r9d
    syscall
.globl m3_edit_restore
m3_edit_restore:
    ud2
    ud2
.globl m3_edit_restored
m3_edit_restored:
    mov m3_edit_old_rsp(%rip),%rsp
    pop %r12
    ret
.size m3_edit_probe,.-m3_edit_probe
.section .note.GNU-stack,"",@progbits
