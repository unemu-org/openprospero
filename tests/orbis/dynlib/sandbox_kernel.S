/* Own minimal dynamic runtime for the sandbox fixture. Run 599, then enter
 * the executable with its initial argument pointer; no Sony code or imports. */
	.text
	.globl _start
	.type _start,@function
_start:
	movq %rdi, %r12
	movq (%rdi), %rax
	leaq 16(%rdi,%rax,8), %rdx
1:	cmpq $0, (%rdx)
	leaq 8(%rdx), %rdx
	jne 1b
2:	movq (%rdx), %rax
	testq %rax, %rax
	jz 4f
	cmpq $9, %rax
	je 3f
	addq $16, %rdx
	jmp 2b
3:	movq 8(%rdx), %r13
	movq $599, %rax
	syscall
	jc 4f
	movq %r12, %rdi
	jmp *%r13
4:	movq $1, %rax
	movq $99, %rdi
	syscall
	ud2
	.size _start,.-_start
	.section .note.GNU-stack,"",@progbits
