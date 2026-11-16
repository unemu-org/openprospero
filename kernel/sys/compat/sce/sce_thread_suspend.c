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
#include <sys/sdt.h>
#include <sys/signalvar.h>
#include <sys/smp.h>
#include <sys/ucontext.h>
#include <machine/frame.h>
#include <machine/atomic.h>
#if defined(__amd64__)
#include <x86/x86_var.h>
#endif

#include <compat/sce/sce.h>
#include <compat/sce/sce_xi.h>
#include <compat/sce/sce_xi_md.h>
#if defined(SCE_HOST_AMD64) || defined(SCE_HOST_ARM64)
#include <compat/sce/sce_xi_signal_lifecycle.h>
#endif
#include <compat/sce/sce_thread_context.h>
#define SCE_SIGNAL_XI_ADAPTER 1
#include <compat/sce/sce_signal_context.h>
#include <compat/orbis/orbis_proto.h>

MALLOC_DEFINE(M_SCE_SUSPEND, "sce_suspend", "Sony thread user context");
/* Private observer hooks, not XI wire operations. Snapshot pointers refer to
 * kernel-owned copies and are valid only during the probe. Raw captures stay
 * in the supervisor's private evidence store. */
SDT_PROVIDER_DECLARE(sce);
SDT_PROBE_DEFINE5(sce, suspend, , admit, "uint64_t", "lwpid_t", "lwpid_t",
    "uint64_t", "uint64_t");
SDT_PROBE_DEFINE3(sce, suspend, , entry, "lwpid_t", "uint64_t",
    "struct sce_thread_context *");
SDT_PROBE_DEFINE3(sce, suspend, , leave, "lwpid_t", "uint64_t", "int");
SDT_PROBE_DEFINE5(sce, suspend, , ready, "uint64_t", "lwpid_t", "uint64_t",
    "int", "struct sce_thread_context *");
SDT_PROBE_DEFINE3(sce, suspend, , cancel, "uint64_t", "lwpid_t", "int");
SDT_PROBE_DEFINE3(sce, suspend, , resume, "uint64_t", "lwpid_t", "lwpid_t");
SDT_PROBE_DEFINE4(sce, suspend, , checkpoint__enter, "lwpid_t", "uint64_t",
    "uint64_t", "int");
SDT_PROBE_DEFINE4(sce, suspend, , checkpoint__return, "lwpid_t", "uint64_t",
    "uint64_t", "int");
SDT_PROBE_DEFINE5(sce, suspend, , copyout, "uint64_t", "lwpid_t", "lwpid_t",
    "int", "struct sce_thread_context *");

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
	uint64_t entry_epoch;
	enum { SCE_SUSPEND_NONE, SCE_SUSPEND_ENTRY,
	    SCE_SUSPEND_CHECKPOINT, SCE_SUSPEND_NATIVE } source;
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
	uint64_t generation, owner_epoch, target_epoch;
	lwpid_t owner_tid, target_tid;
};
static u_int sce_suspend_slot;
/* Global monotonic identities are also unique within each process. Saturate
 * instead of wrapping, including across OSD destruction or TID reuse. */
static volatile uint64_t sce_suspend_generation;

static uint64_t
sce_suspend_next_generation(void)
{
	uint64_t previous;

	previous = atomic_load_acq_64(&sce_suspend_generation);
	do {
		if (previous == UINT64_MAX)
			return (0);
	} while (!atomic_fcmpset_64(&sce_suspend_generation, &previous,
	    previous + 1));
	return (previous + 1);
}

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

static void
sce_suspend_ready_probe(struct sce_suspend *st)
{
	struct sce_suspend_request *req __unused = LIST_FIRST(&st->incoming);

	SDT_PROBE5(sce, suspend, , ready, req->generation, req->target_tid,
	    req->target_epoch, st->source, &st->context);
}

void
sce_thread_context_prepare(struct thread *td)
{
	struct sce_suspend *fresh;
	void **reserve;

	PROC_LOCK(td->td_proc);
	if (osd_thread_get(td, sce_suspend_slot) != NULL) {
		PROC_UNLOCK(td->td_proc);
		return;
	}
	PROC_UNLOCK(td->td_proc);
	fresh = sce_suspend_new();
	reserve = osd_reserve(sce_suspend_slot);
	PROC_LOCK(td->td_proc);
	(void)sce_suspend_attach(td, &fresh, &reserve);
	PROC_UNLOCK(td->td_proc);
	if (reserve != NULL)
		osd_free_reserved(reserve);
	if (fresh != NULL)
		sce_suspend_release(fresh);
}

