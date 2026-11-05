/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis 632/633/634. Cooperative kernel/user-boundary suspension, not a
 * scheduler stop of a thread holding arbitrary kernel resources.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/osd.h>
#include <sys/proc.h>
#include <sys/queue.h>
#include <sys/refcount.h>
#include <sys/signalvar.h>
#include <sys/smp.h>
#include <sys/ucontext.h>
#include <machine/frame.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_thread_context.h>
#include <compat/orbis/orbis_proto.h>

MALLOC_DEFINE(M_SCE_SUSPEND, "sce_suspend", "Sony thread user context");

/* PROC_LOCK protects all but refs. A pending request pins both states, so
 * deferred reaping cannot free its sleep channel. Revalidate identity after
 * every sleep: neither a thread pointer nor a TID is a pin. The OSD
 * allocation is never inherited by fork or a new thread. */
struct sce_suspend_request;
LIST_HEAD(sce_suspend_requests, sce_suspend_request);
struct sce_suspend {
	u_int refs;
	bool suspended;
	bool ready;
	bool in_syscall;
	bool parked;
	bool in_ast;
	bool dead;
	struct sce_thread_context entry;
	struct sce_suspend_requests owned;
	struct sce_suspend_requests incoming;
	struct sce_thread_context context;
};
/* One admission to 632, including a request still awaiting acknowledgement.
 * The two lists own one reference; the waiting syscall owns another. Both
 * state pointers are reference counted, never borrowed thread/TID pointers. */
struct sce_suspend_request {
	LIST_ENTRY(sce_suspend_request) owner_link;
	LIST_ENTRY(sce_suspend_request) target_link;
	struct sce_suspend *owner, *target;
	u_int refs;
	bool active;
	int error;
};
static u_int sce_suspend_slot;

static bool
sce_suspend_exiting(struct proc *p)
{
	PROC_LOCK_ASSERT(p, MA_OWNED);
	return ((p->p_flag & (P_WEXIT | P_SINGLE_EXIT | P_ASYNC_EXIT)) != 0 ||
	    (p->p_flag2 & P2_WEXIT) != 0);
}

static void sce_suspend_release(void *);
static struct sce_suspend *sce_suspend_new(void);
static struct sce_suspend *sce_suspend_attach(struct thread *,
    struct sce_suspend **, void ***);
static void sce_suspend_context(struct thread *, struct sce_thread_context *);

/* Save on the target, before dispatch, including its own live FPU state.
 * A sleeper can later be acknowledged without reading its mutable kernel
 * frame remotely, waking it, or depending on a particular wait primitive.
 * Allocate once per Sony thread, before any syscall can block. */
void
sce_thread_context_syscall_enter(struct thread *td)
{
	struct sce_thread_context context;
	struct sce_suspend *st, *fresh = NULL;
	void **reserve = NULL;

	sce_suspend_context(td, &context);
	PROC_LOCK(td->td_proc);
	st = osd_thread_get(td, sce_suspend_slot);
	if (st == NULL) {
		PROC_UNLOCK(td->td_proc);
		fresh = sce_suspend_new();
		reserve = osd_reserve(sce_suspend_slot);
		PROC_LOCK(td->td_proc);
		st = sce_suspend_attach(td, &fresh, &reserve);
	}
	st->entry = context;
	bcopy(&td->td_sigmask, st->entry.sigmask, sizeof(st->entry.sigmask));
	st->in_syscall = true;
	/* A pending user-mode request may race this entry. Publish before any
	 * kernel wait/lock; do not rely on its scheduler state or another poll. */
	if (st->suspended && !st->ready) {
		st->context = st->entry;
		st->ready = true;
		wakeup(st);
	}
	PROC_UNLOCK(td->td_proc);
	if (reserve != NULL)
		osd_free_reserved(reserve);
	if (fresh != NULL)
		sce_suspend_release(fresh);
}

