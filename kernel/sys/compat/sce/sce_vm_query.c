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

/* Snapshot under the VM lock; serialize explicitly after unlocking. */
static int
sce_vm_query_entry(struct sce_aspace *sa, vm_map_entry_t entry,
    uintptr_t address, struct sce_vm_query *reply)
{
	struct sce_mmap_attr *attr;

	if ((entry->eflags & MAP_ENTRY_IS_SUB_MAP) != 0)
		return (EOPNOTSUPP);
	reply->start = entry->start;
	reply->end = entry->end;
	TAILQ_FOREACH(attr, &sa->mmap_attrs, link) {
		if (attr->start > address) {
			reply->end = MIN(reply->end, attr->start);
			break;
		}
		if (attr->end <= address) {
			reply->start = MAX(reply->start, attr->end);
			continue;
		}
		reply->start = MAX(attr->start, entry->start);
		reply->end = MIN(attr->end, entry->end);
		if (attr->kind == SCE_MMAP_RESERVATION ||
		    (entry->eflags & MAP_ENTRY_GUARD) != 0) {
			/* MEASURED t2_dmem_share.expected line 96 pregrant: unbacked range.
			 * ASSUMED 588 name readback; default anon naming awaits experiment 4. */
			reply->flags = 0x01;
			memcpy(reply->name, attr->name, sizeof(reply->name));
			return (0);
		}
		/* ASSUMED flexible/stack/pool refusal (console experiment 4). */
		if (attr->kind != SCE_MMAP_DIRECT)
			return (EOPNOTSUPP);
		/* The live entry owns its object ref, including foreign aliases
		 * after owner exit. Metadata carries only a weak identity. */
		if (entry->object.vm_object == NULL ||
		    entry->object.vm_object != attr->direct_object)
			return (EACCES);
		reply->offset = entry->offset + reply->start - entry->start + attr->direct_delta;
		reply->prot = entry->protection | attr->gpu_prot;
		reply->mtype = attr->mtype == SCE_MTYPE_NONE ? attr->direct_type : attr->mtype;
		/* MEASURED s02_dmem.expected D3, t2_dmem_share.expected line 89: 0x12.
		 * ASSUMED bit meanings: 0x02 direct, 0x10 committed. */
		reply->flags = 0x12;
		memcpy(reply->name, attr->name, sizeof(reply->name));
		return (0);
	}
	if ((entry->eflags & MAP_ENTRY_GUARD) != 0) {
		/* ASSUMED: clip unnamed guard slices at adjacent metadata bounds.
		 * Unnamed output stays zero pending console experiment 4. */
		reply->flags = 0x01; /* MEASURED t2_dmem_share.expected line 96. */
		return (0);
	}
	return (EOPNOTSUPP);
}

int
sys_orbis_virtual_query(struct thread *td, struct orbis_virtual_query_args *uap)
{
	struct sce_vm_query reply = {0};
	uint8_t wire[SCE_VM_QUERY_SIZE] = {0};
	struct sce_aspace *sa;
	vm_map_t map = &td->td_proc->p_vmspace->vm_map;
	vm_map_entry_t entry;
	uintptr_t address = (uintptr_t)uap->addr;
	int error;

	if (sce_exec_sysvec == NULL || td->td_proc->p_sysent != sce_exec_sysvec)
		return (EPERM);
	/* ASSUMED exact size and modes; console size/next probes remain open. */
	if ((uap->flags != 0 && uap->flags != 1) || uap->size != sizeof(wire))
		return (EINVAL);
	sa = sce_proc_get(td->td_proc)->aspace;
	error = sce_aspace_xlock(sa);
	if (error != 0)
		return (error);
	vm_map_lock_read(map);
	/* MEASURED s02_dmem.expected D6, t2_dmem_share.expected line 161:
	 * released range EACCES without output; ASSUMED same for other holes. */
	error = EACCES;
	if (address == UINTPTR_MAX)
		goto unlock;
	if (vm_map_range_valid(map, address, address + 1) &&
	    vm_map_lookup_entry(map, address, &entry)) {
		error = sce_vm_query_entry(sa, entry, address, &reply);
	} else if (uap->flags == 1) {
		/* ASSUMED: from a hole, report the first entry above it, including
		 * its unsupported error, so mapped ranges never look free. */
		for (entry = vm_map_entry_first(map); entry != &map->header;
		    entry = vm_map_entry_succ(entry)) {
			if (entry->start <= address)
				continue;
			memset(&reply, 0, sizeof(reply));
			error = sce_vm_query_entry(sa, entry, entry->start, &reply);
			break;
		}
	}
unlock:
	vm_map_unlock_read(map);
	sx_xunlock(&sa->lock);
	if (error == 0) {
		/* MEASURED s02_dmem.expected D3: little-endian x86 fields, no C padding. */
		memcpy(wire, &reply.start, 8);
		memcpy(wire + 8, &reply.end, 8);
		memcpy(wire + 16, &reply.offset, 8);
		memcpy(wire + 24, &reply.prot, 4);
		memcpy(wire + 28, &reply.mtype, 4);
		wire[32] = reply.flags;
		memcpy(wire + 33, reply.name, sizeof(reply.name));
		error = copyout(wire, uap->info, sizeof(wire));
	}
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}