/* No native frame, FPU, user pointer, or signal-only opaque extension. The
 * original entry is already normalized by XI; checkpoint normalizes its own
 * local copy. The canonical materialized FP ownership is PCB (C4). */
static void
sce_suspend_xi_context(const struct xi_ctx *c, struct sce_thread_context *uc)
{
	bzero(uc, sizeof(*uc));
#define GPR(n, i) uc->n = c->xc_gpr[i]
	GPR(rax, 0); GPR(rcx, 1); GPR(rdx, 2); GPR(rbx, 3);
	GPR(rsp, 4); GPR(rbp, 5); GPR(rsi, 6); GPR(rdi, 7);
	GPR(r8, 8); GPR(r9, 9); GPR(r10, 10); GPR(r11, 11);
	GPR(r12, 12); GPR(r13, 13); GPR(r14, 14); GPR(r15, 15);
#undef GPR
	uc->rip = c->xc_rip;
	uc->rflags = c->xc_rflags;
	uc->cs = c->xc_cs;
	uc->ss = c->xc_ss;
	uc->ds = c->xc_ds;
	uc->es = c->xc_es;
	uc->fs = c->xc_fs;
	uc->gs = c->xc_gs;
	uc->len = 0x480;
	uc->fpformat = 0x10002;
	uc->ownedfp = 0x20002;
	bcopy(c->xc_fx, uc->fpstate, sizeof(uc->fpstate));
}

static void
sce_suspend_entry_ready(struct sce_suspend *st, bool translated)
{
	if (st->suspended && !st->ready && st->in_syscall) {
		st->context = st->entry;
		st->source = translated ? SCE_SUSPEND_ENTRY : SCE_SUSPEND_NATIVE;
		st->ready = true;
		sce_suspend_ready_probe(st);
		wakeup(st);
	}
}

int
sce_thread_context_xi_enter_locked(struct thread *td, const struct xi_ctx *ctx)
{
	struct sce_suspend *st;
	uint64_t epoch;

	PROC_LOCK_ASSERT(td->td_proc, MA_OWNED);
	st = osd_thread_get(td, sce_suspend_slot);
	epoch = sce_thread_xi_epoch_locked(td);
	if (st == NULL || st->dead || epoch == 0)
		return (EPROTO);
	sce_suspend_xi_context(ctx, &st->entry);
	bcopy(&td->td_sigmask, st->entry.sigmask, sizeof(st->entry.sigmask));
	st->entry.onstack = sce_thread_xi_onstack_locked(td, st->entry.rsp);
	st->entry_epoch = epoch;
	st->in_syscall = true;
	SDT_PROBE3(sce, suspend, , entry, td->td_tid, epoch, &st->entry);
	(void)sce_thread_context_pending_locked(td);
	sce_suspend_entry_ready(st, true);
	return (0);
}

void
sce_thread_context_xi_leave_locked(struct thread *td)
{
	struct sce_suspend *st;

	PROC_LOCK_ASSERT(td->td_proc, MA_OWNED);
	st = osd_thread_get(td, sce_suspend_slot);
	if (st != NULL) {
		(void)sce_thread_context_pending_locked(td);
		if (st->entry_epoch == sce_thread_xi_epoch_locked(td))
			sce_suspend_entry_ready(st, true);
		st->in_syscall = false;
		SDT_PROBE3(sce, suspend, , leave, td->td_tid,
		    sce_thread_xi_epoch_locked(td), 0);
	}
}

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
	sce_suspend_entry_ready(st, false);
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
		sce_suspend_entry_ready(st, false);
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
	st->source = SCE_SUSPEND_NONE;
	st->parked = false;
	SDT_PROBE3(sce, suspend, , cancel, req->generation, req->target_tid, error);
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

/* A state pin is not a registration pin. Validate both adopted epochs and
 * OSD identities without retaining borrowed thread or registration pointers. */