/* Runs after the native retval helper. Never translate errors or replay a
 * wait: even a completed syscall cannot return to user mode past our AST.
 * Keep a published entry snapshot immutable until resume. */
void
sce_thread_context_syscall_leave(struct thread *td)
{
	struct sce_suspend *st;

	/* kern_sigsuspend prepares EINTR through sv_set_syscall_retval while
	 * holding PROC_LOCK, before it waits. That is not syscall completion. */
	if (PROC_LOCKED(td->td_proc))
		return;
	PROC_LOCK(td->td_proc);
	st = osd_thread_get(td, sce_suspend_slot);
	if (st != NULL) {
		/* The return hook and admission serialize under PROC_LOCK. Cover
		 * a request racing completion before clearing the entry marker. */
		if (st->suspended && !st->ready) {
			st->context = st->entry;
			st->ready = true;
			wakeup(st);
		}
		st->in_syscall = false;
	}
	PROC_UNLOCK(td->td_proc);
}

static void
sce_suspend_release(void *value)
{
	struct sce_suspend *st = value;

	if (refcount_release(&st->refs)) {
		KASSERT(LIST_EMPTY(&st->owned) && LIST_EMPTY(&st->incoming),
		    ("reaping Sony suspend state with requests"));
		free(st, M_SCE_SUSPEND);
	}
}

static void
sce_suspend_request_release(struct sce_suspend_request *req)
{
	if (refcount_release(&req->refs)) {
		sce_suspend_release(req->owner);
		sce_suspend_release(req->target);
		free(req, M_SCE_SUSPEND);
	}
}

/* PROC_LOCK is held. Keep a pending waiter's request alive after removing
 * it from both lists, including early resume, owner exit and target exit. */
static void
sce_suspend_cancel(struct sce_suspend_request *req, int error)
{
	struct sce_suspend *st;

	if (!req->active)
		return;
	st = req->target;
	LIST_REMOVE(req, owner_link);
	LIST_REMOVE(req, target_link);
	req->active = false;
	req->error = error;
	KASSERT(st->suspended && LIST_EMPTY(&st->incoming),
	    ("Sony suspend request is not exclusive"));
	st->suspended = false;
	st->ready = false;
	st->parked = false;
	wakeup(st);
	sce_suspend_request_release(req);
}

static void
sce_suspend_clear(struct sce_suspend *st)
{
	st->dead = true;
	st->parked = false;
	st->ready = false;
	while (!LIST_EMPTY(&st->owned))
		sce_suspend_cancel(LIST_FIRST(&st->owned), ECANCELED);
	while (!LIST_EMPTY(&st->incoming))
		sce_suspend_cancel(LIST_FIRST(&st->incoming), ESRCH);
	wakeup(st);
}

/* sv_ontdexit runs before TID removal, under PROC_LOCK, both for thr_exit
 * and SINGLE_EXIT. Reaping is too late to release another live thread. */
void
sce_thread_context_exit(struct thread *td)
{
	struct sce_suspend *st;

	PROC_LOCK_ASSERT(td->td_proc, MA_OWNED);
	st = osd_thread_get(td, sce_suspend_slot);
	if (st != NULL)
		sce_suspend_clear(st);
}

void
sce_thread_context_exec(struct thread *td)
{
	PROC_LOCK(td->td_proc);
	sce_thread_context_exit(td);
	thread_lock(td);
	ast_unsched_locked(td, TDA_MOD3);
	thread_unlock(td);
	osd_thread_del(td, sce_suspend_slot);
	PROC_UNLOCK(td->td_proc);
}

