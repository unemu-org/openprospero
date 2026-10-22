/* Own static CRT: capture the kernel's argument pointer before aligning. */
	.text
	.globl _start
	.type _start,@function
_start:
	mov %rsp, %rsi
	and $-16, %rsp
	call main
	mov %eax, %edi
	mov $1, %eax
	syscall
	hlt
	.size _start,.-_start

	.section .sce_process_param,"a"
	.balign 8
	.globl static_procparam
static_procparam:
	.quad 0x40
	.long 0x4942524f
	.long 1
	.fill 0x30,1,0
	.section .note.GNU-stack,"",@progbits
