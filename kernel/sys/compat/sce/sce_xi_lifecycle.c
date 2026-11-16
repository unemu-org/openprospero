/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Included by sce_xi.c: shares its snapshot/publication and registration
 * adapters, with no additional kernel build unit. See packet K handoff.
 */
#include <compat/sce/sce_xi_lifecycle.h>
#include <compat/sce/sce_xi_exec.h>
#include <compat/sce/sce_xi_exec_state.h>
#include <compat/sce/sce_xi_signal_lifecycle.h>

MALLOC_DECLARE(M_SCE_DYNLIB);

/* Identity-only kernel witnesses; no guest addresses or context bytes. */
SDT_PROBE_DEFINE5(sce, xi, , lifecycle__state, "uint64_t", "uint64_t",
    "uint64_t", "uint64_t", "uint32_t");
SDT_PROBE_DEFINE4(sce, xi, , lifecycle__native, "uint64_t", "uint64_t",
    "int", "uint64_t");

static void
xi_lc_probe(const struct sce_xi_lifecycle *lc)
{
	SDT_PROBE5(sce, xi, , lifecycle__state, lc->value.xl_image_epoch,
	    lc->value.xl_lifecycle_epoch, lc->value.xl_coordinator_tid,
	    lc->value.xl_coordinator_generation, lc->value.xl_phase);
}

const struct sce_xi_lifecycle_ops *sce_xi_lifecycle_ops;
static uint64_t xi_image_serial;

static bool
xi_lc_drained(struct proc *p)
{
	struct sce_proc *sp = p->p_emuldata;
	struct sce_xi_sigstate *ss;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	for (ss = sp->xi_signals; ss != NULL; ss = ss->next)
		if (ss->token != 0 || ss->raising ||
		    sce_xi_host_lifecycle(ss)->building)
			return (false);
	return (true);
}

static const struct sce_xi_lifecycle_ops xi_lc_signal_ops = {
	.admit = sce_xi_signal_lifecycle_begin_locked,
	.ack = sce_xi_signal_lifecycle_ack_locked,
	.drained = xi_lc_drained,
	.freeze = sce_xi_signal_lifecycle_freeze_locked,
	.release = sce_xi_signal_lifecycle_release_locked
};

static void
xi_lc_free(struct sce_xi_lifecycle *lc)
{
	if (lc != NULL) {
		free(lc->child_reserve, M_SCE_DYNLIB);
		free(lc, M_SCE_DYNLIB);
	}
}

static int
xi_lifecycle_native_thr_new(struct thread *td, void *args)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	int error;

	/* Serialize actual creation, not only argument fetch, with BEGIN. */
	sx_xlock(&sp->lock);
	error = xi_lifecycle_gate(td) ? EBUSY : sys_thr_new(td, args);
	sx_xunlock(&sp->lock);
	return (error);
}

static uint64_t
xi_lc_image(void)
{
	uint64_t old;

	/* Exhaustion must not wrap and make a stale descriptor valid again. */
	for (;;) {
		old = atomic_load_acq_64(&xi_image_serial);
		if (old == UINT64_MAX)
			panic("XI_LIFECYCLE_PROTOCOL image identity exhausted");
		if (atomic_cmpset_64(&xi_image_serial, old, old + 1))
			return (old + 1);
	}
}

bool
sce_xi_lifecycle_gated_locked(struct proc *p)
{
	struct sce_proc *sp = p->p_emuldata;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	return (sp != NULL && xi_lc_gated(sp->xi_lifecycle));
}

bool
sce_xi_lifecycle_bootstrap_locked(struct proc *p)
{
	struct sce_proc *sp = p->p_emuldata;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	return (sp != NULL && sp->xi_lifecycle != NULL &&
	    sp->xi_lifecycle->value.xl_phase == LC_PHASE(CHILD_BOOTSTRAP));
}

bool
sce_xi_lifecycle_transport_frozen_locked(struct proc *p)
{
	struct sce_proc *sp = p->p_emuldata;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	return (sp != NULL && xi_lc_gated(sp->xi_lifecycle) &&
	    sp->xi_lifecycle->transport_frozen);
}

static void
xi_lc_progress(struct sce_xi_lifecycle *lc, bool drained)
{
	if (lc != NULL && !lc->busy && lc->value.xl_phase == LC_PHASE(QUIESCING) && drained &&
	    lc->value.xl_quiescent_count == lc->value.xl_participant_count) {
		lc->value.xl_phase = LC_PHASE(FROZEN);
		lc->transport_frozen = true;
		lc->revision++;
		xi_lc_probe(lc);
	}
}

void
sce_xi_lifecycle_progress_locked(struct proc *p)
{
	struct sce_proc *sp = p->p_emuldata;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	if (sp != NULL && sce_xi_lifecycle_ops != NULL) {
		struct sce_xi_lifecycle *lc = sp->xi_lifecycle;

		if (lc != NULL && !lc->busy && lc->value.xl_phase == LC_PHASE(QUIESCING) &&
		    lc->value.xl_quiescent_count == lc->value.xl_participant_count &&
		    sce_xi_lifecycle_ops->drained(p) &&
		    sce_xi_lifecycle_ops->freeze(p, lc->value.xl_lifecycle_epoch) == 0)
			xi_lc_progress(lc, true);
		if (sp->xi_lifecycle != NULL)
			wakeup(sp->xi_lifecycle);
	}
}

