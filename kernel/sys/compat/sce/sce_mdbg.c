/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Syscall 601, mdbg_service: Sony's debug multiplexer (chapter 06).
 *
 * Measured (orbdata measured/ps4/libkernel/kernel.json): mdbg_service
 * (NID LYbbZxXNAns, libkernel 11.00 at 0x1dd0) is one `syscall` with
 * rax = 601 and nothing moved; sceKernelDebugOutText (9JYNqN6jAKI, 0x22d80)
 * calls it with rdi = 7. Settled on the console (ps4-abi-console-run,
 * docs/console-experiments.md, 2026-09-26): with op 7 the text is in rsi;
 * rdx (channel) decides nothing visible.
 *
 * Op 7 prints text. OpenProspero-private OPLT routes the owned resolver
 * through stock signal delivery; see sce_dynlib_bind.c and the 601 contract.
 * The text goes to the kernel message buffer and
 * the console as one line per call, "[pid comm] " + text, the text byte for
 * byte (the console's klog lines carry no prefix; the VM capture cuts it at
 * the payload's own "<118>", tests/orbis/klog.py). Coredump op 8 waits and
 * op 9 cancels its handler; op 12 starts a new registration
 * (ASSUMED kernel semantics, READ userspace contract:
 * docs/research/s35-coredump-wait.md). Other ops fail with ENOSYS, reported
 * once per process image and op 0..20, with one shared out-of-range slot,
 * independently of other diagnostics.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/sdt.h>
#include <sys/stdarg.h>
#include <sys/syslog.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>

SDT_PROVIDER_DEFINE(sce);
/* sce:::mdbg-out-text(pid, text) */
SDT_PROBE_DEFINE2(sce, , , mdbg__out__text, "pid_t", "char *");

int	sce_mdbg_service(struct thread *td, int op, const void *arg1,
	    const void *arg2);
static int sce_mdbg_coredump_wait(struct thread *, const void *, const void *);
static int sce_mdbg_coredump_cancel(struct thread *);
static int sce_mdbg_coredump_register(struct thread *);
static void sce_mdbg_cancel_locked(struct proc *, struct sce_proc *);
static void sce_mdbg_log_unsupported(struct thread *, int);

/* Fixed slots for the small observed op range, plus one for all other ops.
 * This is a diagnostic bound, not an assertion that every op is supported. */
#define SCE_MDBG_LOG_OP_MAX 20

bool
sce_unsupported(struct thread *td, const char *what, const char *fmt, ...)
{
	static struct timeval last;
	static int curpps;
	char buf[128];
	va_list ap;

	if (!ppsratecheck(&last, &curpps, 10))
		return (false);
	va_start(ap, fmt);
	vsnprintf(buf, sizeof(buf), fmt, ap);
	va_end(ap);
	log(LOG_WARNING, "sce: pid %d (%s): unsupported %s: %s\n",
	    td->td_proc->p_pid, td->td_proc->p_comm, what, buf);
	return (true);
}

/* A failed rdup (603) leaves the caller without a descriptor it relies on,
 * often on a spawn path with no other diagnostics. Rate limited; the
 * caller's original parent is there for comparison with the requested pid. */
void
sce_rdup_log_failure(struct thread *td, int pid, int fd, int error)
{
	static struct timeval last;
	static int curpps;

	if (ppsratecheck(&last, &curpps, 10))
		log(LOG_WARNING, "sce: pid %d (%s): rdup pid %d fd %d: errno %d "
		    "(caller original parent %d)\n", td->td_proc->p_pid,
		    td->td_proc->p_comm, pid, fd, error, td->td_proc->p_oppid);
}

int
sce_mdbg_service(struct thread *td, int op, const void *arg1,
    const void *arg2)
{
	char *line;
	size_t len;
	int error;

	if (op == SCE_MDBG_LAZY_MISS)
		return (sce_dynlib_lazy_miss(td, (uintptr_t)arg1, (uintptr_t)arg2));
	if (op == SCE_MDBG_COREDUMP_WAIT)
		return (sce_mdbg_coredump_wait(td, arg1, arg2));
	if (op == SCE_MDBG_COREDUMP_CANCEL)
		return (sce_mdbg_coredump_cancel(td));
	if (op == SCE_MDBG_COREDUMP_REGISTER)
		return (sce_mdbg_coredump_register(td));
	if (op != SCE_MDBG_OUT_TEXT) {
		sce_mdbg_log_unsupported(td, op);
		return (ENOSYS);
	}
	line = malloc(SCE_MDBG_LINE_MAX, M_TEMP, M_WAITOK);
	error = copyinstr(arg1, line, SCE_MDBG_LINE_MAX, &len);
	if (error == ENAMETOOLONG) {
		/* Longer than a line: print what fits, like a truncated klog. */
		line[SCE_MDBG_LINE_MAX - 1] = '\0';
		error = 0;
	}
	if (error == 0) {
		len = strlen(line);
		if (len > 0 && line[len - 1] == '\n')
			line[--len] = '\0';
		SDT_PROBE2(sce, , , mdbg__out__text, td->td_proc->p_pid, line);
		printf("[%d %s] %s\n", td->td_proc->p_pid,
		    td->td_proc->p_comm, line);
		td->td_retval[0] = 0;
	}
	free(line, M_TEMP);
	return (error);
}

/* READ: 11.00 libkernel at 0x128f0 passes (8, stack buffer, 0x28),
 * retries errno EINTR, then tests bit 0 of the word at buffer +4. That bit
 * skips the callback and returns from the thread via op 13 with arg1 = 1.
 * All other errors fall through to the buffer test, so ENOSYS is unsafe.
 * ASSUMED: op 8 sleeps until a process-local crash or cancellation, and
 * unregister's op 9 (0x12a09) supplies that exit bit. No crash producer is
 * implemented: a healthy process can NEVER receive a crash result here.
 * The remaining 36 bytes have unknown meaning; zero them, never copy input
 * stack contents back as a synthetic crash. See the research note/probe.
 */
static int
sce_mdbg_coredump_wait(struct thread *td, const void *buffer, const void *size)
{
	struct proc *p = td->td_proc;
	struct sce_proc *sp;
	uint32_t reply[10] = { 0 };
	int error;
	bool report_busy;

	(void)sce_proc_get(p);
	PROC_LOCK(p);
	sp = sce_proc_hold(p);
	KASSERT(sp != NULL, ("mdbg wait without Sony process state"));
	/* A retired handler never competes with the next registration. */
	if (!sce_thread_mdbg_cancelled_locked(td) &&
	    sp->mdbg_waiter != NULL) {
		report_busy = !sp->mdbg_busy_logged;
		sp->mdbg_busy_logged = true;
		PROC_UNLOCK(p);
		if (report_busy)
			log(LOG_WARNING, "sce: pid %d (%s): mdbg_service op 8: "
			    "concurrent coredump waiter (EBUSY)\n", p->p_pid,
			    p->p_comm);
		sce_proc_release(sp);
		return (EBUSY);
	}
	if (!sce_thread_mdbg_cancelled_locked(td)) {
		sce_thread_mdbg_enter_locked(td);
		sp->mdbg_waiter = td;
		if (sp->mdbg_cancel_pending)
			sce_mdbg_cancel_locked(p, sp);
	}
	PROC_UNLOCK(p);
	if ((uintptr_t)size != sizeof(reply)) {
		error = EINVAL;
		goto out;
	}
	/* Fail bad output memory before parking. No input fields are consumed. */
	error = copyout(reply, __DECONST(void *, buffer), sizeof(reply));
	if (error != 0)
		goto out;
	PROC_LOCK(p);
	error = 0;
	for (;;) {
		if (sp->mdbg_dead ||
		    (p->p_flag & (P_WEXIT | P_INEXEC | P_SINGLE_EXIT)) != 0 ||
		    (p->p_flag2 & P2_WEXIT) != 0)
			sce_mdbg_cancel_locked(p, sp);
		if (sce_thread_mdbg_cancelled_locked(td) || error != 0)
			break;
		/* PCATCH also lets FreeBSD's pre-exit/pre-exec single-threading
		 * abort us BEFORE the sysvec teardown hooks run. Without
		 * cancellation, return EINTR/ERESTART to the syscall boundary
		 * so it can run ASTs rather than retrying the sleep here. */
		error = msleep(&sp->mdbg_waiter, &p->p_mtx, PWAIT | PCATCH,
		    "scecore", 0);
	}
	if (sce_thread_mdbg_cancelled_locked(td)) {
		/* Sticky for this thread, including retries after failed copyout. */
		reply[1] = 1;
		error = 0;
	}
	PROC_UNLOCK(p);
	if (error == 0)
		error = copyout(reply, __DECONST(void *, buffer), sizeof(reply));
out:
	PROC_LOCK(p);
	if (sp->mdbg_waiter == td)
		sp->mdbg_waiter = NULL;
	PROC_UNLOCK(p);
	sce_proc_release(sp);
	if (error == 0)
		td->td_retval[0] = 0;
	/* READ: libkernel retries EINTR. A caught signal is not a crash or a
	 * cancellation; preserve its normal delivery and retry the wait. */
	return (error == ERESTART ? EINTR : error);
}

/* PROC_LOCK. No thread pointer survives the waiter's active syscall. */
static void
sce_mdbg_cancel_locked(struct proc *p, struct sce_proc *sp)
{

	PROC_LOCK_ASSERT(p, MA_OWNED);
	/* If startup has not reached op 8 yet, bind to that registration's
	 * handler when it enters. Known cancelled handlers retain ownership
	 * until op 12 or a new handler, so repeated op 9 cannot leave a latch. */
	sp->mdbg_cancel_pending = !sce_thread_mdbg_cancel_locked(p);
	sp->mdbg_waiter = NULL;
	wakeup(&sp->mdbg_waiter);
}

static int
sce_mdbg_coredump_cancel(struct thread *td)
{
	struct proc *p = td->td_proc;
	struct sce_proc *sp = sce_proc_get(p);

	PROC_LOCK(p);
	sce_mdbg_cancel_locked(p, sp);
	PROC_UNLOCK(p);
	td->td_retval[0] = 0;
	return (0);
}

static int
sce_mdbg_coredump_register(struct thread *td)
{
	struct proc *p = td->td_proc;
	struct sce_proc *sp = sce_proc_get(p);

	PROC_LOCK(p);
	/* READ: only register calls op 12. Never clear a thread's mark,
	 * including a woken handler that has not resumed yet. */
	if (!sp->mdbg_dead) {
		sce_thread_mdbg_register_locked(p);
		sp->mdbg_cancel_pending = false;
	}
	PROC_UNLOCK(p);
	td->td_retval[0] = 0;
	return (0);
}

void
sce_mdbg_detach(struct proc *p, struct sce_proc *sp)
{

	PROC_LOCK_ASSERT(p, MA_OWNED);
	sp->mdbg_dead = true;
	sce_mdbg_cancel_locked(p, sp);
}

static void
sce_mdbg_log_unsupported(struct thread *td, int op)
{
	struct proc *p = td->td_proc;
	struct sce_proc *sp = sce_proc_get(p);
	uint32_t bit;

	bit = 1U << (op >= 0 && op <= SCE_MDBG_LOG_OP_MAX ?
	    op : SCE_MDBG_LOG_OP_MAX + 1);
	PROC_LOCK(p);
	if ((sp->mdbg_logged & bit) != 0) {
		PROC_UNLOCK(p);
		return;
	}
	sp->mdbg_logged |= bit;
	PROC_UNLOCK(p);
	log(LOG_WARNING, "sce: pid %d (%s): unsupported mdbg_service: op %d\n",
	    p->p_pid, p->p_comm, op);
}
