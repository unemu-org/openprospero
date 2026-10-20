/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis 11.00 direct memory. ABI reads/policies: m3-dmem-design.md.
 */
#ifndef _COMPAT_SCE_DMEM_H_
#define _COMPAT_SCE_DMEM_H_

#define SCE_DMEM_SIZE       0x4008800aUL
#define SCE_DMEM_ALLOCATE   0xc0288001UL
#define SCE_DMEM_RELEASE    0x80108002UL
#define SCE_DMEM_AVAILABLE  0xc0208016UL
#define SCE_DMEM_UNITS      3
#define SCE_DMEM_TYPES      11
/* Measured homebrew profile, not a universal title limit. No eager pages. */
#define SCE_DMEM_CAPACITY   0x30000000ULL

struct sce_dmem_alloc_args {
	uint64_t start, end, len, align;
	uint32_t type, pad;
};
struct sce_dmem_release_args {
	uint64_t start, len;
};
struct sce_dmem_available_args {
	uint64_t start, end, align, size;
};
#include <compat/sce/sce_dmem_layout.h>

#ifdef _KERNEL
struct sce_dmem_allocation {
	TAILQ_ENTRY(sce_dmem_allocation) link;
	uint64_t start, end;
	uint32_t type;
};
struct sce_dmem_pool {
	uint64_t capacity;
	TAILQ_HEAD(, sce_dmem_allocation) allocations;
	struct vm_object *objects[SCE_DMEM_TYPES]; /* pool's owning refs */
};
struct sce_proc;
struct thread;
void sce_dmem_init(struct sce_proc *sp);
void sce_dmem_destroy(struct sce_proc *sp);
int sce_dmem_load(void);
void sce_dmem_unload(void);
/* Caller holds sp->lock. Live map/object offset is the backing authority. */
int sce_mmap_revoke(struct thread *td, struct sce_proc *sp,
    struct vm_object *object, uint64_t start, uint64_t end);
#endif
#endif