static bool
xi_lc_members_live(struct proc *p, struct sce_xi_lifecycle *lc)
{
	struct xi_lifecycle_member *m;
	struct thread *td;
	uint64_t gen, live = 0, expected = 0, i;

	PROC_LOCK_ASSERT(p, MA_OWNED);
	if (lc->value.xl_kind == XI_LIFECYCLE_KIND_EXEC)
		return (true); /* terminal authority is coordinator-only, no member barrier */
	if (lc->value.xl_phase == LC_PHASE(CHILD_BOOTSTRAP))
		return (p->p_numthreads == 1 && (uint64_t)FIRST_THREAD_IN_PROC(p)->td_tid ==
		    lc->value.xl_coordinator_tid);
	for (i = 0; i < lc->value.xl_participant_count; i++)
		if (lc->members[i].state != LC_PART(DETACHED))
			expected++;
	FOREACH_THREAD_IN_PROC(p, td) {
		gen = sce_thread_xi_epoch_locked(td);
		if (gen == 0)
			continue;
		m = xi_lc_member(lc, td->td_tid, gen);
		if (m == NULL || m->state == LC_PART(DETACHED))
			return (false);
		live++;
	}
	return (live == expected);
}

void
sce_xi_lifecycle_detach_locked(struct thread *td)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct sce_xi_lifecycle *lc;
	struct xi_lifecycle_member *m;

	PROC_LOCK_ASSERT(td->td_proc, MA_OWNED);
	if (sp == NULL || (lc = sp->xi_lifecycle) == NULL || !xi_lc_gated(lc))
		return;
	m = xi_lc_member(lc, td->td_tid, sce_thread_xi_epoch_locked(td));
	if (m != NULL && m->state != LC_PART(DETACHED)) {
		if (m->state == LC_PART(RUNNING))
			lc->value.xl_quiescent_count++;
		m->state = LC_PART(DETACHED);
		lc->revision++;
	}
	/* Coordinator death cannot transfer authority to a recycled TID. Native
	 * terminal teardown wins; it never waits for userspace reconstruction. */
	if (lc->value.xl_coordinator_tid == (uint64_t)td->td_tid) {
		lc->spent = true;
		lc->value.xl_phase = LC_PHASE(ABORTING);
		if ((td->td_proc->p_flag & P_WEXIT) == 0) {
			/* No successor can rebuild the departed coordinator's runtime.
			 * Finish through native terminal ownership rather than stranding
			 * peers behind a gate with no living owner. sigexit takes PROC. */
			log(LOG_WARNING, "sce: xi: XI_LIFECYCLE_PROTOCOL coordinator exit\n");
			sigexit(td, SIGILL);
		}
	}
	wakeup(lc);
}

void
sce_xi_lifecycle_proc_exit(struct proc *p)
{
	struct sce_proc *sp;
	struct sce_xi_lifecycle *lc;

	PROC_LOCK(p);
	sp = p->p_emuldata;
	lc = sp != NULL ? sp->xi_lifecycle : NULL;
	if (lc != NULL) {
		sp->xi_lifecycle = NULL;
		lc->spent = true;
		wakeup(lc);
	}
	PROC_UNLOCK(p);
	xi_lc_free(lc);
}

/* Both descriptor directions are checked against every reserved resource,
 * including internal PREPARE rows. Never let a control output overwrite a
 * context, host frame/slot, callback or registration being installed. */
static bool
xi_lc_descriptor_safe(struct sce_proc *sp, uint64_t address)
{
	struct sce_xi_sigstate *ss;
	uint64_t end = address + sizeof(struct xi_lifecycle);

	for (ss = sp->xi_signals; ss != NULL; ss = ss->next) {
#define LC_OVERLAP(lo, size) (address < (lo) + (size) && end > (lo))
		if (LC_OVERLAP(ss->reg.xr_ctx, sizeof(struct xi_ctx)) ||
		    LC_OVERLAP(ss->reg.xr_slot, XI_HOST_SLOT_SIZE) ||
		    LC_OVERLAP(ss->reg.xr_host_stack_lo - PAGE_SIZE,
		    XI_HOST_STACK_SIZE + 2 * PAGE_SIZE) ||
		    LC_OVERLAP(ss->start_out, sizeof(struct xi_start)) ||
		    LC_OVERLAP(ss->reg.xr_upcall, 1) || LC_OVERLAP(ss->reg.xr_trampoline, 1))
			return (false);
#undef LC_OVERLAP
	}
	return (true);
}

