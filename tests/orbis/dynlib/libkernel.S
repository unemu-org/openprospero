/* Our exec runtime double, installed only in the test image. Before 599
 * every reference is relative to RIP or the stack: no relocated GOT needed.
 * The executable still owns init and TLS through s04_rtld(). */
	.text
	.globl	_start
	.type	_start,@function
_start:
.Lbase:
	movq	%rdi, %r12
	movq	%rsp, %r14
	xorl	%r13d, %r13d
	xorl	%ebx, %ebx
	/* Skip argc, argv and envp, including both NULL terminators. */
	movq	(%rdi), %rax
	leaq	16(%rdi,%rax,8), %rdx
1:	cmpq	$0, (%rdx)
	leaq	8(%rdx), %rdx
	jne	1b
2:	movq	(%rdx), %rax
	testq	%rax, %rax
	jz	4f
	cmpq	$9, %rax		/* AT_ENTRY */
	jne	3f
	movq	8(%rdx), %r13
3:	cmpq	$7, %rax		/* AT_BASE */
	jne	5f
	movq	8(%rdx), %rbx
5:	addq	$16, %rdx
	jmp	2b
4:	testq	%r13, %r13
	jz	.Lfail
	leaq	.Lbase(%rip), %rax	/* build.py asserts e_entry == 0 */
	cmpq	%rax, %rbx
	jne	.Lfail
	andq	$-16, %rsp
	subq	$32, %rsp
	movq	$592, %rax
	movq	%rsp, %rdi
	movq	$4, %rsi
	leaq	16(%rsp), %rdx
	syscall
	jc	.Lfail
	cmpq	$2, 16(%rsp)
	jne	.Lfail
	cmpl	$0, (%rsp)
	jne	.Lfail
	cmpl	$8193, 4(%rsp)
	jne	.Lfail
	movq	$595, %rax
	movq	$8193, %rdi
	xorl	%esi, %esi
	xorl	%edx, %edx
	syscall
	jnc	.Lfail
	cmpq	$16, %rax		/* EBUSY: pinned by exec */
	jne	.Lfail
	movq	$4, %rax
	movq	$1, %rdi
	leaq	.Lbefore(%rip), %rsi
	movq	$.Lbefore_end-.Lbefore, %rdx
	syscall
#ifdef M2_ROOT_PROBE
	movq	$4, %rax
	movq	$1, %rdi
	leaq	.Lroot(%rip), %rsi
	movq	$.Lroot_end-.Lroot, %rdx
	syscall
	movq	$1, %rax
	movq	$42, %rdi
	syscall
	ud2
#endif
#ifdef M2_FAILURE_TEST
	/* The first RELA writes a known slot, the second has an invalid type.
	 * Verify the partial write, poison it, then prove retries never touch it.
	 * This entire path uses RIP/stack references, independent of relocation. */
	movq	%r13, %r15
	subq	$M2_EXEC_ENTRY, %r15
	movq	$599, %rax
	syscall
	jnc	.Lfail
	cmpq	$8, %rax
	jne	.Lfail
	leaq	0x1234(%r15), %rax
	cmpq	%rax, M2_RELOC_SLOT(%r15)
	jne	.Lfail
	/* The slot is selected from a writable LOAD, not protected RELRO. */
	movq	$0x13579, M2_RELOC_SLOT(%r15)
	subq	$512, %rsp
	movq	$592, %rax
	movq	%rsp, %rdi
	movq	$4, %rsi
	leaq	16(%rsp), %rdx
	syscall
	jc	.Lfail
	cmpq	$4, 16(%rsp)
	jne	.Lfail
	movq	(%rsp), %rbp
	movq	8(%rsp), %r14
	movq	$32, %r12
.Lretry:
	movq	$599, %rax
	syscall
	jnc	.Lfail
	cmpq	$8, %rax
	jne	.Lfail
	cmpq	$0x13579, M2_RELOC_SLOT(%r15)
	jne	.Lfail
	movq	$592, %rax
	movq	%rsp, %rdi
	movq	$4, %rsi
	leaq	16(%rsp), %rdx
	syscall
	jc	.Lfail
	cmpq	$4, 16(%rsp)
	jne	.Lfail
	cmpq	%rbp, (%rsp)
	jne	.Lfail
	cmpq	%r14, 8(%rsp)
	jne	.Lfail
	xorq	%rbx, %rbx
