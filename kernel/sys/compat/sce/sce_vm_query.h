/*- SPDX-License-Identifier: BSD-2-Clause */
#ifndef _SCE_VM_QUERY_H_
#define _SCE_VM_QUERY_H_
/* READ VideoOut 11.00 consumes fields through +32. ASSUMED trailing name
 * and padding; same 32-byte name capacity as existing 588 metadata. */
struct sce_vm_query {
	uint64_t start, end, offset;
	int32_t prot, mtype;
	uint32_t flags;
	char name[32];
	uint32_t pad;
};
_Static_assert(sizeof(struct sce_vm_query) == 72, "VirtualQuery");
#endif