static void
xi_lc_complete(struct thread *td, struct sce_xi_lifecycle *lc)
{
	struct xi_ctx image = lc->entry;
	int error;

	error = lc->value.xl_native_error == ERESTART ? ERESTART : (int)lc->value.xl_status;
	sce_signal_xi_complete(&image, error,
	    lc->value.xl_outcome == LC_OUT(CHILD) ? 0 : lc->value.xl_child_pid,
	    lc->value.xl_outcome == LC_OUT(CHILD) ? 1 : 0, ERESTART);
	if (sce_xi_publish(td, &image, image.xc_ret) != 0) {
		PROC_LOCK(td->td_proc);
		sce_xi_signal_fatal(td, "XI_LIFECYCLE_COMPLETION");
	}
}

/* Admission is serialized with PREPARE/adoption by sp->lock, then PROC.
 * Allocation and syscall-entry publication happen outside PROC. */
static int
xi_lc_begin(struct thread *td, struct sce_proc *sp, struct xi_lifecycle *q,
    uint64_t address)
{
	struct sce_xi_lifecycle *lc, *old;
	struct sce_xi_sigstate *ss;
	struct thread *other;
	struct xi_ctx entry;
	struct xi_lifecycle empty = { 0 };
	uint64_t args[6], serial, epoch;
	unsigned count, i;
	size_t bytes;
	int error, flags;

	if (sce_xi_lifecycle_ops == NULL)
		return (ENOSYS); /* N's O4/transport/632 service not integrated. */
	if (q->xl_command != 0 || q->xl_lifecycle_epoch != 0 ||
	    q->xl_coordinator_tid != 0 || q->xl_coordinator_generation != 0 ||
	    q->xl_participant_tid != 0 || q->xl_participant_generation != 0 ||
	    q->xl_phase != 0 || q->xl_outcome != 0 || q->xl_status != 0 ||
	    q->xl_participant_state != 0 || q->xl_participant_count != 0 ||
	    q->xl_quiescent_count != 0 || q->xl_flags != 0 || q->xl_continuation_id != 0 ||
	    q->xl_registration_ptr != 0 || q->xl_child_pid != 0 ||
	    q->xl_origin_image_epoch != 0 || q->xl_native_error != 0)
		return (EINVAL);
	empty.xl_kind = q->xl_kind;
	empty.xl_guest_number = q->xl_guest_number;
	memcpy(empty.xl_guest_args, q->xl_guest_args, sizeof(empty.xl_guest_args));
	error = xi_lc_validate(q, &empty);
	if (error != 0)
		return (error);
	PROC_LOCK(td->td_proc);
	error = q->xl_image_epoch != sp->xi_image_epoch ? ESTALE :
	    sce_thread_xi_epoch_locked(td) == 0 ? EPROTO : 0;
	PROC_UNLOCK(td->td_proc);
	if (error != 0)
		return (error);
	if ((q->xl_kind != XI_LIFECYCLE_KIND_FORK || q->xl_guest_number != 2) &&
	    (q->xl_kind != XI_LIFECYCLE_KIND_RFORK || q->xl_guest_number != 251) &&
	    (q->xl_kind != XI_LIFECYCLE_KIND_EXEC || q->xl_guest_number != 59))
		return (EINVAL);
	error = sce_xi_snapshot(td, &entry, XI_STATE_SYSCALL);
	if (error != 0)
		return (error);
	args[0] = entry.xc_gpr[7]; args[1] = entry.xc_gpr[6]; args[2] = entry.xc_gpr[2];
	args[3] = entry.xc_gpr[10]; args[4] = entry.xc_gpr[8]; args[5] = entry.xc_gpr[9];
	if (entry.xc_rip < 2 || entry.xc_gpr[0] != q->xl_guest_number ||
	    entry.xc_gpr[1] != entry.xc_gpr[10] || entry.xc_gpr[11] != entry.xc_rflags ||
	    memcmp(args, q->xl_guest_args, sizeof(args)) != 0)
		return (EINVAL);
	flags = 0;
	error = q->xl_kind == XI_LIFECYCLE_KIND_EXEC ? 0 :
	    xi_lc_fork_flags(q->xl_kind, args[0], &flags);
	if (error != 0) {
		if (error == ENOSYS)
			sce_unsupported(td, "XI_LIFECYCLE_SHARED_VM", "copying lifecycle refuses shared VM");
		q->xl_phase = LC_PHASE(IDLE);
		q->xl_outcome = LC_OUT(GUEST_FAILED);
		q->xl_status = error;
		if (copyout(q, (void *)address, sizeof(*q)) != 0)
			return (EFAULT);
		sce_signal_xi_complete(&entry, error, 0, 0, ERESTART);
		if (sce_xi_publish(td, &entry, entry.xc_ret) != 0) {
			PROC_LOCK(td->td_proc);
			sce_xi_signal_fatal(td, "XI_LIFECYCLE_COMPLETION");
		}
		return (0);
	}
	sce_thread_context_prepare(td);
	sx_xlock(&sp->lock);
	PROC_LOCK(td->td_proc);
	count = td->td_proc->p_numthreads;
	PROC_UNLOCK(td->td_proc);
	bytes = sizeof(*lc) + count * sizeof(lc->members[0]);
	lc = malloc(bytes, M_SCE_DYNLIB, M_WAITOK | M_ZERO);
	lc->child_reserve = malloc(sizeof(*lc) + sizeof(lc->members[0]),
	    M_SCE_DYNLIB, M_WAITOK | M_ZERO);
	lc->capacity = count;
	lc->entry = entry;
	lc->fork_flags = flags;
	PROC_LOCK(td->td_proc);
	old = sp->xi_lifecycle;
	epoch = old != NULL ? old->value.xl_lifecycle_epoch : 0;
	serial = sce_thread_xi_epoch_locked(td);
	error = 0;
	if (q->xl_image_epoch != sp->xi_image_epoch)
		error = ESTALE;
	else if (serial == 0 || xi_lc_gated(old) || sp->xi_prepared != NULL || sp->xi_child_pending != NULL)
		error = EBUSY;
	else if (epoch == UINT64_MAX) {
		PROC_UNLOCK(td->td_proc);
		sx_xunlock(&sp->lock);
		xi_lc_free(lc);
		PROC_LOCK(td->td_proc);
		sce_xi_signal_fatal(td, "XI_LIFECYCLE_PROTOCOL");
	}
	if (error != 0)
		goto reject;
	for (ss = sp->xi_signals; ss != NULL; ss = ss->next) {
		if (!ss->ready) {
			error = EBUSY;
			goto reject;
		}
	}
	/* N returns EAGAIN only for caller admissions, before installing a gate;
	 * EBUSY for any host token/build or direct guest trap transaction. */
	error = sce_xi_lifecycle_ops->admit(td, epoch + 1);
	if (error == EAGAIN) {
		PROC_UNLOCK(td->td_proc);
		sx_xunlock(&sp->lock);
		xi_lc_free(lc);
		q->xl_phase = LC_PHASE(IDLE);
		q->xl_outcome = LC_OUT(SIGNAL_RETRY);
		if (copyout(q, (void *)address, sizeof(*q)) != 0)
			return (EFAULT);
		sce_signal_xi_complete(&entry, ERESTART, 0, 0, ERESTART);
		if (sce_xi_publish(td, &entry, entry.xc_ret) != 0) {
			PROC_LOCK(td->td_proc);
			sce_xi_signal_fatal(td, "XI_LIFECYCLE_COMPLETION");
		}
		return (0);
	}
	if (error != 0)
		goto reject;
	lc->value = *q;
	lc->value.xl_coordinator_tid = td->td_tid;
	lc->value.xl_coordinator_generation = serial;
	lc->value.xl_lifecycle_epoch = epoch + 1;
	lc->value.xl_phase = q->xl_kind == XI_LIFECYCLE_KIND_EXEC ?
	    LC_PHASE(PREPARING) : LC_PHASE(QUIESCING);
	ss = sce_thread_xi_signal_locked(td);
	lc->guest_signals = ss->guest_signals;
	i = 0;
	FOREACH_THREAD_IN_PROC(td->td_proc, other) {
		if (q->xl_kind == XI_LIFECYCLE_KIND_EXEC)
			break; /* terminal exec retains peers/engine; no copying ACKs */
		serial = sce_thread_xi_epoch_locked(other);
		if (serial == 0)
			continue;
		if (i == count) {
			error = EBUSY;
			goto unfreeze;
		}
		lc->members[i++] = (struct xi_lifecycle_member){
		    .tid = other->td_tid, .generation = serial, .state = LC_PART(RUNNING) };
	}
	lc->value.xl_participant_count = i;
	lc->busy = true;
	sp->xi_lifecycle = lc; /* provisional gate visible across copyout */
	error = sce_thread_context_xi_enter_locked(td, &entry);
	if (error != 0) {
		sp->xi_lifecycle = old;
		goto unfreeze;
	}
	PROC_UNLOCK(td->td_proc);
	error = copyout(&lc->value, (void *)address, sizeof(lc->value));
	PROC_LOCK(td->td_proc);
	if (error == 0 && lc->revision != 0)
		error = ESTALE;
	if (error != 0) {
		sp->xi_lifecycle = old;
		sce_thread_context_xi_leave_locked(td);
		goto unfreeze;
	}
	lc->busy = false;
	xi_lc_probe(lc);
	PROC_UNLOCK(td->td_proc);
	sx_xunlock(&sp->lock);
	xi_lc_free(old);
	return (0);
unfreeze:
	(void)sce_xi_lifecycle_ops->release(td->td_proc, epoch + 1);
reject:
	PROC_UNLOCK(td->td_proc);
	sx_xunlock(&sp->lock);
	xi_lc_free(lc);
	return (error);
}

