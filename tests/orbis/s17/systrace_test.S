/*
 * S17 test program for the Orbis personality: raw syscalls only.
 * Exit status is a bitmask of failed checks (0 = all passed).
 *   bit 0  write(1, msg) did not return len
 *   bit 1  orbis_test(7, "hello", 35) did not return 42
 *   bit 2  orbis_test(-1, ...) did not fail with EINVAL (22)
 *   bit 3  unknown syscall 650 (inside table) did not fail with ENOSYS (78)
 *   bit 4  unknown syscall 5000 (beyond table) did not fail with ENOSYS
 */
	.intel_syntax noprefix
	.text
	.globl	_start
_start:
	xor	r12d, r12d

	mov	eax, 4			/* write */
	mov	edi, 1
	lea	rsi, [rip + msg]
	mov	edx, OFFSET msg_len
	syscall
	cmp	rax, OFFSET msg_len
	je	1f
	or	r12d, 1
1:
	mov	eax, 700		/* orbis_test(7, "hello", 35) */
	mov	edi, 7
	lea	rsi, [rip + hello]
	mov	edx, 35
	syscall
	jc	2f
	cmp	rax, 42
	je	3f
2:	or	r12d, 2
3:
	mov	eax, 700		/* orbis_test(-1, "hello", 0) */
	mov	edi, -1
	lea	rsi, [rip + hello]
	xor	edx, edx
	syscall
	jnc	4f
	cmp	rax, 22
	je	5f
4:	or	r12d, 4
5:
	mov	eax, 650		/* unknown, inside the table */
	syscall
	jnc	6f
	cmp	rax, 78
	je	7f
6:	or	r12d, 8
7:
	mov	eax, 5000		/* unknown, beyond the table */
	syscall
	jnc	8f
	cmp	rax, 78
	je	9f
8:	or	r12d, 16
9:
	mov	eax, 1			/* _exit(r12) */
	mov	edi, r12d
	syscall
	hlt

	.section .rodata
msg:	.ascii	"orbis: hello from an ET_SCE_EXEC_ASLR image\n"
	.set	msg_len, . - msg
hello:	.asciz	"hello"

	/* Process parameters; only presence matters to the prototype loader. */
	.section .sce_process_param, "a"
	.balign	8
	.quad	0x40			/* size */
	.long	0x4942524f		/* "ORBI" */
	.long	1
	.fill	0x30, 1, 0
