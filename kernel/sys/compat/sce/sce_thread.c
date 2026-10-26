/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis 455/466, op-mol.12. Approximation: Sony FIFO/RR priorities are
 * recorded, not enforced. All accepted Sony realtime requests run as normal
 * timeshare threads; no scheduling privilege or FreeBSD hook is added.
 * See docs/research/t2-thr-new.md for the libkernel mapping and boundaries.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/osd.h>
#include <sys/priority.h>
#include <sys/proc.h>
#include <sys/rtprio.h>
#include <sys/sdt.h>
#include <sys/signalvar.h>
#include <sys/sysent.h>
#include <sys/sysproto.h>
#include <sys/thr.h>

#include <compat/sce/sce.h>
#include <compat/orbis/orbis_proto.h>

MALLOC_DEFINE(M_SCE_THREAD, "sce_thread", "Sony thread scheduling and name");
SDT_PROVIDER_DECLARE(sce);
SDT_PROBE_DEFINE2(sce, thr, , prio__faked, "uint16_t", "uint16_t");

/* 11.00 libkernel's 0x68-byte parameter block, READ in the research note.
 * These calls no longer get the generated native-pass-through assertions. */
_Static_assert(sizeof(struct thr_param) == 104, "Orbis thr_param size");
_Static_assert(offsetof(struct thr_param, flags) == 64, "Orbis thr flags");
_Static_assert(offsetof(struct thr_param, rtp) == 72, "Orbis thr rtprio");
_Static_assert(offsetof(struct thr_param, spare) == 80, "Orbis thr name");
_Static_assert(sizeof(struct rtprio) == 4, "Orbis rtprio size");
_Static_assert(offsetof(struct rtprio, prio) == 2, "Orbis rtprio priority");

/* Protected by PROC_LOCK once published. OSD owns allocation and reclamation,
 * including failed thread_create, process exit and deferred thread reaping.
 * No pointer is borrowed from userspace or retained across PROC_UNLOCK. */
struct sce_thread {
	struct rtprio requested;
	bool named;
	char name[MAXCOMLEN + 1];
};

static u_int sce_thread_slot;

static void
sce_thread_free(void *value)
{
	free(value, M_SCE_THREAD);
}

static void
sce_thread_init(void *arg __unused)
{
	sce_thread_slot = osd_thread_register(sce_thread_free);
}
/* Register before the SI_ORDER_ANY exec handler publishes Sony exec. */
SYSINIT(sce_thread, SI_SUB_EXEC, SI_ORDER_FIRST, sce_thread_init, NULL);

static void
sce_thread_fini(void *arg __unused)
{
	/* Also drains state on already exited, not yet reaped threads. */
	osd_thread_deregister(sce_thread_slot);
}
SYSUNINIT(sce_thread, SI_SUB_EXEC, SI_ORDER_FIRST, sce_thread_fini, NULL);

static bool
sce_thread_sony_prio(const struct rtprio *rtp)
{
	return ((rtp->type == RTP_PRIO_FIFO || rtp->type == RTP_PRIO_REALTIME) &&
	    rtp->prio >= 256 && rtp->prio <= 767);
}

/* Option B adds no native scheduling hook. ULE changes timeshare priority
 * during ordinary execution, so comparing it would discard valid Sony state.
 * Only an observed non-NORMAL class invalidates the record, permanently.
 * Limitation: native NORMAL SETs and class changes restored before observation
 * are invisible; Sony readback can remain stale and be inherited in those
 * cases. A successful NORMAL SET through this adapter replaces the record.
 * Call under PROC_LOCK, including before inheritance. */
static bool
sce_thread_matches(struct sce_thread *st, const struct rtprio *actual)
{

	if (st == NULL || !sce_thread_sony_prio(&st->requested))
		return (false);
	if (actual->type != RTP_PRIO_NORMAL) {
		bzero(&st->requested, sizeof(st->requested));
		return (false);
	}
	return (true);
}

/* FreeBSD's thread_create overwrites td_name after the init callback.
 * sv_schedtail runs after that, before the child's first userspace instruction.
 * It needs neither a user TID pointer nor a lookup of a possibly recycled TID. */
void
sce_thread_schedtail(struct thread *td)
{
	struct sce_thread *st;

	PROC_LOCK(td->td_proc);
	st = osd_thread_get(td, sce_thread_slot);
	if (st != NULL && st->named) {
		strlcpy(td->td_name, st->name, sizeof(td->td_name));
		st->named = false;
	}
	PROC_UNLOCK(td->td_proc);
}