.Lrefs:
	movq	$0x1a8, 32(%rsp)
	movq	$608, %rax
	movl	(%rsp,%rbx,4), %edi
	xorl	%esi, %esi
	leaq	32(%rsp), %rdx
	syscall
	jc	.Lfail
	cmpl	$1, 32+0x1a4(%rsp)
	jne	.Lfail
	incq	%rbx
	cmpq	$4, %rbx
	jne	.Lrefs
	decq	%r12
	jne	.Lretry
	movq	$4, %rax
	movq	$1, %rdi
	leaq	.Lpersistent(%rip), %rsi
	movq	$.Lpersistent_end-.Lpersistent, %rdx
	syscall
	movq	$1, %rax
	xorq	%rdi, %rdi
	syscall
	ud2
#else
	movq	$599, %rax
	syscall
	jc	.Lfail
#endif
	movq $592, %rax
	movq %rsp, %rdi
	movq $4, %rsi
	leaq 16(%rsp), %rdx
	syscall
	jc .Lfail
	cmpq $4, 16(%rsp)
	jne .Lfail
	cmpl $0, (%rsp)
	jne .Lfail
	cmpl $8193, 4(%rsp)
	jne .Lfail
	cmpl $1, 8(%rsp)
	jne .Lfail
	cmpl $2, 12(%rsp)
	jne .Lfail
	movq $4, %rax
	movq $1, %rdi
	leaq .Lbootstrap(%rip), %rsi
	movq $.Lbootstrap_end-.Lbootstrap, %rdx
	syscall
	/* Own runtime follows the new ABI: non-bootstrap modules are explicit
	 * loads, never an implicit traversal of our DT_NEEDED graph. */
	movq $594, %rax
	leaq .Lbootpath(%rip), %rdi
	xorq %rsi, %rsi
	leaq 24(%rsp), %rdx
	xorq %r10, %r10
	syscall
	jnc .Lbootloaded
	cmpq $2, %rax
	jne .Lfail
	movq $594, %rax
	leaq .Lprivbootpath(%rip), %rdi
	xorq %rsi, %rsi
	leaq 24(%rsp), %rdx
	xorq %r10, %r10
	syscall
	jc .Lfail
.Lbootloaded:
	movq $594, %rax
	leaq .Ltestpath(%rip), %rdi
	xorq %rsi, %rsi
	leaq 24(%rsp), %rdx
	xorq %r10, %r10
	syscall
	jc .Lfail

	call	bootdep_cookie@PLT
	cmpl	$0x53454c46, %eax
	jne	.Lfail
	movq	%rax, %rsi
	movq	%r12, %rdi
	movq	%r14, %rsp
	jmp	*%r13
.Lfail:
	movq	$1, %rax
	movq	$99, %rdi
	syscall
	ud2
	.size	_start,.-_start
	.globl	testkernel_cookie
	.type	testkernel_cookie,@function
testkernel_cookie:
#ifdef M2_SYSTEM_LIBKERNEL
	movl	$0x5359534b, %eax
#else
	movl	$0x53454c46, %eax
#endif
	ret
	.size	testkernel_cookie,.-testkernel_cookie
	.section .rodata
.Lbootpath:
	.asciz "/system/common/lib/bootdep.sprx"
.Lprivbootpath:
	.asciz "/system/priv/lib/bootdep.sprx"
.Ltestpath:
	.asciz "/root/orbis/dynlib/testmod.prx"
.Lbootstrap:
	.ascii "self-entry: 599 bootstrap exactly policy, other dependencies absent\n"
.Lbootstrap_end:
.Lbefore:
	.ascii	"self-entry: libkernel before 599\n"
.Lbefore_end:
#ifdef M2_ROOT_PROBE
.Lroot:
	.ascii	"self-entry: confined libkernel root probe\n"
.Lroot_end:
#endif
#ifdef M2_FAILURE_TEST
.Lpersistent:
	.ascii	"self-entry: partial relocation, 32 persistent ENOEXEC, slot/list/refs unchanged\n"
.Lpersistent_end:
#endif
	.section .data.sce_module_param,"aw"
	.balign	16
	.quad	24
	.long	0x3c13f4bf, 1
	.quad	0x01000051
	.section .note.GNU-stack,"",@progbits
