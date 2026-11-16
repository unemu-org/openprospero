/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Kernel-private XI v5 copying lifecycle transitions. Also executed by host
 * adapter tests. Callers serialize, stage a private copy, then commit only
 * after successful output. No user pointer is authority in this record.
 */
#ifndef _COMPAT_SCE_XI_LIFECYCLE_H_
#define _COMPAT_SCE_XI_LIFECYCLE_H_

#define LC_PHASE(x) XI_LIFECYCLE_PHASE_ ## x
#define LC_OUT(x) XI_LIFECYCLE_OUTCOME_ ## x
#define LC_PART(x) XI_LIFECYCLE_PARTICIPANT_ ## x
#define LC_F(x) XI_LIFECYCLE_F_ ## x

struct xi_lifecycle_member {
	uint64_t tid, generation, continuation;
	uint32_t state;
	uint64_t flags;
};

struct sce_xi_lifecycle {
	struct xi_lifecycle value;
	struct xi_ctx entry;
	uint64_t revision;
	uint32_t capacity;
	int fork_flags;
	bool busy, spent, committed, guest_signals, transport_frozen;
	struct sce_xi_lifecycle *child_reserve; /* preallocated before ARM */
	/* No thread pointers: live membership is revalidated against registration
	 * generations, and detach is committed under the same PROC lock. */
	struct xi_lifecycle_member members[];
};

static bool
xi_lc_gated(const struct sce_xi_lifecycle *lc)
{
	return (lc != NULL && lc->value.xl_phase != LC_PHASE(IDLE) &&
	    lc->value.xl_phase != LC_PHASE(RELEASED));
}

static struct xi_lifecycle_member *
xi_lc_member(struct sce_xi_lifecycle *lc, uint64_t tid, uint64_t gen)
{
	uint64_t i;

	for (i = 0; i < lc->value.xl_participant_count; i++)
		if (lc->members[i].tid == tid && lc->members[i].generation == gen)
			return (&lc->members[i]);
	return (NULL);
}

static int
xi_lc_missing_member(const struct sce_xi_lifecycle *lc, uint64_t tid)
{
	uint64_t i;

	for (i = 0; i < lc->value.xl_participant_count; i++)
		if (lc->members[i].tid == tid)
			return (ESTALE);
	return (ESRCH);
}

/* Match the Sony adapter's validation order. Only the two existing copying
 * shapes are admitted; shared VM is never silently converted to copying. */
static int
xi_lc_fork_flags(uint32_t kind, uint64_t arg, int *flags)
{
	uint32_t f;

	if (kind == XI_LIFECYCLE_KIND_FORK) {
		*flags = RFPROC | RFFDG;
		return (0);
	}
	if (kind != XI_LIFECYCLE_KIND_RFORK || arg > UINT32_MAX)
		return (EINVAL);
	f = (uint32_t)arg;
	if ((f & RFPROC) == 0 || (f & (RFMEM | RFCFDG | RFFDG)) == 0 ||
	    (f & ~(RFPROC | RFMEM | RFCFDG | RFFDG)) != 0 ||
	    (f & (RFCFDG | RFFDG)) == (RFCFDG | RFFDG))
		return (EINVAL);
	if ((f & RFMEM) != 0)
		return (ENOSYS);
	*flags = (int)f;
	return (0);
}

/* Output fields may be echoed only verbatim. Requests must otherwise zero
 * unused selectors/claims; command-specific validation follows. */
static int
xi_lc_validate(const struct xi_lifecycle *q, const struct xi_lifecycle *v)
{
	unsigned i;

	if (q->xl_size != sizeof(*q) || q->xl_version != XI_VERSION ||
	    q->xl_reserved0 != 0 || (q->xl_flags & ~XI_LIFECYCLE_F_MASK) != 0 ||
	    q->xl_kind > XI_LIFECYCLE_KIND_EXEC ||
	    q->xl_phase > LC_PHASE(CHILD_BOOTSTRAP) ||
	    q->xl_outcome > LC_OUT(GUEST_FAILED) || q->xl_participant_state > LC_PART(REBOUND))
		return (EINVAL);
	for (i = 0; i < 7; i++)
		if (q->xl_reserved[i] != 0)
			return (EINVAL);
#define LC_ECHO(field) if (q->field != 0 && q->field != v->field) return (EPROTO)
	LC_ECHO(xl_kind); LC_ECHO(xl_guest_number);
	LC_ECHO(xl_outcome); LC_ECHO(xl_participant_count);
	LC_ECHO(xl_quiescent_count); LC_ECHO(xl_child_pid);
	LC_ECHO(xl_origin_image_epoch); LC_ECHO(xl_native_error);
	for (i = 0; i < 6; i++)
		if (q->xl_guest_args[i] != 0 && q->xl_guest_args[i] != v->xl_guest_args[i])
			return (EPROTO);
#undef LC_ECHO
	return (0);
}