/* Read-only snapshot. Zero selectors discover the current transaction (also
 * the designated child survivor before registration); mutations require every
 * returned fresh identity. No parent pointer or registration is inherited. */
static int
xi_lc_query(struct thread *td, struct sce_proc *sp, struct xi_lifecycle *q,
    uint64_t address)
{
	struct sce_xi_lifecycle *lc;
	struct xi_lifecycle out = { .xl_size = sizeof(out), .xl_version = XI_VERSION };
	struct xi_lifecycle_member *m;
	uint64_t gen;
	int error = 0;

	PROC_LOCK(td->td_proc);
	lc = sp->xi_lifecycle;
	gen = sce_thread_xi_epoch_locked(td);
	if (gen == 0 && !(lc != NULL && lc->value.xl_phase == LC_PHASE(CHILD_BOOTSTRAP) &&
	    lc->value.xl_coordinator_tid == (uint64_t)td->td_tid)) {
		error = EPROTO;
		goto out;
	}
	if (sp->xi_image_epoch == 0) {
		error = EPROTO;
		goto out;
	}
	out.xl_image_epoch = sp->xi_image_epoch;
	out.xl_coordinator_tid = td->td_tid;
	out.xl_coordinator_generation = gen;
	if (lc != NULL) {
		out = lc->value;
	}
	/* Zero-selector discovery always identifies the calling member, even
	 * before BEGIN or in the unregistered child bootstrap. */
	out.xl_participant_tid = td->td_tid;
	out.xl_participant_generation = gen == 0 && lc != NULL ?
	    lc->value.xl_coordinator_generation : gen;
	if (lc != NULL && (m = xi_lc_member(lc, out.xl_participant_tid,
	    out.xl_participant_generation)) != NULL) {
		out.xl_participant_state = m->state;
		out.xl_continuation_id = m->continuation;
	}
	error = xi_lc_validate(q, &out);
	if (error != 0)
		goto out;
	if ((q->xl_image_epoch != 0 || q->xl_lifecycle_epoch != 0 ||
	    q->xl_coordinator_tid != 0 || q->xl_coordinator_generation != 0) &&
	    (q->xl_image_epoch != out.xl_image_epoch || q->xl_lifecycle_epoch != out.xl_lifecycle_epoch ||
	    q->xl_coordinator_tid != out.xl_coordinator_tid || q->xl_coordinator_generation != out.xl_coordinator_generation))
		error = ESTALE;
	if (q->xl_flags != 0 || q->xl_status != 0 || q->xl_participant_state != 0 ||
	    q->xl_continuation_id != 0 || q->xl_registration_ptr != 0 || q->xl_phase != 0)
		error = EINVAL;
	if (q->xl_participant_tid != 0 || q->xl_participant_generation != 0) {
		m = lc != NULL ? xi_lc_member(lc, q->xl_participant_tid, q->xl_participant_generation) : NULL;
		if (m == NULL)
			error = lc != NULL ? xi_lc_missing_member(lc, q->xl_participant_tid) : ESRCH;
		else {
			out.xl_participant_tid = m->tid;
			out.xl_participant_generation = m->generation;
			out.xl_participant_state = m->state;
			out.xl_continuation_id = m->continuation;
		}
	}
 out:
	PROC_UNLOCK(td->td_proc);
	return (error != 0 ? error : copyout(&out, (void *)address, sizeof(out)));
}

