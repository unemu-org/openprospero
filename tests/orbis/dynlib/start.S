/* Entry of the S04 test executable. The kernel prototype starts it with FreeBSD's amd64 stack
 * (argc at rsp). s04_rtld (main.c) does what libkernel's rtld does on the console, then
 * main, then exit(main's result). */
	.text
	.globl	_start
	.type	_start, @function
_start:
	xorl	%ebp, %ebp
	andq	$-16, %rsp
	call	s04_rtld
	call	main
	movl	%eax, %edi
	movl	$1, %eax
	syscall
	ud2
	.size	_start, . - _start
	.section .note.GNU-stack,"",@progbits