static int
xi_lc_identity(const struct sce_xi_lifecycle *lc, const struct xi_lifecycle *q)
{
	const struct xi_lifecycle *v = &lc->value;

	if (q->xl_image_epoch != v->xl_image_epoch ||
	    q->xl_lifecycle_epoch != v->xl_lifecycle_epoch ||
	    q->xl_coordinator_tid != v->xl_coordinator_tid ||
	    q->xl_coordinator_generation != v->xl_coordinator_generation)
		return (ESTALE);
	return (xi_lc_validate(q, v));
}

static bool
xi_lc_all_rebound(const struct sce_xi_lifecycle *lc)
{
	uint64_t i;

	for (i = 0; i < lc->value.xl_participant_count; i++)
		if (lc->members[i].state != LC_PART(REBOUND) &&
		    lc->members[i].state != LC_PART(DETACHED))
			return (false);
	return (true);
}

/* Production mutation adapter: acts on staged storage only. verified_active
 * is a kernel observation, not a coordinator's assertion. */
static int
xi_lc_transition(struct sce_xi_lifecycle *lc, const struct xi_lifecycle *q,
    uint32_t op, uint64_t tid, uint64_t gen, bool drained, bool verified_active)
{
	struct xi_lifecycle *v = &lc->value;
	struct xi_lifecycle_member *m;
	bool coordinator;
	int error;

	error = xi_lc_identity(lc, q);
	if (error != 0)
		return (error);
	coordinator = tid == v->xl_coordinator_tid && gen == v->xl_coordinator_generation;
	if (v->xl_phase == LC_PHASE(RELEASED))
		return (EALREADY);
	if (op != XI_CTL_LIFECYCLE_QUIESCE && !coordinator)
		return (EPROTO);
	if (op == XI_CTL_LIFECYCLE_ARM && (v->xl_phase == LC_PHASE(ARMED) || lc->spent))
		return (EALREADY);
	if (op == XI_CTL_LIFECYCLE_ABORT && v->xl_phase == LC_PHASE(ABORTING))
		return (EALREADY);
	if (q->xl_phase != v->xl_phase) {
		m = xi_lc_member(lc, q->xl_participant_tid, q->xl_participant_generation);
		if (op == XI_CTL_LIFECYCLE_QUIESCE && q->xl_command == XI_LIFECYCLE_QUIESCE_ACK &&
		    m != NULL && m->state != LC_PART(RUNNING) && m->state != LC_PART(DETACHED))
			return (EALREADY);
		return (EPROTO);
	}
	if (op != XI_CTL_LIFECYCLE_FINISH && q->xl_registration_ptr != 0)
		return (EINVAL);
	if (op != XI_CTL_LIFECYCLE_ABORT && q->xl_status != 0 &&
	    q->xl_status != v->xl_status)
		return (EINVAL);
	if (op != XI_CTL_LIFECYCLE_QUIESCE && op != XI_CTL_LIFECYCLE_FINISH &&
	    (q->xl_participant_tid != 0 || q->xl_participant_generation != 0 ||
	    q->xl_participant_state != 0 || q->xl_continuation_id != 0))
		return (EINVAL);
	switch (op) {
	case XI_CTL_LIFECYCLE_QUIESCE:
		m = xi_lc_member(lc, q->xl_participant_tid, q->xl_participant_generation);
		if (m == NULL)
			return (xi_lc_missing_member(lc, q->xl_participant_tid));
		if (q->xl_command == XI_LIFECYCLE_QUIESCE_ACK) {
			if (m->state != LC_PART(RUNNING))
				return (EALREADY);
			if (v->xl_phase != LC_PHASE(QUIESCING) || q->xl_continuation_id == 0 ||
			    (q->xl_flags != (LC_F(SAVED) | LC_F(ENGINE_INDEPENDENT)) &&
			    q->xl_flags != (LC_F(SAVED) | LC_F(ENGINE_INDEPENDENT) | LC_F(TOKENS_DRAINED))))
				return (EPROTO);
			if (q->xl_participant_state != LC_PART(SAVED) &&
			    q->xl_participant_state != LC_PART(ACTIVE_CALL) &&
			    q->xl_participant_state != LC_PART(HELD))
				return (EINVAL);
			if (tid != m->tid || gen != m->generation) {
				if (!coordinator || !verified_active || q->xl_participant_state != LC_PART(ACTIVE_CALL))
					return (EPROTO);
			}
			m->continuation = q->xl_continuation_id;
			m->state = q->xl_participant_state;
			m->flags = q->xl_flags;
			v->xl_quiescent_count++;
			if (v->xl_quiescent_count == v->xl_participant_count && drained) {
				v->xl_phase = LC_PHASE(FROZEN);
				lc->transport_frozen = true;
			}
		} else if (q->xl_command == XI_LIFECYCLE_QUIESCE_REBOUND) {
			if (m->state == LC_PART(REBOUND))
				return (EALREADY);
			if ((v->xl_phase != LC_PHASE(REBUILDING) && v->xl_phase != LC_PHASE(ABORTING)) ||
			    q->xl_participant_state != LC_PART(REBOUND) ||
			    q->xl_flags != (LC_F(REBUILT) | LC_F(ENGINE_INDEPENDENT)) ||
			    q->xl_continuation_id == 0 ||
			    (m->continuation != 0 && q->xl_continuation_id != m->continuation) ||
			    (m->continuation == 0 && v->xl_phase != LC_PHASE(ABORTING)) ||
			    ((tid != m->tid || gen != m->generation) &&
			    !(coordinator && verified_active && m->state == LC_PART(ACTIVE_CALL))))
				return (EPROTO);
			m->continuation = q->xl_continuation_id;
			m->state = LC_PART(REBOUND);
		} else
			return (EINVAL);
		break;
	case XI_CTL_LIFECYCLE_ARM:
		if (q->xl_command != 0 || q->xl_flags != (LC_F(SAVED) |
		    LC_F(ENGINE_INDEPENDENT) | LC_F(TOKENS_DRAINED) | LC_F(ENGINE_DISPOSED)))
			return (EINVAL);
		if (lc->spent)
			return (EALREADY);
		if (v->xl_phase != LC_PHASE(FROZEN) || !drained ||
		    v->xl_quiescent_count != v->xl_participant_count)
			return (EPROTO);
		v->xl_phase = LC_PHASE(ARMED);
		break;
	case XI_CTL_LIFECYCLE_ABORT:
		if (q->xl_command != 0 || q->xl_flags != 0 ||
		    q->xl_status < XI_LIFECYCLE_ABORT_REASON_RESOURCE ||
		    q->xl_status > XI_LIFECYCLE_ABORT_REASON_PROTOCOL)
			return (EINVAL);
		if (lc->committed || lc->spent || v->xl_phase == LC_PHASE(CHILD_BOOTSTRAP))
			return (EPROTO);
		if (v->xl_phase == LC_PHASE(ABORTING))
			return (EALREADY);
		lc->spent = true; /* durably revoked even if abort copyout fails */
		v->xl_status = q->xl_status == XI_LIFECYCLE_ABORT_REASON_RESOURCE ? ENOMEM : EINTR;
		v->xl_outcome = LC_OUT(ABORTED);
		v->xl_phase = LC_PHASE(ABORTING);
		break;
	case XI_CTL_LIFECYCLE_FINISH:
		if (q->xl_flags != (LC_F(REBUILT) | LC_F(TOKENS_DRAINED)) || !drained)
			return (EPROTO);
		if (q->xl_command == XI_LIFECYCLE_FINISH_ROLLBACK) {
			if (v->xl_phase != LC_PHASE(ABORTING) || !xi_lc_all_rebound(lc))
				return (EPROTO);
		} else if (q->xl_command == XI_LIFECYCLE_FINISH_COMMIT) {
			if ((v->xl_phase != LC_PHASE(REBUILDING) && v->xl_phase != LC_PHASE(CHILD_BOOTSTRAP)) ||
			    !xi_lc_all_rebound(lc))
				return (EPROTO);
		} else
			return (EINVAL);
		if (v->xl_phase == LC_PHASE(CHILD_BOOTSTRAP)) {
			if (q->xl_registration_ptr == 0 || q->xl_participant_tid != tid ||
			    q->xl_participant_generation != gen)
				return (EPROTO);
		} else if (q->xl_registration_ptr != 0 || q->xl_participant_tid != 0 ||
		    q->xl_participant_generation != 0)
			return (EINVAL);
		if (q->xl_participant_state != 0 || q->xl_continuation_id != 0)
			return (EINVAL);
		v->xl_phase = LC_PHASE(RELEASED);
		break;
	default:
		return (EINVAL);
	}
	v->xl_flags = 0;
	return (0);
}

