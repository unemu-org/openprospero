/*- SPDX-License-Identifier: BSD-2-Clause
 * 615/616: retail output boundaries; native accounting/visibility policy.
 * Evidence and ASSUMED mappings: docs/research/t3-service-syscalls.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/imgact.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/sysent.h>
#include <vm/vm.h>
#include <vm/vm_extern.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <compat/sce/sce.h>
#include <compat/orbis/orbis_proto.h>

/* pfind/tdfind return PROC_LOCK held. Never copy to user memory under it.
 * Foreign/native targets and special IDs are unmeasured: expose only visible
 * live Sony images using the native jail/credential visibility checks.
 */
static int
sce_info_visible(struct thread *td, struct proc *p)
{

	if (sce_exec_sysvec == NULL || p->p_sysent != sce_exec_sysvec ||
	    p->p_state != PRS_NORMAL || (p->p_flag & P_WEXIT) != 0)
		return (ESRCH);
	return (p == td->td_proc ? 0 : p_cansee(td, p));
}

int
sys_orbis_thr_get_name(struct thread *td, struct orbis_thr_get_name_args *uap)
{
	char name[MAXCOMLEN + 1];
	struct thread *target;
	struct proc *p;
	int error;

	if (uap->id <= 0)
		return (ESRCH);
	if (uap->id >= 100000) {
		target = tdfind(uap->id, -1);
		if (target == NULL)
			return (ESRCH);
		p = target->td_proc;
		error = sce_info_visible(td, p);
		if (error == 0)
			strlcpy(name, target->td_name, sizeof(name));
	} else {
		p = pfind(uap->id);
		if (p == NULL)
			return (ESRCH);
		error = sce_info_visible(td, p);
		if (error == 0)
			strlcpy(name, p->p_comm, sizeof(name));
	}
	PROC_UNLOCK(p);
	if (error == 0)
		error = copyout(name, uap->name, strlen(name) + 1);
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}

int
sys_orbis_get_resident_fmem_count(struct thread *td,
    struct orbis_get_resident_fmem_count_args *uap)
{
	struct vmspace *vm;
	struct proc *p;
	uint64_t resident, total;
	int error;

	if (uap->pid <= 0)
		return (ESRCH);
	error = pget(uap->pid, PGET_NOTWEXIT | PGET_NOTID, &p);
	if (error != 0)
		return (error);
	/* As in 603, pin lifetime and exclude exec while checking credentials
	 * and acquiring the VM snapshot. No sleeping VM lock under PROC_LOCK.
	 */
	_PHOLD(p);
	execve_block_wait(td, p);
	error = sce_info_visible(td, p);
	if (error == 0) {
		PROC_UNLOCK(p);
		vm = vmspace_acquire_ref(p);
		PROC_LOCK(p);
	} else
		vm = NULL;
	execve_unblock(td, p);
	_PRELE(p);
	PROC_UNLOCK(p);
	if (error != 0)
		return (error);
	if (vm == NULL)
		return (ESRCH);
	/* ASSUMED reporting approximation: existing Sony range metadata does
	 * not account for CPU-only anonymous allocations, COW or residency.
	 * Use native live RSS and mapped virtual bytes, in Sony 16 KiB frames.
	 * This includes images/direct mappings/reservations; it is NOT exact
	 * flexible-memory budget accounting or an allocation/enforcement limit.
	 */
	vm_map_lock_read(&vm->vm_map);
	resident = howmany((uint64_t)vmspace_resident_count(vm) * PAGE_SIZE,
	    SCE_PAGE_SIZE);
	total = howmany((uint64_t)vm->vm_map.size, SCE_PAGE_SIZE);
	vm_map_unlock_read(&vm->vm_map);
	vmspace_free(vm);
	/* MEASURED sequential copies: first survives a fault on the second. */
	error = copyout(&resident, uap->resident, sizeof(resident));
	if (error == 0)
		error = copyout(&total, uap->total, sizeof(total));
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}