static int
sce_suspend_request_check(struct proc *p, struct sce_suspend_request *req)
{
	struct thread *td;
	bool owner = false, target = false;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	if (req->target_epoch == 0)
		return (0); /* native */
	FOREACH_THREAD_IN_PROC(p, td) {
		if (osd_thread_get(td, sce_suspend_slot) == req->owner &&
		    sce_thread_xi_epoch_locked(td) == req->owner_epoch)
			owner = true;
		if (osd_thread_get(td, sce_suspend_slot) == req->target &&
		    sce_thread_xi_epoch_locked(td) == req->target_epoch)
			target = true;
	}
	return (!target ? ESRCH : !owner ? ECANCELED : 0);
}

uint64_t
sce_thread_context_pending_locked(struct thread *td)
{
	struct sce_suspend *st;
	struct sce_suspend_request *req;
	int error;

	PROC_LOCK_ASSERT(td->td_proc, MA_OWNED);
	st = osd_thread_get(td, sce_suspend_slot);
	if (st == NULL || st->dead || !st->suspended)
		return (0);
	req = LIST_FIRST(&st->incoming);
	error = sce_suspend_request_check(td->td_proc, req);
	if (error != 0) {
		sce_suspend_cancel(req, error);
		return (0);
	}
	return (!st->ready ? req->generation : 0);
}

/* Unlike the notification identity, service includes an already-ready hold.
 * Called after XI leave has cleared in_syscall, under the admission lock. A
 * later admission cannot borrow that completed entry to become ready. */
bool
sce_thread_context_service_locked(struct thread *td)
{
	struct sce_suspend *st;

	PROC_LOCK_ASSERT(td->td_proc, MA_OWNED);
	(void)sce_thread_context_pending_locked(td); /* cancel revoked identities */
	st = osd_thread_get(td, sce_suspend_slot);
	return (st != NULL && !st->dead && st->suspended);
}

/* CHECKPOINT observes an owned image; it never authorizes a restore. In
 * particular a fault-boundary PC/SP may be noncanonical or excluded. Only
 * the publication envelope is checked here; resume validators stay strict. */
