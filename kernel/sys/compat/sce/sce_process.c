/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * PS4 11.00 process lifecycle, op-mol.47. Measured results and the assumed
 * system-only gate: docs/research/t2-process-suspend.md.
 *
 * Reuse native signal stopping, including SIGKILL/exit handling; no private
 * scheduler, retained controller-thread pointer or fabricated proc event.
 * PROC_LOCK protects the target's ownership and transition bits. Never wait
 * holding a Sony sx lock. A held proc and sce_proc survive exit/exec while
 * the interruptible stop wait drops PROC_LOCK.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/event.h>
#include <sys/eventhandler.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/selinfo.h>
#include <sys/eventvar.h>
#include <sys/signalvar.h>
#include <sys/sx.h>
#include <sys/sysent.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

/* Process-scoped Sony state on the native proc's knlist, independent of
 * p_emuldata and sysvec. It survives exec, is not inherited by fork, and is
 * detached at exit (or module unload). PROC_LOCK protects every field.
 * The private queue supplies only the knote serialization mutex: this
 * observer always returns zero, never activates or delivers an event, and
 * has no fd, scanner, task or userspace registration. */
struct sce_stop {
	struct knote note;
	struct sce_proc *owner; /* identity only; never dereferenced */
	uint64_t generation;
	u_int refs;
};

static MALLOC_DEFINE(M_SCE_STOP, "sce_stop", "Sony process stop ownership");
static struct kqueue sce_stop_queue;
static eventhandler_tag sce_stop_exit_tag;

static int
sce_stop_event(struct knote *kn, long hint)
{
	struct sce_stop *ss = kn->kn_hook;
	struct proc *p = kn->kn_ptr.p_proc;
	int sig;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	sig = hint & ~NOTE_SIGNAL;
	/* PT_ATTACH clears the ordinary stop and sends a traced SIGSTOP
	 * under the same PROC_LOCK. Revoke before a debugger can continue,
	 * detach, exec or install another stop, even without a SIGCONT. */
	if ((hint & NOTE_SIGNAL) != 0 &&
	    (sig == SIGCONT || sig == SIGKILL ||
	    (p->p_flag & P_TRACED) != 0)) {
		ss->owner = NULL;
		ss->generation++;
	}
	return (0);
}

static const struct filterops sce_stop_filter = {
	.f_event = sce_stop_event,
};

static struct sce_stop *
sce_stop_find(struct proc *p)
{
	struct knote *kn;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	if (p->p_klist != NULL) {
		SLIST_FOREACH(kn, &p->p_klist->kl_list, kn_selnext) {
			if (kn->kn_fop == &sce_stop_filter)
				return (kn->kn_hook);
		}
	}
	return (NULL);
}

static struct sce_stop *
sce_stop_get(struct proc *p)
{
	struct sce_stop *ss;

	ss = sce_stop_find(p);
	if (ss != NULL)
		return (ss);
	ss = malloc(sizeof(*ss), M_SCE_STOP, M_NOWAIT | M_ZERO);
	if (ss == NULL)
		return (NULL);
	ss->refs = 1; /* native process attachment */
	ss->note.kn_hook = ss;
	ss->note.kn_ptr.p_proc = p;
	ss->note.kn_fop = &sce_stop_filter;
	ss->note.kn_kq = &sce_stop_queue;
	ss->note.kn_status = KN_DETACHED;
	ss->note.kn_influx = 1;
	knlist_add(p->p_klist, &ss->note, 1);
	ss->note.kn_influx = 0;
	return (ss);
}

static void
sce_stop_release(struct sce_stop *ss)
{

	if (--ss->refs == 0)
		free(ss, M_SCE_STOP);
}

static void
sce_stop_exit(void *arg __unused, struct proc *p)
{
	struct sce_stop *ss;

	PROC_LOCK(p);
	ss = sce_stop_find(p);
	if (ss != NULL) {
		ss->owner = NULL;
		ss->generation++;
		ss->note.kn_influx = 1;
		knlist_remove(p->p_klist, &ss->note, 1);
		/* A #561 waiter can still hold this allocation across exit. */
		sce_stop_release(ss);
	}
	PROC_UNLOCK(p);
}

static void
sce_stop_init(void *arg __unused)
{

	mtx_init(&sce_stop_queue.kq_lock, "sce stop observer", NULL, MTX_DEF);
	sce_stop_exit_tag = EVENTHANDLER_REGISTER(process_exit, sce_stop_exit,
	    NULL, EVENTHANDLER_PRI_ANY);
}
SYSINIT(sce_stop, SI_SUB_EXEC, SI_ORDER_FIRST, sce_stop_init, NULL);

static void
sce_stop_fini(void *arg __unused)
{
	struct proc *p;

	/* Sony callers/targets prevent module unload. Native images may
	 * retain an idle observer after exec; drain those attachments too. */
	sx_slock(&allproc_lock);
	FOREACH_PROC_IN_SYSTEM(p)
		sce_stop_exit(NULL, p);
	sx_sunlock(&allproc_lock);
	/* Keep the handler registered during the drain: a native image
	 * leaving allproc concurrently must detach before it can be reaped.
	 * No Sony caller remains to install any new attachments. */
	EVENTHANDLER_DEREGISTER(process_exit, sce_stop_exit_tag);
	mtx_destroy(&sce_stop_queue.kq_lock);
}
SYSUNINIT(sce_stop, SI_SUB_EXEC, SI_ORDER_FIRST, sce_stop_fini, NULL);

