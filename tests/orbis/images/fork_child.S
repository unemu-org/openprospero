/* Own rfork_thread-style wrapper: no stack access in the child until it
 * switches stacks. Also used for vfork, whose parent stack must survive. */
	.text
	.globl fork_child
	.type fork_child,@function
fork_child:
	push %r12
	push %r13
	push %r14
	mov %rdx, %r12	/* child stack top */
	mov %rcx, %r13	/* child entry */
	mov %r8, %r14	/* child argument */
	mov %rdi, %rax	/* syscall number */
	mov %rsi, %rdi	/* rfork flags, ignored by fork/vfork */
	syscall
	jc 2f
	test %rax, %rax
	jnz 3f
	mov %r12, %rsp
	and $-16, %rsp
	mov %r14, %rdi
	call *%r13
	mov %eax, %edi
	mov $1, %eax
	syscall
	hlt
2:
	neg %rax	/* negative errno, never confused with a child pid */
3:
	pop %r14
	pop %r13
	pop %r12
	ret
	.size fork_child,.-fork_child
	.section .note.GNU-stack,"",@progbits