static void
sce_suspend_context(struct thread *td, struct sce_thread_context *uc)
{
	mcontext_t mc;

	bzero(uc, sizeof(*uc));
	bzero(&mc, sizeof(mc));
#if defined(SCE_HOST_AMD64)
	/* Called only by the target at syscall entry or AST, without PROC_LOCK.
	 * Saves the target's live FPU and user bases, never the caller's. */
	(void)get_mcontext(td, &mc, 0);
#define REG(n) uc->n = mc.mc_##n
	REG(onstack);
	REG(rdi); REG(rsi); REG(rdx); REG(rcx); REG(r8); REG(r9);
	REG(rax); REG(rbx); REG(rbp); REG(r10); REG(r11);
	REG(r12); REG(r13); REG(r14); REG(r15);
	REG(fs); REG(gs); REG(es); REG(ds);
	REG(rip); REG(cs); REG(rflags); REG(rsp); REG(ss);
	REG(fpformat); REG(ownedfp);
#undef REG
	/* As get_mcontext does, leave trap diagnostics zero. Fast syscall
	 * entry does not initialize tf_trapno/tf_addr; they are not user GPRs. */
	/* Do not advertise native flags for unimplemented Sony bases/XSAVE. */
	uc->len = 0x480;
	bcopy(mc.mc_fpstate, uc->fpstate, sizeof(uc->fpstate));
#elif defined(__aarch64__)
	/* No Sony thread runs on arm64 before XI (S32 M4): both callers, the
	 * Orbis syscall entry and the MOD3 AST, act only for p_sysent ==
	 * sce_exec_sysvec, which stays NULL. Never return a zeroed context. */
	panic("%s: no x86-64 guest context before XI (S32 M4)", __func__);
#else
#error "sce_thread_suspend.c: unsupported architecture"
#endif
}

static void
sce_suspend_ast(struct thread *td, int asts __unused)
{
	struct sce_thread_context context;
	struct sce_suspend *st;
	struct proc *p;
	int error;

	p = td->td_proc;
	PROC_LOCK(p);
	st = osd_thread_get(td, sce_suspend_slot);
	if (st == NULL || !st->suspended || p->p_sysent != sce_exec_sysvec) {
		PROC_UNLOCK(p);
		return;
	}
	PROC_UNLOCK(p);
	sce_suspend_context(td, &context);
	PROC_LOCK(p);
	st->in_ast = true;
	/* Only this thread can exec/delete its slot; the OSD reference is
	 * valid for this entire callback, including native stop checks. */
	while (st->suspended) {
		/* Participate in fork/exec/exit and process signal/debugger
		 * stops. In particular, SINGLE_EXIT may never return. */
		st->parked = false;
		thread_suspend_check(0);
		if (sce_suspend_exiting(p)) {
			sce_suspend_clear(st);
			if ((p->p_flag & P_ASYNC_EXIT) != 0)
				ast_sched(td, TDA_ASYNC_EXIT);
			break;
		}
		if (!st->ready) {
			st->context = context;
			bcopy(&td->td_sigmask, st->context.sigmask,
			    sizeof(st->context.sigmask));
			st->ready = true;
		}
		st->parked = true;
		wakeup(st);
		error = msleep(st, &p->p_mtx, PWAIT | PCATCH, "sceuctx",
		    MAX(1, hz / 10));
		if (error == EINTR || error == ERESTART) {
			/* Re-enter the AST loop without executing userspace. Native
			 * signal AST runs before MOD3, so SIGKILL/handlers are not
			 * swallowed and a handler cannot execute until resume. */
			st->parked = false;
			st->in_ast = false;
			wakeup(st);
			/* Never requeue our park ahead of native single-thread
			 * exit or the later ASYNC_EXIT AST. */
			thread_suspend_check(0);
			if (sce_suspend_exiting(p)) {
				sce_suspend_clear(st);
				if ((p->p_flag & P_ASYNC_EXIT) != 0)
					ast_sched(td, TDA_ASYNC_EXIT);
			} else
				ast_sched(td, TDA_MOD3);
			PROC_UNLOCK(p);
			return;
		}
	}
	st->parked = false;
	st->in_ast = false;
	wakeup(st);
	PROC_UNLOCK(p);
	/* No set_mcontext: the original user frame and FPU state were never
	 * changed. Resume continues that frame with the original syscall result. */
}

