	.text
	.globl _start
	.type _start,@function
_start:
	xorl %ebp, %ebp
	andq $-16, %rsp
	call main
	movl %eax, %edi
	movl $1, %eax
	syscall
	ud2
	.size _start,.-_start
	.section .note.GNU-stack,"",@progbits
