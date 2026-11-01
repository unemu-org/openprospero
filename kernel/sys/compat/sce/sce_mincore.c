/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis 78: one mincore byte per 16 KiB page, over native 4 KiB pages.
 * MEASURED: m2_s07_mincore.expected returns 0, writes 2/1/1 bytes for
 * 32/4/16 KiB, and reports 0x1f for the page whose first 4 KiB was written,
 * 0x00 for the untouched page. It does not distinguish OR from first-subpage
 * or whole-hardware-page reporting. ASSUMED: widen to 16 KiB, OR the five
 * native residency/reference/modified bits, omit native superpage bits,
 * and retain native errors. Other subpage patterns are not retail facts.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/mman.h>
#include <sys/proc.h>
#include <sys/syscallsubr.h>

#include <vm/vm.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>

#include <compat/sce/sce.h>
#include <compat/orbis/orbis_proto.h>

int
sys_orbis_mincore(struct thread *td, struct orbis_mincore_args *uap)
{
	vm_map_t map;
	vm_map_entry_t entry;
	uintptr_t addr, end, subpage;
	char *vec;
	int bits, error, value;

	/* As kern_mincore, but round at Sony granularity. Reject wrapping
	 * arithmetic and out-of-map ends before writing any vector byte. */
	addr = (uintptr_t)uap->addr;
	if (uap->len > UINTPTR_MAX - addr ||
	    addr + uap->len > UINTPTR_MAX - SCE_PAGE_MASK)
		return (ENOMEM);
	end = roundup2(addr + uap->len, SCE_PAGE_SIZE);
	addr = rounddown2(addr, SCE_PAGE_SIZE);
	map = &td->td_proc->p_vmspace->vm_map;
	if (end > vm_map_max(map))
		return (ENOMEM);
	vec = uap->vec;
	if (addr == end) {
		/* Native range checks still require the starting mapping, even
		 * when there is no byte to query or copy. */
		vm_map_lock_read(map);
		error = vm_map_lookup_entry(map, addr, &entry) ? 0 : ENOMEM;
		vm_map_unlock_read(map);
		if (error == 0)
			td->td_retval[0] = 0;
		return (error);
	}
	for (; addr < end; addr += SCE_PAGE_SIZE, vec++) {
		bits = 0;
		for (subpage = addr; subpage < addr + SCE_PAGE_SIZE;
		    subpage += PAGE_SIZE) {
			/* kern_mincore takes a user vector, not a kernel buffer.
			 * Reuse only this output byte as scratch, never bytes past
			 * the Sony vector. Native VM/object/pmap queries and checked
			 * user accesses supply the bits and errors. No scratch map
			 * or change to the FreeBSD VM implementation is needed. */
			error = kern_mincore(td, subpage, PAGE_SIZE, vec);
			if (error != 0)
				return (error);
			value = fubyte(vec);
			if (value == -1)
				return (EFAULT);
			bits |= value;
		}
		bits &= MINCORE_INCORE | MINCORE_REFERENCED | MINCORE_MODIFIED |
		    MINCORE_REFERENCED_OTHER | MINCORE_MODIFIED_OTHER;
		if (subyte(vec, bits) != 0)
			return (EFAULT);
	}
	td->td_retval[0] = 0;
	return (0);
}