static int
xi_lifecycle_ctl(struct thread *td, void *args)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	syscallarg_t *a = args;
	struct xi_lifecycle q;
	struct sce_xi_lifecycle *lc, *stage;
	struct sce_xi_sigstate *fresh = NULL;
	struct thread *other;
	uint64_t gen, revision;
	uint32_t op = td->td_sa.code;
	size_t bytes;
	bool active = false, child, drained;
	bool completion_copy = false;
	int error;

	/* Exact scalar version/size before touching even a faulting pointer. */
	if (a[0] != XI_VERSION || a[2] != sizeof(q) || (a[1] & 7) != 0 ||
	    a[1] >= VM_MAXUSER_ADDRESS || sizeof(q) > VM_MAXUSER_ADDRESS - a[1])
		return (EINVAL);
	PROC_LOCK(td->td_proc);
	error = xi_lc_descriptor_safe(sp, a[1]) ? 0 : EINVAL;
	PROC_UNLOCK(td->td_proc);
	if (error != 0)
		return (error);
	error = copyin((void *)a[1], &q, sizeof(q));
	if (error != 0)
		return (error);
	if (q.xl_size != sizeof(q) || q.xl_version != XI_VERSION)
		return (EINVAL);
	error = xi_lc_validate(&q, &q);
	if (error != 0)
		return (error);
	if (op == XI_CTL_LIFECYCLE_BEGIN)
		return (xi_lc_begin(td, sp, &q, a[1]));
	if (op == XI_CTL_LIFECYCLE_QUIESCE && q.xl_command == XI_LIFECYCLE_QUIESCE_QUERY)
		return (xi_lc_query(td, sp, &q, a[1]));
	PROC_LOCK(td->td_proc);
	lc = sp->xi_lifecycle;
	gen = sce_thread_xi_epoch_locked(td);
	child = lc != NULL && lc->value.xl_phase == LC_PHASE(CHILD_BOOTSTRAP);
	if (child && lc->value.xl_coordinator_tid == (uint64_t)td->td_tid)
		gen = lc->value.xl_coordinator_generation;
	if (lc == NULL || gen == 0 || lc->busy) {
		PROC_UNLOCK(td->td_proc);
		return (lc != NULL && lc->busy ? EBUSY : EPROTO);
	}
	error = xi_lc_identity(lc, &q);
	if (error != 0) {
		PROC_UNLOCK(td->td_proc);
		return (error);
	}
	if (op == XI_CTL_LIFECYCLE_QUIESCE && q.xl_command == XI_LIFECYCLE_QUIESCE_WAIT) {
		if (q.xl_flags != 0 || q.xl_registration_ptr != 0 || q.xl_status != 0 ||
		    q.xl_participant_tid != 0 || q.xl_participant_generation != 0 ||
		    q.xl_participant_state != 0 || q.xl_continuation_id != 0) {
			PROC_UNLOCK(td->td_proc);
			return (EINVAL);
		}
		if (q.xl_phase == lc->value.xl_phase)
			error = msleep(lc, &td->td_proc->p_mtx, PWAIT | PCATCH, "xilife", hz / 10 + 1);
		PROC_UNLOCK(td->td_proc);
		/* Bounded sleep also services native stop/exit AST, without a
		 * pointer/ref surviving a nonreturning thread_suspend_check. */
		if (error != 0 && error != EWOULDBLOCK)
			return (error == ERESTART ? EINTR : error);
		q = (struct xi_lifecycle){ .xl_size = sizeof(q), .xl_version = XI_VERSION };
		return (xi_lc_query(td, sp, &q, a[1]));
	}
	bytes = sizeof(*lc) + lc->capacity * sizeof(lc->members[0]);
	revision = lc->revision;
	lc->busy = true;
	PROC_UNLOCK(td->td_proc);
	stage = malloc(bytes, M_SCE_DYNLIB, M_WAITOK);
	PROC_LOCK(td->td_proc);
	memcpy(stage, lc, bytes);
	if (!xi_lc_members_live(td->td_proc, lc)) {
		error = ESTALE;
		goto unlock;
	}
	if (sce_xi_lifecycle_ops == NULL) {
		error = ENOSYS;
		goto unlock;
	}
	drained = sce_xi_lifecycle_ops->drained(td->td_proc);
	if (q.xl_status != 0 && q.xl_status != lc->value.xl_status &&
	    op != XI_CTL_LIFECYCLE_ABORT) {
		error = EINVAL;
		goto unlock;
	}
	FOREACH_THREAD_IN_PROC(td->td_proc, other) {
		if ((uint64_t)other->td_tid == q.xl_participant_tid &&
		    sce_thread_xi_epoch_locked(other) == q.xl_participant_generation)
			active = sce_thread_xi_active_call_locked(other);
	}
	if (lc->value.xl_kind == XI_LIFECYCLE_KIND_EXEC &&
	    op == XI_CTL_LIFECYCLE_ARM)
		error = xi_exec_arm(&stage->value, &q, td->td_tid, gen);
	else if (lc->value.xl_kind == XI_LIFECYCLE_KIND_EXEC &&
	    op == XI_CTL_LIFECYCLE_FINISH)
		error = xi_exec_rollback(&stage->value, &q, td->td_tid, gen);
	else
		error = xi_lc_transition(stage, &q, op, td->td_tid, gen,
		    op == XI_CTL_LIFECYCLE_QUIESCE ? false : drained, active);
	/* ABORT revocation survives a lost status output. */
	if (error == 0 && op == XI_CTL_LIFECYCLE_ABORT) {
		memcpy(lc, stage, bytes);
		xi_lc_probe(lc);
		if (q.xl_status == XI_LIFECYCLE_ABORT_REASON_PROTOCOL) {
			PROC_UNLOCK(td->td_proc);
			free(stage, M_SCE_DYNLIB);
			PROC_LOCK(td->td_proc);
			sce_xi_signal_fatal(td, "XI_LIFECYCLE_PROTOCOL");
		}
	}
	if (error != 0)
		goto unlock;
	PROC_UNLOCK(td->td_proc);
	if (child) {
		/* Validate once using the normal resource validator. start_out is a
		 * reserved legacy initial-image area, never a guest continuation. */
		error = sce_xi_signal_reserve_child(td, q.xl_registration_ptr,
		    sp->xi.host_ap, lc->guest_signals, &fresh);
		if (error == 0) {
			PROC_LOCK(td->td_proc);
			if (!xi_lc_descriptor_safe(sp, a[1]) ||
			    (a[1] < q.xl_registration_ptr + sizeof(struct xi_registration) &&
			    a[1] + sizeof(q) > q.xl_registration_ptr))
				error = EINVAL;
			PROC_UNLOCK(td->td_proc);
		}
	}
	if (error == 0) {
		completion_copy = true;
		error = copyout(&stage->value, (void *)a[1], sizeof(stage->value));
	}
	if (error == EFAULT && completion_copy && op == XI_CTL_LIFECYCLE_FINISH) {
		free(stage, M_SCE_DYNLIB);
		PROC_LOCK(td->td_proc);
		sce_xi_signal_fatal(td, "XI_LIFECYCLE_COMPLETION");
	}
	PROC_LOCK(td->td_proc);
	if (error == 0 && lc->revision != revision)
		error = ESTALE;
	if (error == 0 && !xi_lc_members_live(td->td_proc, lc))
		error = ESTALE;
	if (error == 0 && stage->transport_frozen &&
	    !sce_xi_lifecycle_ops->drained(td->td_proc))
		error = EBUSY;
	if (error != 0)
		goto unlock;
	if (op == XI_CTL_LIFECYCLE_QUIESCE && q.xl_command == XI_LIFECYCLE_QUIESCE_ACK) {
		FOREACH_THREAD_IN_PROC(td->td_proc, other) {
			if ((uint64_t)other->td_tid == q.xl_participant_tid &&
			    sce_thread_xi_epoch_locked(other) == q.xl_participant_generation) {
				error = sce_xi_lifecycle_ops->ack(other, lc->value.xl_lifecycle_epoch);
				break;
			}
		}
		if (error != 0)
			goto unlock;
	}
	if (op == XI_CTL_LIFECYCLE_FINISH) {
		if (fresh != NULL) {
			error = sce_thread_xi_signal_set_locked(td, fresh);
			if (error != 0)
				goto unlock;
			fresh->ready = true;
			fresh->dispatcher = true;
			fresh = NULL;
		}
		/* Keep gate/busy in old state throughout context body/ret copyout. */
		PROC_UNLOCK(td->td_proc);
		xi_lc_complete(td, stage);
		PROC_LOCK(td->td_proc);
		if (lc->revision != revision)
			sce_xi_signal_fatal(td, "XI_LIFECYCLE_COMPLETION");
		if (child)
			sp->xi.registered = true; /* bootstrap caught gate lasts through publication */
		sce_thread_context_xi_leave_locked(td);
	}
	if (lc->value.xl_phase != stage->value.xl_phase)
		xi_lc_probe(stage);
	memcpy(lc, stage, bytes);
	lc->revision++;
	lc->busy = false;
	/* A token may have drained while the staged ACK output was unlocked.
	 * Its N progress call saw busy; cover that event after committing ACK. */
	if (op == XI_CTL_LIFECYCLE_QUIESCE)
		sce_xi_lifecycle_progress_locked(td->td_proc);
	if (op == XI_CTL_LIFECYCLE_FINISH) {
		if (child)
			signotify(td); /* fresh child transport has no inherited N epoch */
		else
			(void)sce_xi_lifecycle_ops->release(td->td_proc, lc->value.xl_lifecycle_epoch);
	}
 unlock:
	if (fresh != NULL)
		sce_xi_signal_release_locked(fresh);
	lc->busy = false;
	wakeup(lc);
	PROC_UNLOCK(td->td_proc);
	free(stage, M_SCE_DYNLIB);
	return (error);
}

