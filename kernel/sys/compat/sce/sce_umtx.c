/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis 454: one ABI adapter over FreeBSD's umtx queues. op-mol.21.
 * READ/ASSUMED boundaries and console questions: docs/research/t2-umtx.md.
 * No shadow user objects: queue keys and owner atomics retain the user address.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/proc.h>
#include <sys/queue.h>
#include <sys/sx.h>
#include <sys/event.h>
#include <sys/syslog.h>
#include <sys/time.h>
#include <sys/umtx.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

#define SCE_UMTX_EXTENSIONS 0x780U
#define SCE_UMTX_MUTEX_MASK (USYNC_PROCESS_SHARED | UMUTEX_PRIO_INHERIT | \
    UMUTEX_PRIO_PROTECT | SCE_UMTX_EXTENSIONS)

_Static_assert(sizeof(struct timespec) == 16, "Orbis legacy timespec");
_Static_assert(offsetof(struct umutex, m_flags) == 4, "umutex flags prefix");
_Static_assert(offsetof(struct umutex, m_ceilings) == 8, "umutex ceilings prefix");
_Static_assert(offsetof(struct ucond, c_clockid) == 8, "ucond clock prefix");
_Static_assert(sizeof(struct _usem) == 12, "legacy semaphore prefix");

static const struct umtx_copyops sce_umtx_copyops;

/* One line per rejected selector (31 groups out-of-range values), plus
 * separate one-shot assumption diagnostics. Atomic bits need no new lock. */
static void
sce_umtx_log(struct thread *td, int group, u_int bit, const char *reason, int op)
{
	struct sce_proc *sp;

	sp = sce_proc_get(td->td_proc);
	if (atomic_testandset_int(&sp->umtx_logged[group], bit))
		return;
	log(LOG_WARNING, "sce: pid %d (%s): umtx op %d: %s\n",
	    td->td_proc->p_pid, td->td_proc->p_comm, op, reason);
}

/* Boundary reads are faultable atomic words. Native helpers reread fields:
 * a guest racing its own flags can damage its own synchronization. Operation
 * 26 is unavailable, so it cannot register native robust lists through us. */
static int
sce_umtx_word(const void *uaddr, uint32_t *value)
{
	int32_t word;

	if (fueword32(uaddr, &word) == -1)
		return (EFAULT);
	*value = (uint32_t)word;
	return (0);
}

static int
sce_umtx_flags(struct thread *td, uint32_t flags, int op)
{
	/* PI stays native; inconsistent-object handling depends on the upstream
	 * op-ddb.1 fix (supervisor decision). */
	if ((flags & (UMUTEX_ROBUST | UMUTEX_NONCONSISTENT)) != 0) {
		sce_umtx_log(td, 1, 2, "EOPNOTSUPP: ROBUST refused", op);
		return (EOPNOTSUPP);
	}
	if ((flags & UMUTEX_PRIO_PROTECT) != 0) {
		sce_umtx_log(td, 1, 3, "EOPNOTSUPP: PP refused (unverified ceilings)", op);
		return (EOPNOTSUPP);
	}
	if ((flags & ~SCE_UMTX_MUTEX_MASK) != 0)
		return (EINVAL);
	/* ASSUMED advisory Sony bits: native code ignores these bits. Leave
	 * the user object intact; do not translate through a shadow mutex. */
	if ((flags & SCE_UMTX_EXTENSIONS) != 0)
		sce_umtx_log(td, 1, 0, "ASSUMED advisory extension flags", op);
	return (0);
}

static int
sce_umtx_mutex(struct thread *td, const void *obj, int op)
{
	uint32_t flags;
	int error;

	error = sce_umtx_word((const char *)obj +
	    offsetof(struct umutex, m_flags), &flags);
	return (error != 0 ? error : sce_umtx_flags(td, flags, op));
}

static int
sce_umtx_copyin_timeout(const void *uaddr, struct timespec *ts)
{
	int error;

	error = copyin(uaddr, ts, sizeof(*ts));
	if (error == 0 && !timespecvalid_interval(ts))
		error = EINVAL;
	return (error);
}

static int
sce_umtx_copyin_time(const void *uaddr, size_t size, struct _umtx_time *tm)
{
	/* Only the legacy form is established. Size 16 is ASSUMED equivalent
	 * to 0; never let a native extended timeout/clock ABI leak through. */
	if (size != 0 && size != sizeof(struct timespec))
		return (EINVAL);
	tm->_flags = 0;
	tm->_clockid = CLOCK_REALTIME;
	return (sce_umtx_copyin_timeout(uaddr, &tm->_timeout));
}

/* These native-only copy paths must fail explicitly if ever reached. */
static int
sce_umtx_copyin_robust(const void *uaddr __unused, size_t size __unused,
    struct umtx_robust_lists_params *params __unused)
{
	return (EINVAL);
}

static int
sce_umtx_copyout_timeout(void *uaddr __unused, size_t size __unused,
    struct timespec *ts __unused)
{
	return (EINVAL);
}

static const struct umtx_copyops sce_umtx_copyops = {
	.copyin_timeout = sce_umtx_copyin_timeout,
	.copyin_umtx_time = sce_umtx_copyin_time,
	.copyin_robust_lists = sce_umtx_copyin_robust,
	.copyout_timeout = sce_umtx_copyout_timeout,
	.timespec_sz = sizeof(struct timespec),
	.umtx_time_sz = sizeof(struct _umtx_time),
};

