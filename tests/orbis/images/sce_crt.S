/* Entry of a Sony-typed test executable: imgact_sce starts it at e_entry
 * with the native FreeBSD stack (rdi pointing at argc). Align, call main, exit.
 * amd64 exec_setregs() sets rdi to the address of argc; rsp is that address
 * rounded so that rsp + 8 is 16-byte aligned, so it is argc's address or 8
 * below it (READ sys/amd64/amd64/exec_machdep.c). main gets rdi. */
	.text
	.globl	_start
	.type	_start,@function
_start:
	and	$-16, %rsp
	call	main
	mov	%eax, %edi
	mov	$1, %eax		/* exit */
	syscall
	hlt
	.size	_start,.-_start

	/* Process parameters: only their presence matters to the F3 stub. */
	.section .sce_process_param, "a"
	.balign	8
	.quad	0x40			/* size */
	.long	0x4942524f		/* "ORBI" */
	.long	1
#ifndef TEST_COMPILED_SDK
#define TEST_COMPILED_SDK 0
#endif
	.long	TEST_COMPILED_SDK
	.fill	0x2c, 1, 0