/* E consumes the same record as BEGIN/ARM. Native exec owns terminal peer
 * teardown; these callbacks never acquire runtime locks or wait for ACKs. */
static int
xi_lc_exec_enter(struct thread *td)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct sce_xi_lifecycle *lc;
	uint64_t args[6];
	int error;

	memcpy(args, td->td_sa.args, sizeof(args));
	PROC_LOCK(td->td_proc);
	lc = sp->xi_lifecycle;
	if (lc == NULL || lc->busy || lc->spent || td->td_sa.code != 59 ||
	    !sce_thread_xi_active_call_locked(td))
		error = EPROTO;
	else
		error = xi_exec_consume(&lc->value, sp->xi_image_epoch, td->td_tid,
		    sce_thread_xi_epoch_locked(td), args);
	if (error == 0) {
		lc->spent = true;
		lc->revision++;
		xi_lc_probe(lc);
	}
	PROC_UNLOCK(td->td_proc);
	return (error);
}

static void
xi_lc_exec_failed(struct thread *td, int error)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct sce_xi_lifecycle *lc;

	PROC_LOCK(td->td_proc);
	lc = sp->xi_lifecycle;
	if (lc == NULL || lc->busy || lc->value.xl_coordinator_tid != (uint64_t)td->td_tid ||
	    lc->value.xl_coordinator_generation != sce_thread_xi_epoch_locked(td) ||
	    xi_exec_failed(&lc->value, error) != 0)
		sce_xi_signal_fatal(td, "XI_LIFECYCLE_COMPLETION");
	lc->revision++;
	xi_lc_probe(lc);
	(void)sce_xi_lifecycle_ops->release(td->td_proc, lc->value.xl_lifecycle_epoch);
	wakeup(lc);
	PROC_UNLOCK(td->td_proc);
}