static int
sce_process_control(struct thread *td, int pid, int operation)
{
	struct proc *p;
	struct sce_proc *caller, *sp;
	struct sce_stop *ss;
	uint64_t generation;
	bool allowed, stopped;
	int error;

	caller = sce_proc_get(td->td_proc);
	sx_slock(&caller->lock);
	/* ASSUMED: listed system identity, not root UID or fabricated caps.
	 * Retail measured only an elevated full-caps ptype-2 caller. */
	allowed = !caller->title && caller->ptype == 2;
	sx_sunlock(&caller->lock);
	if (!allowed)
		return (EPERM);
	if (pid <= 0 || (p = pfind(pid)) == NULL)
		return (ESRCH);
	sp = sce_proc_hold(p);
	if (sp == NULL || p->p_state != PRS_NORMAL ||
	    (p->p_flag & P_WEXIT) != 0 || (p->p_flag2 & P2_WEXIT) != 0) {
		error = ESRCH;
		goto out;
	}
	error = p_cansignal(td, p, SIGSTOP);
	if (error != 0)
		goto out;
	/* MEASURED: both preparations validate the target, are repeatable,
	 * and do not visibly stop or continue it. No speculative phase flag. */
	if (operation == 614 || operation == 651) {
		error = 0;
		goto out;
	}
	/* Self-stop would deadlock the synchronous wait. Other native stop
	 * owners (debugger, exec/fork single-threading, vfork) are not ours.
	 * P_INEXEC is set under PROC_LOCK even for a single-threaded exec;
	 * admission and SIGSTOP must stay under that same lock. */
	if (p == td->td_proc) {
		error = EINVAL; /* ASSUMED, outside the measured remote-child ABI. */
		goto out;
	}
	if (sp->suspend_busy || (p->p_flag &
	    (P_INEXEC | P_TRACED | P_STOPPED_TRACE | P_STOPPED_SINGLE |
	    P_PPWAIT)) != 0) {
		error = EBUSY;
		goto out;
	}
	ss = sce_stop_find(p);
	/* Native continue can be followed by another stop before this lock
	 * is reacquired. The stop bit alone cannot establish ownership. */
	if (ss == NULL || ss->owner != sp ||
	    (p->p_flag & P_STOPPED_SIG) == 0)
		sp->suspended = false;
	if (operation == 562) {
		if (!sp->suspended) {
			error = EBUSY;
			goto out;
		}
		sp->suspended = false;
		ss->owner = NULL;
		kern_psignal(p, SIGCONT);
		error = 0;
		goto out;
	}
	/* Never acquire or later continue a pre-existing ordinary SIGSTOP. */
	if (sp->suspended || (p->p_flag & P_STOPPED_SIG) != 0) {
		error = EBUSY;
		goto out;
	}
	ss = sce_stop_get(p);
	if (ss == NULL) {
		error = ENOMEM;
		goto out;
	}
	ss->refs++;
	ss->owner = sp;
	generation = ++ss->generation;
	sp->suspended = sp->suspend_busy = true;
	_PHOLD(p);
	kern_psignal(p, SIGSTOP);
	for (;;) {
		if (p->p_emuldata != sp || (p->p_flag & P_WEXIT) != 0 ||
		    (p->p_flag2 & P2_WEXIT) != 0) {
			error = ESRCH;
			break;
		}
		if (ss->owner != sp || ss->generation != generation ||
		    (p->p_flag & P_STOPPED_SIG) == 0) {
			error = EBUSY; /* native continue raced this stop */
			break;
		}
		/* Exec/fork can start after admission while msleep drops
		 * PROC_LOCK. A full suspension count can then include native
		 * single-threading: do not report a Sony-owned success that
		 * resume would refuse. Leave the native stop reason intact.
		 * ASSUMED: EBUSY, as for native overlap at admission. */
		if ((p->p_flag & (P_INEXEC | P_STOPPED_SINGLE)) != 0) {
			error = EBUSY;
			break;
		}
		PROC_SLOCK(p);
		stopped = p->p_suspcount == p->p_numthreads;
		PROC_SUNLOCK(p);
		if (stopped) {
			error = 0;
			break;
		}
		/* Native signal stop notifies the parent, not this remote waiter.
		 * Recheck at most once per tick; interrupt/exit cancels the stop.
		 * No timer, thread or tracing hook is installed. */
		error = msleep(sp, &p->p_mtx, PWAIT | PCATCH, "scesusp", 1);
		if (error != 0 && error != EWOULDBLOCK)
			break;
	}
	if (error != 0) {
		sp->suspended = false;
		/* Exec alone does not revoke the held proc's stop. Native
		 * continue or ptrace takeover does, even if a fresh stop now
		 * hides it. Never release a newer owner's transition. */
		if (ss->owner == sp && ss->generation == generation) {
			ss->owner = NULL;
			if ((p->p_flag & P_WEXIT) == 0 &&
			    (p->p_flag & P_STOPPED_SIG) != 0)
				kern_psignal(p, SIGCONT);
		}
	}
	sp->suspend_busy = false;
	sce_stop_release(ss);
	_PRELE(p);
out:
	PROC_UNLOCK(p);
	if (sp != NULL)
		sce_proc_release(sp);
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}

int
sys_orbis_prepare_to_suspend_process(struct thread *td,
    struct orbis_prepare_to_suspend_process_args *uap)
{
	return (sce_process_control(td, uap->pid, 614));
}

int
sys_orbis_suspend_process(struct thread *td,
    struct orbis_suspend_process_args *uap)
{
	return (sce_process_control(td, uap->pid, 561));
}

int
sys_orbis_prepare_to_resume_process(struct thread *td,
    struct orbis_prepare_to_resume_process_args *uap)
{
	return (sce_process_control(td, uap->pid, 651));
}

int
sys_orbis_resume_process(struct thread *td,
    struct orbis_resume_process_args *uap)
{
	return (sce_process_control(td, uap->pid, 562));
}
