/* SPDX-License-Identifier: BSD-2-Clause */
.text
.globl sf_copy
.type sf_copy,@function
sf_copy:
    mov %rdx,%rcx
    cld
.globl sf_rep_copy
sf_rep_copy:
    rep movsb
.globl sf_rep_done
sf_rep_done:
    ret
.size sf_copy,.-sf_copy
.section .note.GNU-stack,"",@progbits