static const struct sce_xi_exec_lifecycle_ops xi_lc_exec_ops = {
	.enter = xi_lc_exec_enter,
	.failed = xi_lc_exec_failed,
	.revoke = sce_xi_lifecycle_proc_exit
};

static void
xi_lc_install(void *arg __unused)
{
	sce_xi_lifecycle_ops = &xi_lc_signal_ops;
	sce_xi_exec_lifecycle_ops = &xi_lc_exec_ops;
}
SYSINIT(sce_xi_lifecycle, SI_SUB_EXEC, SI_ORDER_ANY + 2, xi_lc_install, NULL);

static int
xi_lifecycle_native_fork(struct thread *td, void *args __unused)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct sce_xi_lifecycle *lc;
	int error, flags;

	PROC_LOCK(td->td_proc);
	lc = sp->xi_lifecycle;
	error = xi_lc_consume(lc, td->td_tid, sce_thread_xi_epoch_locked(td));
	if (error == 0)
		xi_lc_probe(lc);
	flags = error == 0 ? lc->fork_flags : 0;
	PROC_UNLOCK(td->td_proc);
	if (error != 0)
		return (lc == NULL ? sce_xi_refused(td, ENOSYS, XI_REFUSE_NATIVE_PROC) : error);
	error = sce_xi_fork_copy(td, flags);
	PROC_LOCK(td->td_proc);
	xi_lc_native_result(lc, error, error == 0 ? td->td_retval[0] : 0);
	xi_lc_probe(lc);
	SDT_PROBE4(sce, xi, , lifecycle__native, lc->value.xl_image_epoch,
	    lc->value.xl_lifecycle_epoch, error, lc->value.xl_child_pid);
	lc->revision++;
	wakeup(lc);
	PROC_UNLOCK(td->td_proc);
	/* libthr sees one normal host return; FINISH alone renders the guest. */
	return (error == ERESTART ? EINTR : error);
}

