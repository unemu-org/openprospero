/*- SPDX-License-Identifier: BSD-2-Clause
 * 548 compositor subset. READ callers and MEASURED one-entry map:
 * docs/research/t2-dmem-sharing.md. ASSUMED bounded prefix-progress policy.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/proc.h>
#include <sys/sysent.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

int
sys_orbis_batch_map(struct thread *td, struct orbis_batch_map_args *uap)
{
	struct sce_dmem_batch_entry entry;
	struct orbis_mmap_args map;
	uintptr_t address = (uintptr_t)uap->entries;
	register_t result = 0;
	int done = 0, error, delivery;

	bzero(&map, sizeof(map));
	if (sce_exec_sysvec == NULL || td->td_proc->p_sysent != sce_exec_sysvec)
		return (EPERM);
	if (uap->flags != 0x10 || uap->count < 0 || uap->count > 1024 ||
	    address > UINTPTR_MAX - (size_t)uap->count * sizeof(entry))
		return (EINVAL);
	/* Fail before changing a VA if the progress pointer is already invalid.
	 * A later copyout fault does not roll back an already mapped prefix. */
	error = copyout(&done, uap->done, sizeof(done));
	while (error == 0 && done < uap->count) {
		error = copyin((void *)(address + done * sizeof(entry)), &entry, sizeof(entry));
		if (error != 0)
			break;
		if (entry.operation != 0) {
			error = EOPNOTSUPP;
			break;
		}
		if (entry.address == 0 || (entry.address & SCE_PAGE_MASK) != 0 ||
		    entry.len == 0 || (entry.len & SCE_PAGE_MASK) != 0 ||
		    (entry.token & SCE_PAGE_MASK) != 0 || entry.token > INT64_MAX ||
		    entry.len > UINTPTR_MAX - entry.address ||
		    (entry.prot & ~0x33U) != 0) {
			error = EINVAL;
			break;
		}
		/* Ignore opaque bytes 25..27: the READ callers leave them unset.
		 * 477 retains fd/capability, fixed-placement and device admission. */
		map.addr = (void *)(uintptr_t)entry.address;
		map.len = entry.len;
		map.prot = entry.prot;
		map.flags = 0x800011; /* SHARED | FIXED; held-file dmem check in 477 */
		map.fd = uap->fd;
		map.pos = entry.token;
		error = sys_orbis_mmap(td, &map);
		if (error == 0) {
			result = td->td_retval[0];
			done++;
		}
	}
	delivery = copyout(&done, uap->done, sizeof(done));
	if (delivery != 0)
		return (delivery);
	if (error == 0)
		td->td_retval[0] = result; /* MEASURED single-entry success returns VA */
	return (error);
}
