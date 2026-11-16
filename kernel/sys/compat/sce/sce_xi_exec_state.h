/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Terminal branch of K's single XI lifecycle record. K validates the common
 * descriptor layout/echo masks and serializes/stages mutations under PROC.
 * These helpers never create a second ticket or wait for copying members.
 */
#ifndef _COMPAT_SCE_SCE_XI_EXEC_STATE_H_
#define _COMPAT_SCE_SCE_XI_EXEC_STATE_H_

static int
xi_exec_identity(const struct xi_lifecycle *v, uint64_t image, uint64_t tid,
    uint64_t generation)
{
	if (v->xl_kind != XI_LIFECYCLE_KIND_EXEC || v->xl_guest_number != 59 ||
	    v->xl_image_epoch == 0 || v->xl_lifecycle_epoch == 0)
		return (EPROTO);
	if (image != v->xl_image_epoch || generation != v->xl_coordinator_generation)
		return (ESTALE);
	if (tid != v->xl_coordinator_tid || generation == 0)
		return (EPROTO);
	return (0);
}

static int
xi_exec_arm(struct xi_lifecycle *v, const struct xi_lifecycle *q,
    uint64_t tid, uint64_t generation)
{
	int error;

	error = xi_exec_identity(v, q->xl_image_epoch, tid, generation);
	if (error != 0)
		return (error);
	if (q->xl_lifecycle_epoch != v->xl_lifecycle_epoch ||
	    q->xl_coordinator_tid != v->xl_coordinator_tid ||
	    q->xl_coordinator_generation != v->xl_coordinator_generation)
		return (ESTALE);
	if (v->xl_phase == XI_LIFECYCLE_PHASE_ARMED ||
	    v->xl_phase == XI_LIFECYCLE_PHASE_EXECUTING ||
	    v->xl_phase == XI_LIFECYCLE_PHASE_RELEASED)
		return (EALREADY);
	if (v->xl_phase != XI_LIFECYCLE_PHASE_PREPARING || q->xl_phase != v->xl_phase)
		return (EPROTO);
	if (q->xl_command != 0 || q->xl_flags != XI_LIFECYCLE_F_EXEC_TERMINAL ||
	    q->xl_participant_tid != 0 || q->xl_participant_generation != 0 ||
	    q->xl_participant_state != 0 || q->xl_continuation_id != 0 ||
	    q->xl_registration_ptr != 0)
		return (EINVAL);
	v->xl_phase = XI_LIFECYCLE_PHASE_ARMED;
	return (0);
}

/* EXEC's old generation was retained. A pre-consume ABORT still needs the
 * explicit usability assertion, but no stopped peer REBOUND is required. */
static int
xi_exec_rollback(struct xi_lifecycle *v, const struct xi_lifecycle *q,
    uint64_t tid, uint64_t generation)
{
	int error;

	error = xi_exec_identity(v, q->xl_image_epoch, tid, generation);
	if (error != 0)
		return (error);
	if (q->xl_lifecycle_epoch != v->xl_lifecycle_epoch ||
	    q->xl_coordinator_tid != v->xl_coordinator_tid ||
	    q->xl_coordinator_generation != v->xl_coordinator_generation)
		return (ESTALE);
	if (v->xl_phase != XI_LIFECYCLE_PHASE_ABORTING || q->xl_phase != v->xl_phase)
		return (EPROTO);
	if (q->xl_command != XI_LIFECYCLE_FINISH_ROLLBACK ||
	    q->xl_flags != (XI_LIFECYCLE_F_REBUILT | XI_LIFECYCLE_F_TOKENS_DRAINED) ||
	    q->xl_registration_ptr != 0 || q->xl_participant_tid != 0 ||
	    q->xl_participant_generation != 0 || q->xl_participant_state != 0 ||
	    q->xl_continuation_id != 0)
		return (EINVAL);
	v->xl_phase = XI_LIFECYCLE_PHASE_RELEASED;
	return (0);
}

/* Called by the installed enter callback. args are the kernel-fetched guest59
 * arguments, matched against the immutable BEGIN publication, not a fresh
 * user descriptor. Consumed exactly once; no host instruction replay. */
static int
xi_exec_consume(struct xi_lifecycle *v, uint64_t image, uint64_t tid,
    uint64_t generation, const uint64_t args[6])
{
	int error;
	unsigned i;

	error = xi_exec_identity(v, image, tid, generation);
	if (error != 0)
		return (error);
	if (v->xl_phase == XI_LIFECYCLE_PHASE_EXECUTING ||
	    v->xl_phase == XI_LIFECYCLE_PHASE_RELEASED)
		return (EALREADY);
	if (v->xl_phase != XI_LIFECYCLE_PHASE_ARMED)
		return (EPROTO);
	for (i = 0; i < 6; i++)
		if (args[i] != v->xl_guest_args[i])
			return (EPROTO);
	v->xl_phase = XI_LIFECYCLE_PHASE_EXECUTING;
	return (0);
}

/* Called only AFTER E's retval published the original guest error/restart.
 * Successful/postcommit exec has no old transaction release/completion. K's
 * installed callback performs native signotify/wakeup after this transition. */
static int
xi_exec_failed(struct xi_lifecycle *v, int error)
{
	if (v->xl_kind != XI_LIFECYCLE_KIND_EXEC ||
	    v->xl_phase != XI_LIFECYCLE_PHASE_EXECUTING)
		return (EPROTO);
	if (error == 0 || error == EJUSTRETURN || (error < 0 && error != ERESTART))
		return (EPROTO);
	v->xl_native_error = error;
	v->xl_status = error == ERESTART ? 0 : (uint32_t)error;
	v->xl_outcome = XI_LIFECYCLE_OUTCOME_NATIVE_FAILED;
	v->xl_child_pid = 0;
	v->xl_flags = 0;
	v->xl_phase = XI_LIFECYCLE_PHASE_RELEASED;
	return (0);
}
#endif