void
sce_xi_lifecycle_fork(struct thread *td, struct proc *child, struct sce_proc *copy)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct sce_xi_lifecycle *parent, *lc;

	if (!sp->xi.translated)
		return;
	PROC_LOCK(td->td_proc);
	parent = sp->xi_lifecycle;
	KASSERT(parent != NULL && parent->spent && parent->value.xl_phase == LC_PHASE(COPYING),
	    ("XI copying fork without consumed ticket"));
	lc = parent->child_reserve;
	KASSERT(lc != NULL, ("XI missing preallocated child bootstrap"));
	parent->child_reserve = NULL;
	lc->value = parent->value;
	lc->entry = parent->entry;
	lc->fork_flags = parent->fork_flags;
	lc->guest_signals = parent->guest_signals;
	copy->xi = sp->xi;
	PROC_UNLOCK(td->td_proc);
	copy->xi.registered = false;
	copy->xi_image_epoch = xi_lc_image();
	copy->xi_lifecycle = lc;
	lc->capacity = 1;
	lc->spent = lc->committed = lc->transport_frozen = true;
	lc->value.xl_origin_image_epoch = lc->value.xl_image_epoch;
	lc->value.xl_image_epoch = copy->xi_image_epoch;
	lc->value.xl_phase = LC_PHASE(CHILD_BOOTSTRAP);
	lc->value.xl_outcome = LC_OUT(CHILD);
	lc->value.xl_child_pid = child->p_pid;
	lc->value.xl_coordinator_tid = FIRST_THREAD_IN_PROC(child)->td_tid;
	/* Bootstrap capability is kernel-issued and replaced by a fresh normal
	 * signal registration generation at FINISH; never a parent authority. */
	lc->value.xl_coordinator_generation = xi_lc_image();
	lc->value.xl_participant_count = lc->value.xl_quiescent_count = 1;
	lc->members[0] = (struct xi_lifecycle_member){
	    .tid = lc->value.xl_coordinator_tid, .generation = lc->value.xl_coordinator_generation,
	    .state = LC_PART(REBOUND) };
	xi_lc_probe(lc);
	/* No write to child->td_frame: fork_return/libthr own host PC/SP/TLS/FP. */
}

/* A synchronous test-only bridge. Bind to K's CURRENT image/epoch, including
 * the bootstrap caller before FINISH installs its fresh registration. Reports
 * cannot authorize ARM, acknowledge a member, consume a token or import state. */
static int
xi_m3t3_report(struct thread *td, syscallarg_t *a)
{
	struct sce_proc *sp = td->td_proc->p_emuldata;
	struct sce_xi_lifecycle *lc;
	uint64_t ids[2];
	unsigned stage = a[0] - XI_REPORT_M3T3_BASE;

	if (sp == NULL || (sp->xi.start.xs_flags & XI_START_M3_WITNESS) == 0 ||
		stage == 0 || stage > 25)
		return (EINVAL);
	PROC_LOCK(td->td_proc);
	lc = sp->xi_lifecycle;
	if ((!sp->xi.registered || sce_thread_xi_epoch_locked(td) == 0) &&
		!(lc != NULL && lc->value.xl_phase == LC_PHASE(CHILD_BOOTSTRAP) &&
		lc->value.xl_coordinator_tid == (uint64_t)td->td_tid)) {
		PROC_UNLOCK(td->td_proc);
		return (EINVAL);
	}
	ids[0] = sp->xi_image_epoch;
	ids[1] = lc != NULL ? lc->value.xl_lifecycle_epoch : 0;
	/* Execution is useful before BEGIN too. Original held-call completion and
	 * renewed host activity retain the released transaction's epoch. These
	 * scalar observations grant no lifecycle authority or new epoch. */
	if (stage == 10 || stage == 19 || stage == 21 || (lc != NULL &&
	    lc->value.xl_lifecycle_epoch != 0 && (stage == 4 || stage == 5 ||
	    stage == 25 || lc->value.xl_phase != LC_PHASE(RELEASED))))
		SDT_PROBE5(sce, xi, , m3t3__runtime, stage, a[1], a[2], a[3], ids);
	PROC_UNLOCK(td->td_proc);
	return (0);
}