/* Non-mutex prefixes and clock ids have the same boundary/reread window. */
static int
sce_umtx_object_flags(const void *obj, size_t offset, uint32_t mask)
{
	uint32_t flags;
	int error;

	error = sce_umtx_word((const char *)obj + offset, &flags);
	if (error == 0 && (flags & ~mask) != 0)
		error = EINVAL;
	return (error);
}

/* ASSUMED Sony 22 signals up to val waiters. Callers normally hold the
 * associated mutex, preventing arrivals during this loop. Native CV_SIGNAL
 * clears c_has_waiters when the queue drains. Keep a finite count and yield
 * periodically even if a malicious guest keeps rewriting its waiter flag. */
static int
sce_umtx_signal_count(struct thread *td, struct orbis_umtx_op_args *uap)
{
	uint32_t waiters;
	u_long i;
	int error;

	for (i = 0; i < uap->val; i++) {
		error = sce_umtx_word((const char *)uap->obj +
		    offsetof(struct ucond, c_has_waiters), &waiters);
		if (error != 0 || waiters == 0)
			return (error);
		error = kern__umtx_op(td, uap->obj, UMTX_OP_CV_SIGNAL, 0,
		    uap->uaddr1, uap->uaddr2, &sce_umtx_copyops);
		if (error != 0)
			return (error);
		if ((i & 63) == 63)
			maybe_yield();
	}
	return (0);
}

int
sys_orbis_umtx_op(struct thread *td, struct orbis_umtx_op_args *uap)
{
	u_long val;
	uint32_t clockid, flags;
	int error, op;
	bool native;

	op = uap->op;
	val = uap->val;
	if (op < 2 || op > 23) {
		sce_umtx_log(td, 0, op >= 0 && op < 31 ? (u_int)op : 31,
		    "ENOSYS: unsupported operation", op);
		return (ENOSYS);
	}
	error = 0;
	native = false;
	switch (op) {
	case 3: case 16: case 21:
		if (val > INT_MAX)
			error = EINVAL;
		break;
	case 4: case 5: case 6: case 17:
		error = sce_umtx_mutex(td, uap->obj, op);
		break;
	case 18:
		/* Sony's normal-mutex release (+0x31c9) needs a one-waiter
		 * wake on the original key. WAKE2 preserves that wake and may
		 * retain a harmless contested hint, accepted by the lock path
		 * (+0x2d57). Never enter native legacy WAKE: op-ddb.1.
		 * Snapshot flags, not owner: owner prechecks cannot close races. */
		error = sce_umtx_word((const char *)uap->obj +
		    offsetof(struct umutex, m_flags), &flags);
		if (error == 0)
			error = sce_umtx_flags(td, flags, op);
		if (error == 0)
			val = flags;
		op = UMTX_OP_MUTEX_WAKE2;
		break;
	case 7:
		sce_umtx_log(td, 1, 3,
		    "EOPNOTSUPP: PP refused (unverified ceilings)", op);
		return (EOPNOTSUPP);
	case 8: case 9: case 10: case 22:
		error = sce_umtx_object_flags(uap->obj,
		    offsetof(struct ucond, c_flags), USYNC_PROCESS_SHARED);
		if (error != 0)
			break;
		if (op == 8) {
			if ((val & ~(CVWAIT_CHECK_UNPARKING |
			    CVWAIT_ABSTIME | CVWAIT_CLOCKID)) != 0) {
				error = EINVAL;
				break;
			}
			error = sce_umtx_mutex(td, uap->uaddr1, op);
			if (error == 0 && (val & CVWAIT_CLOCKID) != 0) {
				error = sce_umtx_word((const char *)uap->obj +
				    offsetof(struct ucond, c_clockid), &clockid);
				if (error == 0 && clockid != 0 && clockid != 1 &&
				    clockid != 2 && clockid != 4)
					error = EINVAL;
			}
		} else if (op == 22) {
			if (val > INT_MAX)
				error = EINVAL;
			else {
				sce_umtx_log(td, 1, 1,
				    "ASSUMED counted condition signal", op);
				native = true;
				error = sce_umtx_signal_count(td, uap);
			}
			goto out;
		}
		break;
	case 12: case 13: case 14:
		error = sce_umtx_object_flags(uap->obj,
		    offsetof(struct urwlock, rw_flags),
		    USYNC_PROCESS_SHARED | URWLOCK_PREFER_READER);
		if (op == 12 && (val & ~URWLOCK_PREFER_READER) != 0)
			error = EINVAL;
		break;
	case 19: case 20:
		error = sce_umtx_object_flags(uap->obj,
		    offsetof(struct _usem, _flags), USYNC_PROCESS_SHARED | SEM_NAMED);
		break;
	case 23:
		error = sce_umtx_mutex(td, uap->obj, op);
		if (error == 0)
			error = val > UINT32_MAX ? EINVAL :
			    sce_umtx_flags(td, (uint32_t)val, op);
		op = UMTX_OP_MUTEX_WAKE2;
		break;
	}
	if (error == 0) {
		native = true;
		error = kern__umtx_op(td, uap->obj, op, val,
		    uap->uaddr1, uap->uaddr2, &sce_umtx_copyops);
	}
out:
	if (error == EOPNOTSUPP && native)
		sce_umtx_log(td, 1, 4, "EOPNOTSUPP: native implementation", uap->op);
	return (error);
}