void
sce_thread_exec(struct thread *td)
{
	PROC_LOCK(td->td_proc);
	osd_thread_del(td, sce_thread_slot);
	PROC_UNLOCK(td->td_proc);
}

/* ASSUMED Sony initial-thread default, matching libkernel's READ FIFO/700
 * attribute. PSM inherits this policy and later calls pthread_setschedparam,
 * which rejects native OTHER even though its inherited threads can run.
 * Publish only at Sony setregs; native exec still just clears old state.
 * Like explicit Sony requests, the actual scheduler remains timeshare. */
void
sce_thread_start(struct thread *td)
{
	struct sce_thread *st;
	struct rtprio normal = { RTP_PRIO_NORMAL, 0 };
	void **reserve;

	st = malloc(sizeof(*st), M_SCE_THREAD, M_WAITOK | M_ZERO);
	st->requested.type = RTP_PRIO_FIFO;
	st->requested.prio = 700;
	reserve = osd_reserve(sce_thread_slot);
	PROC_LOCK(td->td_proc);
	osd_thread_del(td, sce_thread_slot);
	(void)rtp_to_pri(&normal, td);
	osd_thread_set_reserved(td, sce_thread_slot, reserve, st);
	PROC_UNLOCK(td->td_proc);
	SDT_PROBE2(sce, thr, , prio__faked, RTP_PRIO_FIFO, 700);
}

/* Called by the Sony process_fork handler while the child is still PRS_NEW.
 * The caller is the forking thread; siblings' priorities are not inherited. */
void
sce_thread_fork(struct thread *td, struct thread *child)
{
	struct sce_thread *st, *copy;
	struct rtprio actual;
	void **reserve;

	copy = malloc(sizeof(*copy), M_SCE_THREAD, M_WAITOK | M_ZERO);
	reserve = osd_reserve(sce_thread_slot);
	PROC_LOCK(td->td_proc);
	st = osd_thread_get(td, sce_thread_slot);
	pri_to_rtp(td, &actual);
	if (sce_thread_matches(st, &actual))
		copy->requested = st->requested;
	PROC_UNLOCK(td->td_proc);
	osd_thread_set_reserved(child, sce_thread_slot, reserve, copy);
}

struct sce_thr_init {
	struct thr_param param;
	struct sce_thread *state;
	void **reserve;
};

/* The native thr_new_initthr is static. This is its small amd64 setup
 * sequence using the same exported machine helpers and TID copyout order. */
static int
sce_thr_init(struct thread *td, void *thunk)
{
	struct sce_thr_init *init;
	struct thr_param *param;
	stack_t stack;
	int error;

	init = thunk;
	param = &init->param;
	if ((param->child_tid != NULL &&
	    suword(param->child_tid, td->td_tid)) ||
	    (param->parent_tid != NULL &&
	    suword(param->parent_tid, td->td_tid)))
		return (EFAULT);
	stack.ss_sp = param->stack_base;
	stack.ss_size = param->stack_size;
	error = cpu_set_upcall(td, param->start_func, param->arg, &stack);
	if (error == 0)
		error = cpu_set_user_tls(td, param->tls_base, param->flags);
	if (error != 0)
		return (error);
	osd_thread_set_reserved(td, sce_thread_slot, init->reserve, init->state);
	init->reserve = NULL;
	init->state = NULL;
	return (0);
}

