/* SPDX-License-Identifier: BSD-2-Clause
 * Authored indirect call to the actual staged libkernel stub; no Sony bytes.
 */
.text
.globl ff_public_stub
.type ff_public_stub,@function
ff_public_stub:
    subq $8, %rsp
    call *%rdi
    leaq 8(%rsp), %rsp
    jnc 1f
    negq %rax
1:  ret
.size ff_public_stub, .-ff_public_stub
.section .note.GNU-stack,"",@progbits