static void
sce_suspend_init(void *arg __unused)
{
	sce_suspend_slot = osd_thread_register(sce_suspend_release);
	ast_register(TDA_MOD3, ASTR_ASTF_REQUIRED, 0, sce_suspend_ast);
}
SYSINIT(sce_suspend, SI_SUB_EXEC, SI_ORDER_FIRST, sce_suspend_init, NULL);

static void
sce_suspend_fini(void *arg __unused)
{
	/* imgact_sce's unload gate refuses while any Sony process exists.
	 * Only our Sony threads receive this AST, so none can be in it now. */
	ast_deregister(TDA_MOD3);
	osd_thread_deregister(sce_suspend_slot);
}
SYSUNINIT(sce_suspend, SI_SUB_EXEC, SI_ORDER_FIRST, sce_suspend_fini, NULL);

static struct thread *
sce_suspend_find(struct proc *p, long tid)
{
	struct thread *target;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	if (tid <= 0 || p->p_sysent != sce_exec_sysvec ||
	    (p->p_flag & P_WEXIT) != 0 || (p->p_flag2 & P2_WEXIT) != 0)
		return (NULL);
	FOREACH_THREAD_IN_PROC(p, target) {
		if (target->td_tid == tid)
			return (target);
	}
	return (NULL);
}

/* PROC_LOCK then thread_lock. A published entry is immutable throughout
 * the syscall, including running/enqueuing/yielding kernel continuations.
 * We gate only user return, never the kernel continuation. Requiring
 * TDS_INHIBITED here misses those transitions and adds 100 ms polls.
 * Admission/entry/return share PROC_LOCK; schedule AST before acknowledging
 * so no target can cross back to userspace with the request still active. */
static void
sce_suspend_kick(struct thread *target, struct sce_suspend *st)
{
	thread_lock(target);
	ast_sched_locked(target, TDA_MOD3);
	if (!st->ready && st->in_syscall) {
		st->context = st->entry;
		st->ready = true;
	}
#ifdef SMP
	if (TD_IS_RUNNING(target))
		forward_signal(target);
#endif
	thread_unlock(target);
}

static struct sce_suspend *
sce_suspend_new(void)
{
	struct sce_suspend *st;

	st = malloc(sizeof(*st), M_SCE_SUSPEND, M_WAITOK | M_ZERO);
	refcount_init(&st->refs, 1);
	LIST_INIT(&st->owned);
	LIST_INIT(&st->incoming);
	return (st);
}

static struct sce_suspend *
sce_suspend_attach(struct thread *td, struct sce_suspend **fresh, void ***reserve)
{
	struct sce_suspend *st;

	st = osd_thread_get(td, sce_suspend_slot);
	if (st == NULL) {
		st = *fresh;
		osd_thread_set_reserved(td, sce_suspend_slot, *reserve, st);
		*fresh = NULL;
		*reserve = NULL;
	}
	return (st);
}

int
sys_orbis_thr_suspend_ucontext(struct thread *td,
    struct orbis_thr_suspend_ucontext_args *uap)
{
	struct sce_suspend *fresh[2], *st, *owner;
	struct sce_suspend_request *req;
	struct thread *target;
	struct proc *p;
	void **reserve[2];
	int error, i;