int
sys_orbis_thr_new(struct thread *td, struct orbis_thr_new_args *uap)
{
	struct sce_thr_init init;
	struct sce_thread *st, *parent;
	struct rtprio requested, normal, actual, *rtp;
	int error;

	if (uap->param_size < 0 || (size_t)uap->param_size > sizeof(init.param))
		return (EINVAL);
	bzero(&init, sizeof(init));
	error = copyin(uap->param, &init.param, uap->param_size);
	if (error != 0)
		return (error);
	if ((init.param.flags & ~(THR_SUSPENDED | THR_SYSTEM_SCOPE |
	    THR_C_RUNTIME)) != 0)
		return (EINVAL);
	rtp = NULL;
	if (init.param.rtp != NULL) {
		error = copyin(init.param.rtp, &requested, sizeof(requested));
		if (error != 0)
			return (error);
		rtp = &requested;
	}
	st = malloc(sizeof(*st), M_SCE_THREAD, M_WAITOK | M_ZERO);
	if (rtp != NULL && sce_thread_sony_prio(rtp)) {
		st->requested = requested;
		/* Force timeshare even if a native privileged caller previously
		 * changed the creator's actual scheduling class. */
		normal.type = RTP_PRIO_NORMAL;
		normal.prio = 0;
		rtp = &normal;
		SDT_PROBE2(sce, thr, , prio__faked, requested.type, requested.prio);
	} else if (rtp == NULL) {
		PROC_LOCK(td->td_proc);
		pri_to_rtp(td, &actual);
		parent = osd_thread_get(td, sce_thread_slot);
		if (sce_thread_matches(parent, &actual))
			st->requested = parent->requested;
		PROC_UNLOCK(td->td_proc);
	}
	/* ASSUMED: a bad optional name is ignored. Match thr_set_name's
	 * truncation; never fail after a thread has already become runnable. */
	if (init.param.spare[0] != NULL) {
		error = copyinstr(init.param.spare[0], st->name,
		    sizeof(st->name), NULL);
		if (error == ENAMETOOLONG) {
			error = copyin(init.param.spare[0], st->name,
			    sizeof(st->name) - 1);
			st->name[sizeof(st->name) - 1] = '\0';
		}
		st->named = error == 0;
	}
	init.state = st;
	init.reserve = osd_reserve(sce_thread_slot);
	/* Out-of-domain requests retain native privilege/type/range checks. */
	error = thread_create(td, rtp, sce_thr_init, &init);
	if (init.state != NULL)
		free(init.state, M_SCE_THREAD);
	if (init.reserve != NULL)
		osd_free_reserved(init.reserve);
	return (error);
}

int
sys_orbis_rtprio_thread(struct thread *td, struct orbis_rtprio_thread_args *uap)
{
	struct rtprio_thread_args native;
	struct rtprio requested, normal;
	struct sce_thread *st, *fresh;
	struct thread *target;
	struct proc *p;
	void **reserve;
	int cierror, error;
	bool sony;

	native.function = uap->function;
	native.lwpid = uap->lwpid;
	native.rtp = uap->rtp;
	cierror = 0;
	sony = false;
	fresh = NULL;
	reserve = NULL;
	if (uap->function == RTP_SET) {
		cierror = copyin(uap->rtp, &requested, sizeof(requested));
		sony = cierror == 0 && sce_thread_sony_prio(&requested);
		/* Native handles errors, IDLE, unknown types and out-of-domain
		 * realtime values, preserving its privilege-before-range order. */
		if (cierror == 0 && !sony && requested.type != RTP_PRIO_NORMAL)
			return (sys_rtprio_thread(td, &native));
		if (sony) {
			fresh = malloc(sizeof(*fresh), M_SCE_THREAD,
			    M_WAITOK | M_ZERO);
			reserve = osd_reserve(sce_thread_slot);
		}
	} else if (uap->function != RTP_LOOKUP)
		return (sys_rtprio_thread(td, &native));
	if (uap->lwpid == 0 || uap->lwpid == td->td_tid) {
		target = td;
		PROC_LOCK(td->td_proc);
	} else {
		target = tdfind(uap->lwpid, -1);
		if (target == NULL) {
			error = ESRCH;
			goto out;
		}
	}
	p = target->td_proc;
	/* An Orbis caller cannot use this approximation on a native target. */
	if (p->p_sysent != sce_exec_sysvec) {
		PROC_UNLOCK(p);
		error = sys_rtprio_thread(td, &native);
		goto out;
	}
	st = osd_thread_get(target, sce_thread_slot);
	if (uap->function == RTP_LOOKUP) {
		error = p_cansee(td, p);
		if (error == 0) {
			pri_to_rtp(target, &normal);
			requested = sce_thread_matches(st, &normal) ?
			    st->requested : normal;
		}
	} else {
		error = p_cansched(td, p);
		if (error == 0)
			error = cierror;
		if (error == 0) {
			normal = requested;
			if (sony) {
				normal.type = RTP_PRIO_NORMAL;
				normal.prio = 0;
			}
			error = rtp_to_pri(&normal, target);
			if (error == 0) {
				if (st == NULL && sony) {
					st = fresh;
					osd_thread_set_reserved(target, sce_thread_slot,
					    reserve, st);
					fresh = NULL;
					reserve = NULL;
				}
				if (st != NULL)
					st->requested = sony ? requested : normal;
				if (sony)
					SDT_PROBE2(sce, thr, , prio__faked,
					    requested.type, requested.prio);
			}
		}
	}
	PROC_UNLOCK(p);
	if (error == 0 && uap->function == RTP_LOOKUP)
		error = copyout(&requested, uap->rtp, sizeof(requested));
out:
	if (fresh != NULL)
		free(fresh, M_SCE_THREAD);
	if (reserve != NULL)
		osd_free_reserved(reserve);
	return (error);
}
