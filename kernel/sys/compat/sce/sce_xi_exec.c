/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Terminal exec uses native single-threading/VM ownership, never a cooperative
 * engine barrier. No old-image runtime cleanup may follow successful exec.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/osd.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/signalvar.h>
#include <sys/sysproto.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_xi_exec.h>

/* Independent of sce_thread and sce_proc: sv_onexec_old destroys both. The
 * current thread alone reads/writes this slot. OSD owns its small reservation;
 * the values are static markers with no destructor or old-image pointer. */
const struct sce_xi_exec_lifecycle_ops *sce_xi_exec_lifecycle_ops;
static u_int xi_exec_slot;
static char xi_exec_entered, xi_exec_committed;

static void
xi_exec_init(void *arg __unused)
{
	xi_exec_slot = osd_thread_register(NULL);
}
SYSINIT(sce_xi_exec, SI_SUB_EXEC, SI_ORDER_FIRST, xi_exec_init, NULL);

static void
xi_exec_uninit(void *arg __unused)
{
	osd_thread_deregister(xi_exec_slot);
}
SYSUNINIT(sce_xi_exec, SI_SUB_EXEC, SI_ORDER_FIRST, xi_exec_uninit, NULL);

int
sce_xi_execve(struct thread *td, void *args)
{
	void **reserve;
	int error;

	/* Allocate before consuming the intent and before native single-threading.
	 * K must reject unticketed guest59; native exec remains refused separately. */
	if (sce_xi_exec_lifecycle_ops == NULL)
		return (ENOSYS);
	reserve = osd_reserve(xi_exec_slot);
	error = sce_xi_exec_lifecycle_ops->enter(td);
	if (error != 0) {
		osd_free_reserved(reserve);
		return (error);
	}
	osd_thread_set_reserved(td, xi_exec_slot, reserve, &xi_exec_entered);
	/* sys_execve owns pre/post_execve and native SIGABRT after VM commit.
	 * On failure, retval publishes once then releases the lifecycle gate. */
	return (sys_execve(td, args));
}

void
sce_xi_exec_proc_exit(struct proc *p)
{
	if (sce_xi_exec_lifecycle_ops != NULL)
		sce_xi_exec_lifecycle_ops->revoke(p);
}

void
sce_xi_exec_commit(struct thread *td)
{
	/* exec_new_vmspace calls sv_onexec_old even when it reuses the map or
	 * the destination has the same sysvec/name. No emuldata identity test. */
	if (osd_thread_get(td, xi_exec_slot) == &xi_exec_entered)
		osd_thread_set_reserved(td, xi_exec_slot, NULL, &xi_exec_committed);
	/* Revoke before the old thread/signal/process records are detached. */
	sce_xi_exec_proc_exit(td->td_proc);
}

bool
sce_xi_exec_replaced(struct thread *td, int error)
{
	if (osd_thread_get(td, xi_exec_slot) != &xi_exec_committed)
		return (false);
	/* Native postcommit errors normally die in kern_exec with SIGABRT. If
	 * that invariant breaks, never reach an old context or a new entry with
	 * an ordinary errno. A native destination uses its own retval hook. */
	if (error != EJUSTRETURN) {
		PROC_LOCK(td->td_proc);
		sigexit(td, SIGABRT);
	}
	osd_thread_del(td, xi_exec_slot);
	return (true);
}

void
sce_xi_exec_failed(struct thread *td, int error)
{
	if (osd_thread_get(td, xi_exec_slot) != &xi_exec_entered)
		return;
	KASSERT(error != EJUSTRETURN, ("XI exec success without commit"));
	osd_thread_del(td, xi_exec_slot);
	/* Publication precedes release. ERESTART is a guest restart image, never
	 * a host replay or another consumption of the spent intent. */
	sce_xi_exec_lifecycle_ops->failed(td, error);
}
