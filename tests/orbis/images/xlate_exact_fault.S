/* SPDX-License-Identifier: BSD-2-Clause
 * Own architectural probes; linked with C, never a standalone _start. */
.text
.globl m3_probe
.type m3_probe,@function
m3_probe:
push %rbp
push %rbx
push %r12
push %r13
push %r14
push %r15
lea -8(%rsp),%rax
mov %rax,m3_expected+32(%rip)
mov $-136,%rdx
1: movq $0x77335511,(%rsp,%rdx)
add $8,%rdx
cmp $-8,%rdx
jne 1b
fninit
fld1
fldpi
/* Explicit pointer state, identically authored on native and translated CPUs. */
fnstenv m3_exact_env(%rip)
movq $0,m3_exact_env+12(%rip)
movq $0,m3_exact_env+20(%rip)
fldenv m3_exact_env(%rip)
movdqu m3_vectors+0(%rip),%xmm0
movdqu m3_vectors+32(%rip),%xmm1
movdqu m3_vectors+64(%rip),%xmm2
movdqu m3_vectors+96(%rip),%xmm3
movdqu m3_vectors+128(%rip),%xmm4
movdqu m3_vectors+160(%rip),%xmm5
movdqu m3_vectors+192(%rip),%xmm6
movdqu m3_vectors+224(%rip),%xmm7
movdqu m3_vectors+256(%rip),%xmm8
movdqu m3_vectors+288(%rip),%xmm9
movdqu m3_vectors+320(%rip),%xmm10
movdqu m3_vectors+352(%rip),%xmm11
movdqu m3_vectors+384(%rip),%xmm12
movdqu m3_vectors+416(%rip),%xmm13
movdqu m3_vectors+448(%rip),%xmm14
movdqu m3_vectors+480(%rip),%xmm15
cmpl $0,m3_has_avx(%rip)
je 2f
vmovdqu m3_vectors+0(%rip),%ymm0
vmovdqu m3_vectors+32(%rip),%ymm1
vmovdqu m3_vectors+64(%rip),%ymm2
vmovdqu m3_vectors+96(%rip),%ymm3
vmovdqu m3_vectors+128(%rip),%ymm4
vmovdqu m3_vectors+160(%rip),%ymm5
vmovdqu m3_vectors+192(%rip),%ymm6
vmovdqu m3_vectors+224(%rip),%ymm7
vmovdqu m3_vectors+256(%rip),%ymm8
vmovdqu m3_vectors+288(%rip),%ymm9
vmovdqu m3_vectors+320(%rip),%ymm10
vmovdqu m3_vectors+352(%rip),%ymm11
vmovdqu m3_vectors+384(%rip),%ymm12
vmovdqu m3_vectors+416(%rip),%ymm13
vmovdqu m3_vectors+448(%rip),%ymm14
vmovdqu m3_vectors+480(%rip),%ymm15
2: fxsave64 m3_fp_expected(%rip)
pushq m3_flags_input(%rip)
popfq
mov m3_expected+0(%rip),%rax
mov m3_expected+8(%rip),%rcx
mov m3_expected+16(%rip),%rdx
mov m3_expected+24(%rip),%rbx
mov m3_expected+40(%rip),%rbp
mov m3_expected+48(%rip),%rsi
mov m3_expected+56(%rip),%rdi
mov m3_expected+64(%rip),%r8
mov m3_expected+72(%rip),%r9
mov m3_expected+80(%rip),%r10
mov m3_expected+88(%rip),%r11
mov m3_expected+96(%rip),%r12
mov m3_expected+104(%rip),%r13
mov m3_expected+112(%rip),%r14
mov m3_expected+120(%rip),%r15
call *m3_entry(%rip)
.globl m3_resume
m3_resume:
mov %rax,m3_after+0(%rip)
mov %rcx,m3_after+8(%rip)
mov %rdx,m3_after+16(%rip)
mov %rbx,m3_after+24(%rip)
mov %rsp,m3_after+32(%rip)
mov %rbp,m3_after+40(%rip)
mov %rsi,m3_after+48(%rip)
mov %rdi,m3_after+56(%rip)
mov %r8,m3_after+64(%rip)
mov %r9,m3_after+72(%rip)
mov %r10,m3_after+80(%rip)
mov %r11,m3_after+88(%rip)
mov %r12,m3_after+96(%rip)
mov %r13,m3_after+104(%rip)
mov %r14,m3_after+112(%rip)
mov %r15,m3_after+120(%rip)
pushfq
popq m3_flags_after(%rip)
subq $8,m3_after+32(%rip)
cld
fxsave64 m3_fp_after(%rip)
cmpl $0,m3_has_avx(%rip)
je 3f
vmovdqu %ymm0,m3_vectors_after+0(%rip)
vmovdqu %ymm1,m3_vectors_after+32(%rip)
vmovdqu %ymm2,m3_vectors_after+64(%rip)
vmovdqu %ymm3,m3_vectors_after+96(%rip)
vmovdqu %ymm4,m3_vectors_after+128(%rip)
vmovdqu %ymm5,m3_vectors_after+160(%rip)
vmovdqu %ymm6,m3_vectors_after+192(%rip)
vmovdqu %ymm7,m3_vectors_after+224(%rip)
vmovdqu %ymm8,m3_vectors_after+256(%rip)
vmovdqu %ymm9,m3_vectors_after+288(%rip)
vmovdqu %ymm10,m3_vectors_after+320(%rip)
vmovdqu %ymm11,m3_vectors_after+352(%rip)
vmovdqu %ymm12,m3_vectors_after+384(%rip)
vmovdqu %ymm13,m3_vectors_after+416(%rip)
vmovdqu %ymm14,m3_vectors_after+448(%rip)
vmovdqu %ymm15,m3_vectors_after+480(%rip)
vzeroupper
3: pop %r15
pop %r14
pop %r13
pop %r12
pop %rbx
pop %rbp
ret
.size m3_probe,.-m3_probe
.globl m3_handler_entry
.type m3_handler_entry,@function
m3_handler_entry:
pushfq
popq m3_handler_flags(%rip)
fxsave64 m3_handler_fp(%rip)
cmpl $0,m3_has_avx(%rip)
je 4f
vmovdqu %ymm0,m3_handler_vectors+0(%rip)
vmovdqu %ymm1,m3_handler_vectors+32(%rip)
vmovdqu %ymm2,m3_handler_vectors+64(%rip)
vmovdqu %ymm3,m3_handler_vectors+96(%rip)
vmovdqu %ymm4,m3_handler_vectors+128(%rip)
vmovdqu %ymm5,m3_handler_vectors+160(%rip)
vmovdqu %ymm6,m3_handler_vectors+192(%rip)
vmovdqu %ymm7,m3_handler_vectors+224(%rip)
vmovdqu %ymm8,m3_handler_vectors+256(%rip)
vmovdqu %ymm9,m3_handler_vectors+288(%rip)
vmovdqu %ymm10,m3_handler_vectors+320(%rip)
vmovdqu %ymm11,m3_handler_vectors+352(%rip)
vmovdqu %ymm12,m3_handler_vectors+384(%rip)
vmovdqu %ymm13,m3_handler_vectors+416(%rip)
vmovdqu %ymm14,m3_handler_vectors+448(%rip)
vmovdqu %ymm15,m3_handler_vectors+480(%rip)
vzeroupper
4:
jmp m3_exact_handler
.size m3_handler_entry,.-m3_handler_entry
.globl m3_skip
m3_skip: ret
.globl m3_load_code,m3_load_end
m3_load_code:
movq (%rsi),%rax
ret
m3_load_end:
.globl m3_store_code,m3_store_end
m3_store_code:
movq %rax,(%rsi)
ret
m3_store_end:
.globl m3_rmw_code,m3_rmw_end
m3_rmw_code:
addq %rax,(%rsi)
ret
m3_rmw_end:
.globl m3_vector_code,m3_vector_end
m3_vector_code:
movdqu (%rsi),%xmm0
ret
m3_vector_end:
.globl m3_x87_code,m3_x87_end
m3_x87_code:
fldt (%rsi)
ret
m3_x87_end:
.globl m3_split_code,m3_split_end
m3_split_code:
movq %rax,(%rsi)
ret
m3_split_end:
.globl m3_rep_code,m3_rep_end
m3_rep_code:
rep movsb
ret
m3_rep_end:
.globl m3_deadload_code,m3_deadload_fault,m3_deadload_end
m3_deadload_code:
mov $0x7fffffff,%eax
add $1,%eax
m3_deadload_fault:
movq (%rsi),%rdx
/* Kill the ADD flags on success; the fault must still expose them. */
cmpl $0,%eax
ret
m3_deadload_end:
.globl m3_deadrmw_code,m3_deadrmw_fault,m3_deadrmw_end
m3_deadrmw_code:
mov $0x7fffffff,%eax
add $1,%eax
m3_deadrmw_fault:
addq %rbx,(%rsi)
ret
m3_deadrmw_end:
.section .note.GNU-stack,"",@progbits
