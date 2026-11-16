/* S32 XI v2 authored fixtures. READ: sce.ld fixes text/data below 1 GiB. */
.macro SC number, a0=$0, a1=$0, a2=$0, a3=$0, a4=$0, a5=$0
    mov \a0, %rdi
    mov \a1, %rsi
    mov \a2, %rdx
    mov \a3, %r10
    mov \a4, %r8
    mov \a5, %r9
    mov $\number, %eax
    syscall
.endm
.macro EXIT status
    SC 1, \status
    hlt
.endm
/* Encoding order; flags = LAHF in bits 15:8 and OF in bit 0. DF is a
 * separate signed stride. Restore arithmetic flags after computing it. */
.macro SNAP slot
    mov %rax, \slot+0(%rip)
    mov %rcx, \slot+8(%rip)
    mov %rdx, \slot+16(%rip)
    mov %rbx, \slot+24(%rip)
    mov %rsp, \slot+32(%rip)
    mov %rbp, \slot+40(%rip)
    mov %rsi, \slot+48(%rip)
    mov %rdi, \slot+56(%rip)
    mov %r8, \slot+64(%rip)
    mov %r9, \slot+72(%rip)
    mov %r10, \slot+80(%rip)
    mov %r11, \slot+88(%rip)
    mov %r12, \slot+96(%rip)
    mov %r13, \slot+104(%rip)
    mov %r14, \slot+112(%rip)
    mov %r15, \slot+120(%rip)
    lahf
    seto %al
    movzwq %ax, %rax
    mov %rax, \slot+128(%rip)
    lea df_probe(%rip), %rdi
    stosb
    lea df_probe(%rip), %rax
    sub %rax, %rdi
    mov %rdi, \slot+136(%rip)
    mov \slot+128(%rip), %rax
    add $0x7f, %al             /* OF iff the saved SETO byte was 1. */
    sahf
    mov \slot+56(%rip), %rdi
.endm
.section .sce_process_param, "a"
.balign 8
.quad 0x40
.long 0x4942524f
.long 1
.long 0
.fill 0x2c, 1, 0
.data
.balign 8
df_probe: .quad 0
.text
