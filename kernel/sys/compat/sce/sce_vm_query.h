/*- SPDX-License-Identifier: BSD-2-Clause */
#ifndef _SCE_VM_QUERY_H_
#define _SCE_VM_QUERY_H_
#define SCE_VM_QUERY_SIZE 72
/* MEASURED s02_dmem.expected D3: flags byte at 32, name at 33, zero tail to 72.
 * ASSUMED name capacity follows the existing 588 metadata. */
struct sce_vm_query {
	uint64_t start, end, offset;
	int32_t prot, mtype;
	unsigned char flags;
	char name[32];
	unsigned char pad[7];
};
_Static_assert(sizeof(struct sce_vm_query) == SCE_VM_QUERY_SIZE, "VirtualQuery");
_Static_assert(__builtin_offsetof(struct sce_vm_query, flags) == 32, "flags");
_Static_assert(__builtin_offsetof(struct sce_vm_query, name) == 33, "name");
#endif
