/* Entry of a Sony-typed test executable: imgact_sce starts it at e_entry
 * with the native FreeBSD stack (argc at rsp). Align, call main, exit. */
	.text
	.globl	_start
	.type	_start,@function
_start:
	mov	%rsp, %rdi		/* main(long *ap): argc, argv, envp, auxv */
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
	.fill	0x30, 1, 0
