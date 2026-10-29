/* SPDX-License-Identifier: BSD-2-Clause
 * Own ABI adapters place fixture data in the observer's sourced registers.
 * These are not extracted instructions or implementations of Sony functions.
 */
 .text
 .globl fixture_callback
fixture_callback: ret
 .globl fixture_public
fixture_public:
 push %rbx
 push %r15
 mov %rdi,%r15
 mov %esi,%eax
 mov $-64,%rbx
 .globl pn_fixture_read_enter
pn_fixture_read_enter: nop
 .globl pn_fixture_public_result
pn_fixture_public_result: nop
 pop %r15
 pop %rbx
 ret
 .globl fixture_gates
fixture_gates:
 push %rbx
 push %r14
 mov %rdi,%rbx
 mov %rsi,%r14
 .globl pn_fixture_input_gates
pn_fixture_input_gates: nop
 pop %r14
 pop %rbx
 ret
 .globl fixture_dispatch
fixture_dispatch:
 push %r15
 mov %rdi,%r15
 mov %esi,%ecx
 xor %edi,%edi
 mov $0x12,%esi
 mov $0x10000,%edx
 .globl pn_fixture_ps_dispatch
pn_fixture_ps_dispatch: nop
 pop %r15
 ret
 .globl fixture_managed
fixture_managed:
 push %r13
 mov %rdi,%r10
 mov %rsi,%r11
 mov %rdx,%rax
 mov %ecx,%edi
 mov %r10,%rsi
 mov %r11,%rdx
 mov %rax,%rcx
 mov %r8d,%r13d
 .globl pn_fixture_managed_enter
pn_fixture_managed_enter: nop
 .globl pn_fixture_managed_result
pn_fixture_managed_result: nop
 pop %r13
 ret
 .globl fixture_page
fixture_page:
 push %rbp
 mov %rsp,%rbp
 sub $96,%rsp
 push %rbx
 push %r14
 mov %rdi,%r14
 mov %ecx,%ebx
 mov 0(%rsi),%rax
 mov %rax,-80(%rbp)
 mov 8(%rsi),%rax
 mov %rax,-72(%rbp)
 mov 16(%rsi),%rax
 mov %rax,-64(%rbp)
 mov 24(%rsi),%eax
 mov %eax,-56(%rbp)
 mov (%rdx),%eax
 mov %eax,-52(%rbp)
 .globl pn_fixture_page_check
pn_fixture_page_check: nop
 mov -68(%rbp),%eax
 cmp $1,%eax
 sete %al
 movzbl %al,%eax
 .globl pn_fixture_page_type
pn_fixture_page_type: nop
 test %eax,%eax
 jz 1f
 cmpb $1,-52(%rbp)
 jne 1f
 .globl pn_fixture_page_accept
pn_fixture_page_accept: nop
1:
 pop %r14
 pop %rbx
 leave
 ret
 .globl pn_fixture_unused
pn_fixture_unused: nop
 ret
 .section .note.GNU-stack,"",@progbits
