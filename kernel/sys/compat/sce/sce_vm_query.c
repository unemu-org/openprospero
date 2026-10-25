/*- SPDX-License-Identifier: BSD-2-Clause */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/lock.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/sysent.h>
#include <vm/vm.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_object.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_vm_query.h>
#include <compat/orbis/orbis_proto.h>

/* Boot VideoOut requires 572 to establish actual direct-memory backing.
 * Keep the subset in memory policy, independent of the graphics devices.
 * READ fields +0..32; ASSUMED errors for unsupported modes/range kinds. */
int
sys_orbis_virtual_query(struct thread *td, struct orbis_virtual_query_args *uap)
{
	struct sce_vm_query reply = {0};
	struct sce_aspace *space;
	struct sce_mmap_attr *attr;
	vm_map_t map = &td->td_proc->p_vmspace->vm_map;
	vm_map_entry_t entry;
	uintptr_t address = (uintptr_t)uap->addr;
	unsigned unit, type;
	int error;

	if (sce_exec_sysvec == NULL || td->td_proc->p_sysent != sce_exec_sysvec)
		return (EPERM);
	if (uap->flags != 0 || uap->size != sizeof(reply))
		return (EINVAL);
	space = sce_proc_get(td->td_proc)->aspace;
	error = sce_aspace_xlock(space);
	if (error != 0)
		return (error);
	vm_map_lock_read(map);
	error = EFAULT;
	if (address == UINTPTR_MAX || !vm_map_range_valid(map, address, address + 1) ||
	    !vm_map_lookup_entry(map, address, &entry) ||
	    (entry->eflags & (MAP_ENTRY_GUARD | MAP_ENTRY_IS_SUB_MAP)))
		goto unlock;
	error = EOPNOTSUPP;
	TAILQ_FOREACH(attr, &space->mmap_attrs, link) {
		if (attr->start > address)
			break;
		if (attr->end <= address)
			continue;
		if (attr->kind != SCE_MMAP_DIRECT)
			break;
		/* Metadata alone cannot establish a direct alias: match the live
		 * VM object against this aspace's dmem backing objects. */
		for (unit = 0; unit < SCE_DMEM_UNITS; unit++) {
			for (type = 0; type < SCE_DMEM_TYPES; type++) {
				if (entry->object.vm_object == NULL ||
				    entry->object.vm_object != space->dmem[unit].objects[type])
					continue;
				reply.start = MAX(attr->start, entry->start);
				reply.end = MIN(attr->end, entry->end);
				reply.offset = entry->offset + reply.start - entry->start;
				reply.prot = entry->protection | attr->gpu_prot;
				reply.mtype = attr->mtype == SCE_MTYPE_NONE ? (int)type : attr->mtype;
				reply.flags = 2; /* READ direct flag bit 1. */
				memcpy(reply.name, attr->name, sizeof(reply.name));
				error = 0;
				goto unlock;
			}
		}
		break;
	}
unlock:
	vm_map_unlock_read(map);
	sx_xunlock(&space->lock);
	if (error == 0)
		error = copyout(&reply, uap->info, sizeof(reply));
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}
