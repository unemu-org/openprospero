/*- SPDX-License-Identifier: BSD-2-Clause
 * 648/675 launch notifications and the empty 2 MiB page reservation.
 * READ: libkernel_sys +0x1ee90/+0x15990, SysCore +0x1f5bb..+0x1fa23.
 * Evidence, unknown consumers and ASSUMED policy: docs/research/s28-launch.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/lock.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/syslog.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

static void
launch_log(struct thread *td, u_int bit, const char *why)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);

	if (!atomic_testandset_int(&sp->launch_logged, bit))
		log(LOG_WARNING, "sce: pid %d (%s): launch: %s\n",
		    td->td_proc->p_pid, td->td_proc->p_comm, why);
}

int
sys_orbis_app_state_change(struct thread *td,
    struct orbis_app_state_change_args *uap)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	uint32_t bit;
	int error = 0;

	/* READ: the public wrapper rejects everything outside 1..8. */
	if (uap->state < 1 || uap->state > 8) {
		launch_log(td, 0, "648 unknown state");
		return (EINVAL);
	}
	sx_xlock(&sp->lock);
	/* ASSUMED: the observed caller is the system app manager. This is
	 * a record of its notifications, not authority over a title's process.
	 */
	if (sp->title || sp->ptype != 2)
		error = EPERM;
	else {
		bit = 1U << ((uap->state - 1) / 2);
		sp->launch.last_state = uap->state;
		if ((uap->state & 1) != 0)
			sp->launch.active |= bit;
		else
			sp->launch.active &= ~bit;
	}
	sx_xunlock(&sp->lock);
	if (error != 0)
		launch_log(td, 1, "648 requires a system process");
	else
		td->td_retval[0] = 0;
	return (error);
}

int
sys_orbis_reserve_2mb_page(struct thread *td,
    struct orbis_reserve_2mb_page_args *uap)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	int error = 0;

	/* READ caller: two mode bits. No guessed rounding or byte-to-page
	 * conversion. ASSUMED supported bound: zero bytes for every budget.
	 * SysCore checks any nonzero return and fails createApp cleanly.
	 */
	if (uap->mode < 0 || uap->mode > 3) {
		launch_log(td, 2, "675 unknown mode");
		return (EINVAL);
	}
	sx_xlock(&sp->lock);
	if (sp->title || sp->ptype != 2)
		error = EPERM;
	else if (uap->amount != 0)
		error = EOPNOTSUPP;
	else {
		sp->launch.zero_seen = true;
		sp->launch.zero_mode = uap->mode;
	}
	sx_xunlock(&sp->lock);
	if (error == EPERM)
		launch_log(td, 3, "675 requires a system process");
	else if (error != 0)
		launch_log(td, 4, "675 nonzero reservation unsupported");
	else
		td->td_retval[0] = 0;
	return (error);
}
