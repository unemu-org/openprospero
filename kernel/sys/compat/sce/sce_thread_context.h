/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * 11.00 userspace context, op-mol.81. Only fields demonstrated by userspace
 * reads/writes are named. Unknown areas are zero, not native kernel padding.
 * See docs/research/t2-thread-suspend.md for the remaining ABI uncertainty.
 */
#ifndef _COMPAT_SCE_THREAD_CONTEXT_H_
#define _COMPAT_SCE_THREAD_CONTEXT_H_

#ifdef _KERNEL
#include <sys/types.h>
#else
#include <stdint.h>
#endif

struct sce_thread_context {
	uint32_t sigmask[4];
	uint8_t prefix[0x30];
	uint64_t onstack;
	uint64_t rdi, rsi, rdx, rcx, r8, r9, rax, rbx, rbp;
	uint64_t r10, r11, r12, r13, r14, r15;
	uint32_t trapno;
	uint16_t fs, gs;
	uint64_t addr;
	uint32_t flags;
	uint16_t es, ds;
	uint64_t err, rip, cs, rflags, rsp, ss;
	uint64_t len, fpformat, ownedfp;
	uint8_t fpstate[0x200];
	/* XSAVE extension / bases / trailing ucontext: not established by
	 * the inspected consumers. Signal-only assumptions about these opaque
	 * bytes belong in sce_signal_context.h, not this READ layout. */
	uint8_t tail[0x1e0];
};

_Static_assert(sizeof(struct sce_thread_context) == 0x500, "Sony ucontext");
_Static_assert(__builtin_offsetof(struct sce_thread_context, rdi) == 0x48,
    "Sony rdi");
_Static_assert(__builtin_offsetof(struct sce_thread_context, rbp) == 0x88,
    "Sony rbp");
_Static_assert(__builtin_offsetof(struct sce_thread_context, rip) == 0xe0,
    "Sony rip");
_Static_assert(__builtin_offsetof(struct sce_thread_context, rsp) == 0xf8,
    "Sony rsp");
_Static_assert(__builtin_offsetof(struct sce_thread_context, fpstate) == 0x120,
    "Sony FXSAVE");

#ifdef _KERNEL
struct thread;
struct xi_ctx;
/* Preparation may allocate; entry/leave commit under the caller's PROC_LOCK. */
void sce_thread_context_prepare(struct thread *);
int sce_thread_context_xi_enter_locked(struct thread *, const struct xi_ctx *);
void sce_thread_context_xi_leave_locked(struct thread *);
/* Current unready request identity, or zero. Never a wire/token sequence. */
uint64_t sce_thread_context_pending_locked(struct thread *);
/* Includes ready/held requests: completion must still wait for 633. */
bool sce_thread_context_service_locked(struct thread *);
int sce_thread_context_checkpoint(struct thread *, void *);
void sce_thread_context_exec(struct thread *);
void sce_thread_context_exit(struct thread *);
void sce_thread_context_syscall_enter(struct thread *);
void sce_thread_context_syscall_leave(struct thread *);
#endif
#endif