int
sce_thread_context_checkpoint(struct thread *td, void *args __unused)
{
	struct xi_ctx image;
	struct sce_thread_context context;
	struct sce_suspend *st;
	struct sce_suspend_request *req;
	struct proc *p = td->td_proc;
	uint64_t address, epoch, current_address, current_epoch;
	uint64_t generation __unused = 0;
	bool completion;
	int error;
#if defined(SCE_HOST_AMD64) || defined(SCE_HOST_ARM64)
	struct sce_signal_xi_policy policy = { .mxcsr_mask = XI_X86_MXCSR_MASK };
#endif

	PROC_LOCK(p);
	if (!sce_xi_translated(p) ||
	    !sce_thread_xi_checkpoint_locked(td, &address, &epoch)) {
		PROC_UNLOCK(p);
		return (EPROTO);
	}
	PROC_UNLOCK(p);
	error = copyin((void *)(uintptr_t)address, &image, sizeof(image));
	if (error != 0)
		return (error);
	/* R also checkpoints a returned call BEFORE importing its completion.
	 * Observe that mailbox without changing it. The original632 entry, if
	 * already frozen, remains authoritative throughout lifecycle service. */
	completion = image.xc_ret == XI_RET_CONTEXT ||
	    image.xc_ret == (XI_RET_CONTEXT | XI_RET_RESTART);
	if (image.xc_size != sizeof(image) || image.xc_flags != XI_CTX_FP ||
	    (!completion && (image.xc_ret != 0 ||
	    image.xc_state_kind != XI_STATE_ASYNC || image.xc_aux[0] != 0 ||
	    image.xc_aux[1] != 0)) || (completion &&
	    (image.xc_state_kind != XI_STATE_SYSCALL &&
	    image.xc_state_kind != XI_STATE_ASYNC)) || image.xc_pad0 != 0 ||
	    image.xc_reserved != 0 ||
	    (image.xc_mc_flags & ~XI_GUEST_MC_FLAGS_MASK) != 0 ||
	    (image.xc_xstate_bv & ~XI_GUEST_XSTATE_MASK) != 0)
		return (EINVAL);
#if defined(SCE_HOST_AMD64) || defined(SCE_HOST_ARM64)
	sce_signal_xi_fp_normalize(&image, &policy);
#endif
	sce_suspend_xi_context(&image, &context);
	PROC_LOCK(p);
	/* Current-thread OSD owns st throughout the wait. Only this thread can
	 * exec/delete it; native exit clears requests before deferred reaping.
	 * No extra ref may leak if thread_suspend_check exits without returning. */
	st = osd_thread_get(td, sce_suspend_slot);
	error = 0;
	for (;;) {
		if (sce_suspend_exiting(p)) {
			if (st != NULL)
				sce_suspend_clear(st);
			if ((p->p_flag & P_ASYNC_EXIT) != 0)
				ast_sched(td, TDA_ASYNC_EXIT);
			error = EINTR;
			break;
		}
		if (!sce_thread_xi_checkpoint_locked(td, &current_address,
		    &current_epoch) || current_epoch != epoch ||
		    current_address != address || (st != NULL && st->dead)) {
			error = EPROTO;
			break;
		}
		/* A safe boundary owns no translator guards. Participate in native
		 * debugger/stop/exit handling even when there is no guest request. */
		thread_suspend_check(0);
		st = osd_thread_get(td, sce_suspend_slot);
		if (sce_suspend_exiting(p)) {
			if (st != NULL)
				sce_suspend_clear(st);
			if ((p->p_flag & P_ASYNC_EXIT) != 0)
				ast_sched(td, TDA_ASYNC_EXIT);
			error = EINTR;
			break;
		}
		/* A native stop drops PROC; revalidate after returning from it. */
		if (!sce_thread_xi_checkpoint_locked(td, &current_address,
		    &current_epoch) || current_epoch != epoch ||
		    current_address != address || (st != NULL && st->dead)) {
			error = EPROTO;
			break;
		}
#if defined(SCE_HOST_AMD64) || defined(SCE_HOST_ARM64)
		/* Host-only lifecycle service must escape an existing 632 wait.
		 * Never cancel its request or replace an already frozen 634. */
		if (sce_xi_signal_lifecycle_service_locked(td) != 0) {
			error = EINTR;
			break;
		}
#endif
		if (st == NULL || !st->suspended)
			break; /* never preload readiness for a future request */
		req = LIST_FIRST(&st->incoming);
		generation = req->generation;
		SDT_PROBE4(sce, suspend, , checkpoint__enter, td->td_tid, epoch,
		    generation, 0); /* accepted boundary, before readiness/wait */
		error = sce_suspend_request_check(p, req);
		if (error != 0) {
			sce_suspend_cancel(req, error);
			error = 0;
			break;
		}
		if (!st->ready) {
			st->context = context;
			bcopy(&td->td_sigmask, st->context.sigmask,
			    sizeof(st->context.sigmask));
			st->context.onstack = sce_thread_xi_onstack_locked(td,
			    context.rsp);
			st->source = SCE_SUSPEND_CHECKPOINT;
			st->ready = true;
			sce_suspend_ready_probe(st);
			wakeup(st);
		}
		st->parked = true;
		error = msleep(st, &p->p_mtx, PWAIT | PCATCH, "scexickp",
		    MAX(1, hz / 10));
		st->parked = false;
		if (error == EINTR || error == ERESTART) {
			/* Preserve this stop. Native AST admission runs before R retries
			 * the checkpoint, with no guest instruction in between. */
			error = EINTR;
			break;
		}
		error = 0; /* timeouts and spurious wakes recheck current identity */
	}
	SDT_PROBE4(sce, suspend, , checkpoint__return, td->td_tid, epoch,
	    generation, error);
	PROC_UNLOCK(p);
	if (error == 0)
		td->td_retval[0] = td->td_retval[1] = 0;
	return (error);
}

#if defined(SCE_HOST_AMD64) || defined(SCE_HOST_ARM64)
void
sce_thread_context_lifecycle_kick_locked(struct thread *td)
{
	struct sce_suspend *st;

	PROC_LOCK_ASSERT(td->td_proc, MA_OWNED);
	st = osd_thread_get(td, sce_suspend_slot);
	if (st != NULL)
		wakeup(st); /* CHECKPOINT service, never a real guest wait abort */
	thread_lock(td);
	ast_sched_locked(td, TDA_MOD3);
#ifdef SMP
	if (TD_IS_RUNNING(td))
		forward_signal(td);
#endif
	thread_unlock(td);
}
#endif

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
#if defined(SCE_HOST_AMD64)
	mcontext_t mc;
#endif

	bzero(uc, sizeof(*uc));
