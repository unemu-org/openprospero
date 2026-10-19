/* Entry after our libkernel double: preserve its cookie and the initial
 * argument pointer. s04_rtld owns init/TLS; the double owns the first 599. */
	.text
	.globl	_start
	.type	_start, @function
_start:
	movq	%rdi, entry_ap(%rip)
	movq	%rsi, entry_cookie(%rip)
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
