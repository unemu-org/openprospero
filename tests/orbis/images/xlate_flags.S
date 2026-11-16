/* S32 M2t-1: our own PUSHF/POPF/IRET oracle, intentionally using the stack.
 * Translated IRET assumes A seeds the native CS/SS pair. */
#include "xlate_common.inc"
.macro FLAGS image, offset
    mov $\image, %eax
    push %rax
    popfq
    pushfq
    pop %rax
    mov %rax, records+\offset(%rip)
.endm
.text
.globl _start
.type _start,@function
_start:
    and $-16, %rsp            /* All accesses while AC is set are aligned. */
    xor %eax, %eax
    pushfq
    pop %rax
    mov %rax, records(%rip)
    FLAGS 0x200246, 8         /* Set ID. */
    FLAGS 0x246, 16           /* Clear ID. */
    FLAGS 0x40246, 24         /* Set AC. */
    FLAGS 0x246, 32           /* Clear AC. */
    FLAGS 0x46, 40            /* IOPL 0 must preserve IF=1. */
    lea -128(%rsp), %r12      /* Restore a different RSP, below the frame. */
    mov $0, %edx
    mov %ss, %dx
    push %rdx
    push %r12
    /* User-writable ID, DF and arithmetic flags differ from current 0x246.
     * Keep IF=1 and IOPL=0, as native CPL 3 requires. No TF or AC. */
    push $0x200ed7
    mov %cs, %dx
    push %rdx
    lea after_iret(%rip), %rax
    push %rax
    iretq
    EXIT $1                  /* An omitted IRET must not reach the target. */
after_iret:
    pushfq                   /* Capture before any flag-changing checks. */
    pop %rax
    mov %rax, records+80(%rip)
    cld
    xor %eax, %eax
    cmp %r12, %rsp
    sete %al
    mov %rax, records+72(%rip) /* RET reaches here with the wrong RSP/flags. */
    mov $0, %eax
    mov %cs, %ax
    mov %rax, records+48(%rip)
    mov %ss, %ax
    mov %rax, records+56(%rip)
    movq $0x4f50, records+64(%rip)
    lea records(%rip), %rsi
    SC 4, $1, %rsi, $88
    EXIT $0
.size _start,.-_start
.data
.balign 8
records: .zero 88