#if defined(SCE_HOST_AMD64)
	bzero(&mc, sizeof(mc));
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
	/* Translated callers freeze XI at entry/CHECKPOINT, never here. */
	PROC_LOCK(td->td_proc);
	sce_xi_signal_fatal(td, "XI_ARM64_NATIVE_SNAPSHOT");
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
	/* Never capture/park translated host state, even when SIG just built
	 * a host token earlier in this same AST pass. N handles coalescing. */
	if (sce_xi_translated(p)) {
#if defined(SCE_HOST_AMD64) || defined(SCE_HOST_ARM64)
		sce_xi_suspend_notify(td);
#endif
		return;
	}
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
			st->source = SCE_SUSPEND_NATIVE;
			sce_suspend_ready_probe(st);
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
			return (!sce_xi_translated(p) ||
			    sce_thread_xi_epoch_locked(target) != 0 ? target : NULL);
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
	bool translated = sce_xi_translated(target->td_proc);

	if (!translated || st->entry_epoch == sce_thread_xi_epoch_locked(target))
		sce_suspend_entry_ready(st, translated);
	/* A tagged entry already gates guest execution through mandatory
	 * checkpoint participation. Do not notify or disturb its real wait. */
	if (translated && st->ready)
		return;
	thread_lock(target);
	ast_sched_locked(target, TDA_MOD3);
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

	if (uap->tid == td->td_tid) {
		if (sce_xi_translated(td->td_proc)) {
			PROC_LOCK(td->td_proc);
			error = sce_thread_xi_epoch_locked(td) == 0 ? ESRCH : EDEADLK;
			PROC_UNLOCK(td->td_proc);
			return (error);
		}
		return (EDEADLK); /* MEASURED: t2_thread_suspend cases 11/12 */
	}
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
	if (sce_xi_translated(p)) {
		req->owner_epoch = sce_thread_xi_epoch_locked(td);
		req->target_epoch = sce_thread_xi_epoch_locked(target);
		if (req->owner_epoch == 0 || req->target_epoch == 0)
			goto out;
	}
	req->generation = sce_suspend_next_generation();
	if (req->generation == 0) {
		error = EOVERFLOW;
		goto out;
	}
	req->owner = owner;
	req->target = st;
	req->owner_tid = td->td_tid;
	req->target_tid = target->td_tid;
	req->active = true;
	refcount_init(&req->refs, 2); /* lists plus this waiting syscall */
	refcount_acquire(&owner->refs);
	refcount_acquire(&st->refs);
	LIST_INSERT_HEAD(&owner->owned, req, owner_link);
	LIST_INSERT_HEAD(&st->incoming, req, target_link);
	st->suspended = true;
	st->ready = false;
	st->source = SCE_SUSPEND_NONE;
	st->parked = false;
	SDT_PROBE5(sce, suspend, , admit, req->generation, req->owner_tid,
	    req->target_tid, req->owner_epoch, req->target_epoch);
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
		i = sce_suspend_request_check(p, req);
		if (i != 0) {
			error = i;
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
			error = sce_suspend_request_check(p, LIST_FIRST(&st->incoming));
			if (error != 0) {
				sce_suspend_cancel(LIST_FIRST(&st->incoming), error);
				goto out;
			}
			/* Exactly one incoming request, regardless of the resumer.
			 * Cross-thread resume remains an unmeasured ABI policy. */
			SDT_PROBE3(sce, suspend, , resume,
			    LIST_FIRST(&st->incoming)->generation, target->td_tid, td->td_tid);
			sce_suspend_cancel(LIST_FIRST(&st->incoming), ECANCELED);
			error = 0;
		}
	}
out:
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
	uint64_t generation __unused = 0;
	int error;

	p = td->td_proc;
	PROC_LOCK(p);
	target = sce_suspend_find(p, uap->tid);
	error = ESRCH;
	if (target != NULL) {
		st = osd_thread_get(target, sce_suspend_slot);
		error = EINVAL;
		if (st != NULL && st->suspended) {
			error = sce_suspend_request_check(p, LIST_FIRST(&st->incoming));
			if (error != 0) {
				sce_suspend_cancel(LIST_FIRST(&st->incoming), error);
				goto out;
			}
			error = EINVAL;
		}
		if (st != NULL && st->suspended && st->ready) {
			context = st->context;
			generation = LIST_FIRST(&st->incoming)->generation;
			error = 0;
		}
	}
out:
	PROC_UNLOCK(p);
	if (error == 0) {
		error = copyout(&context, uap->context, sizeof(context));
		SDT_PROBE5(sce, suspend, , copyout, generation, td->td_tid,
		    uap->tid, error, &context);
	}
	return (error);
}