	if (uap->tid == td->td_tid)
		return (EDEADLK); /* MEASURED: t2_thread_suspend cases 11/12 */
	for (i = 0; i < 2; i++) {
		fresh[i] = sce_suspend_new();
		reserve[i] = osd_reserve(sce_suspend_slot);
	}
	req = malloc(sizeof(*req), M_SCE_SUSPEND, M_WAITOK | M_ZERO);
	p = td->td_proc;
	PROC_LOCK(p);
	target = sce_suspend_find(p, uap->tid);
	error = ESRCH;
	if (target == NULL || sce_suspend_exiting(p))
		goto out;
	st = sce_suspend_attach(target, &fresh[0], &reserve[0]);
	if (st->dead)
		goto out;
	/* MEASURED: the stop is exclusive, not counted (retail cases 1-10).
	 * Reserve it even while 632 is waiting for its first acknowledgement. */
	error = EINVAL;
	if (st->suspended)
		goto out;
	owner = sce_suspend_attach(td, &fresh[1], &reserve[1]);
	error = ESRCH;
	if (owner->dead)
		goto out;
	req->owner = owner;
	req->target = st;
	req->active = true;
	refcount_init(&req->refs, 2); /* lists plus this waiting syscall */
	refcount_acquire(&owner->refs);
	refcount_acquire(&st->refs);
	LIST_INSERT_HEAD(&owner->owned, req, owner_link);
	LIST_INSERT_HEAD(&st->incoming, req, target_link);
	st->suspended = true;
	st->ready = false;
	st->parked = false;
	error = 0;
	for (;;) {
		target = sce_suspend_find(p, uap->tid);
		if (target == NULL || st->dead ||
		    osd_thread_get(target, sce_suspend_slot) != st) {
			error = ESRCH;
			break;
		}
		if (!req->active) {
			error = req->error;
			break;
		}
		/* A syscall waiter must unwind before the native boundary
		 * stop. Do not hide SINGLE_EXIT behind repeated timed sleeps. */
		if (sce_suspend_exiting(p) || thread_suspend_check_needed()) {
			error = sce_suspend_exiting(p) ? EINTR : ERESTART;
			break;
		}
		if (error != 0 || st->ready)
			break;
		sce_suspend_kick(target, st);
		if (st->ready)
			break;
		error = msleep(st, &p->p_mtx, PWAIT | PCATCH, "scesusp",
		    MAX(1, hz / 10));
		if (error == EWOULDBLOCK)
			error = 0;
	}
	if (error != 0)
		sce_suspend_cancel(req, error);
	sce_suspend_request_release(req);
	req = NULL;
out:
	PROC_UNLOCK(p);
	for (i = 0; i < 2; i++) {
		if (reserve[i] != NULL)
			osd_free_reserved(reserve[i]);
		if (fresh[i] != NULL)
			sce_suspend_release(fresh[i]);
	}
	if (req != NULL)
		free(req, M_SCE_SUSPEND);
	return (error);
}

int
sys_orbis_thr_resume_ucontext(struct thread *td,
    struct orbis_thr_resume_ucontext_args *uap)
{
	struct sce_suspend *st;
	struct thread *target;
	struct proc *p;
	int error;

	p = td->td_proc;
	PROC_LOCK(p);
	target = sce_suspend_find(p, uap->tid);
	error = ESRCH;
	if (target != NULL) {
		st = osd_thread_get(target, sce_suspend_slot);
		error = EINVAL; /* MEASURED: running and second resume */
		if (st != NULL && st->suspended) {
			/* Exactly one incoming request, regardless of the resumer.
			 * Cross-thread resume remains an unmeasured ABI policy. */
			sce_suspend_cancel(LIST_FIRST(&st->incoming), ECANCELED);
			error = 0;
		}
	}
	PROC_UNLOCK(p);
	return (error);
}

int
sys_orbis_thr_get_ucontext(struct thread *td,
    struct orbis_thr_get_ucontext_args *uap)
{
	struct sce_thread_context context;
	struct sce_suspend *st;
	struct thread *target;
	struct proc *p;
	int error;

	p = td->td_proc;
	PROC_LOCK(p);
	target = sce_suspend_find(p, uap->tid);
	error = ESRCH;
	if (target != NULL) {
		st = osd_thread_get(target, sce_suspend_slot);
		error = EINVAL;
		if (st != NULL && st->suspended && st->ready) {
			context = st->context;
			error = 0;
		}
	}
	PROC_UNLOCK(p);
	if (error == 0)
		error = copyout(&context, uap->context, sizeof(context));
	return (error);
}