/* Atomic native admission. Failure, including fork1 ERESTART, consumes the
 * same ticket. The kernel result is recorded independently of child liveness. */
static int
xi_lc_consume(struct sce_xi_lifecycle *lc, uint64_t tid, uint64_t gen)
{
	if (lc == NULL || lc->value.xl_phase != LC_PHASE(ARMED) || lc->busy ||
	    (lc->value.xl_kind != XI_LIFECYCLE_KIND_FORK &&
	    lc->value.xl_kind != XI_LIFECYCLE_KIND_RFORK) ||
	    lc->value.xl_coordinator_tid != tid || lc->value.xl_coordinator_generation != gen)
		return (EPROTO);
	if (lc->spent)
		return (EALREADY);
	lc->spent = true;
	lc->value.xl_phase = LC_PHASE(COPYING);
	return (0);
}

static void
xi_lc_native_result(struct sce_xi_lifecycle *lc, int error, uint64_t pid)
{
	lc->value.xl_native_error = error;
	lc->value.xl_status = error == ERESTART ? 0 : (uint32_t)error;
	lc->committed = error == 0;
	lc->value.xl_child_pid = error == 0 ? pid : 0;
	lc->value.xl_outcome = error == 0 ? LC_OUT(PARENT) : LC_OUT(NATIVE_FAILED);
	lc->value.xl_phase = LC_PHASE(REBUILDING);
}

#endif
