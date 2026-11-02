/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis 11.00 direct memory. ABI reads/policies: m3-dmem-design.md.
 */
#ifndef _COMPAT_SCE_DMEM_H_
#define _COMPAT_SCE_DMEM_H_

#define SCE_DMEM_SIZE       0x4008800aUL
#define SCE_DMEM_ALLOCATE   0xc0288001UL
#define SCE_DMEM_ALLOCATE_MINIAPP 0xc0288010UL
/* READ libkernel_sys 11.00 +18200: zero bounds, len/align/type at +16/24/32. */
#define SCE_DMEM_ALLOCATE_MAIN 0xc0288011UL
#define SCE_DMEM_RELEASE    0x80108002UL
/* MEASURED s02_dmem.expected D5; same 16-byte payload as Release. */
#define SCE_DMEM_CHECKED_RELEASE 0x80108015UL
#define SCE_DMEM_AVAILABLE  0xc0208016UL
#define SCE_DMEM_PROTECT    0xc018800fUL
#define SCE_DMEM_TRANSFER   0xc018800dUL
#define SCE_DMEM_GET_TYPE   0xc0208004UL
#define SCE_DMEM_QUERY      0x80288012UL
#define SCE_DMEM_GRANTS     64 /* ASSUMED bounded per-range table */
#define SCE_DMEM_DEVICE_READ 0x10U
#define SCE_DMEM_UNITS      3
#define SCE_DMEM_TYPES      11
/* MEASURED payload capacity; ASSUMED for listed services. No eager pages. */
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
/* READ libkernel 11.00 0x188d0 / 0x18970; ordinary wrapper writes pid zero. */
struct sce_dmem_protect_args {
	uint64_t start, len;
	int32_t pid;
	uint32_t prot;
};

struct sce_dmem_transfer_args { uint64_t token, len; uint32_t selector, pad; };
struct sce_dmem_type_args { uint64_t token, start, end; uint32_t type, pad; };
struct sce_dmem_query_args {
	uint32_t container, flags, zero, pad;
	uint64_t token, info, size;
};
struct sce_dmem_info { uint64_t start, end; int32_t type, pad; };
struct sce_dmem_batch_entry {
	uint64_t address, token, len;
	unsigned char prot, opaque[3];
	uint32_t operation;
};

/*
 * 653 blockpool (memory pool). READ libkernel 11.00: sceKernelMemoryPoolExpand
 * 0x19d80 issues ioctl 0xc020a801 on the fd 653 returned (kept at 0x580b0 by
 * the dmem initializer 0x16ff0, call at 0x17244), GetBlockStats 0x19e80
 * ioctl 0x4010a802, Reserve 0x19f30 mmap(addr, len, 0x33, flags | SHARED |
 * ALIGNED, that fd, 0). docs/research/t1-memory.md.
 */
#define SCE_BPOOL_EXPAND    0xc020a801UL
#define SCE_BPOOL_STATS     0x4010a802UL
#define SCE_BPOOL_BLOCK     0x10000ULL      /* 64 KiB, ASSUMED */
#define SCE_MTYPE_NONE      (-1)

struct sce_bpool_expand_args {
	uint64_t len, start, end;   /* start: search start in, direct offset out */
	uint32_t flags, pad;        /* flags: log2(alignment) << 24 */
};
struct sce_bpool_stats {
	int32_t avail_flushed, avail_cached, alloc_flushed, alloc_cached;
};
#include <compat/sce/sce_dmem_layout.h>

#ifdef _KERNEL
struct sce_mem_profile {
	u_int unit;
	uint64_t capacity[SCE_DMEM_UNITS];
	u_int closed;              /* bit per unit: ioctl and mmap return EPERM */
	uint64_t flex_total;
	bool flex_charge;          /* admission starts in S5 */
};
struct sce_dmem_grant { int32_t pid; uint32_t prot; uint64_t image; };
struct sce_dmem_allocation {
	TAILQ_ENTRY(sce_dmem_allocation) link;
	uint64_t start, end;        /* jail/unit tokens and backing object offsets */
	struct sce_dmem_grant grants[SCE_DMEM_GRANTS];
	bool shared, retired;       /* shared slices are quarantined on release */
	uint32_t type;
	uint32_t device_prot;       /* direct-range access, separate from CPU VA */
	u_int holds;               /* registered devices prevent reclaim/reuse */
	bool boot_scanin;           /* inert codec page, owned until domain exit */
	bool pooled;                /* given to the blockpool by its expand */
};
struct sce_dmem_pool {
	TAILQ_ENTRY(sce_dmem_pool) registry;
	struct prison *prison;      /* owning jail reference, fixed on first carve */
	uint64_t image;             /* never reused, including across exec */
	unsigned unit;
	bool registered;
	u_int owners;              /* live process images, excludes device holds */
	uint64_t capacity;
	TAILQ_HEAD(, sce_dmem_allocation) allocations;
	struct vm_object *objects[SCE_DMEM_TYPES]; /* pool's owning refs */
};
/* Per address space, like the direct domain: every 653 fd is a handle to it. */
struct sce_bpool {
	uint64_t total;             /* bytes added by expand */
	uint64_t committed;         /* bytes backed by 654 in live reservations */
};
struct sce_proc;
struct sce_aspace;
struct thread;
struct file;
/* kern_mmap file admission for the ASSUMED private dmem mapping mode. */
int sce_dmem_mmap_check(struct file *fp, int prot, int maxprot, int flags);
struct sce_dmem_registration;
/* Register one contiguous direct alias; retains domain, allocation and object.
 * Call without the aspace lock. Unregister cannot fail (also used at exit). */
int sce_dmem_register(struct thread *td, int unit, uint64_t token, uint64_t len,
    uintptr_t address, uint32_t type, struct sce_dmem_registration **out);
void sce_dmem_unregister(struct sce_dmem_registration *registration);
uint64_t sce_dmem_identity(void);
void sce_dmem_forget(uint64_t identity);
void sce_dmem_attach(struct sce_proc *sp);
void sce_dmem_detach(struct sce_proc *sp);
void sce_dmem_init(struct sce_aspace *sa);
void sce_dmem_profile(struct sce_aspace *sa, bool title);
struct mmap_req;
int sce_dmem_mmap(struct thread *td, const struct mmap_req *mr);
/* Caller holds the aspace lock. Pool memory is never mappable as dmem. */
int sce_dmem_carve(struct sce_dmem_pool *pool, uint64_t start, uint64_t end,
    uint64_t align, uint64_t len, uint32_t type, bool pooled, uint64_t *out);
void sce_dmem_uncarve(struct sce_dmem_pool *pool, uint64_t start);
void sce_dmem_destroy(struct sce_aspace *sa);
int sce_dmem_load(void);
void sce_dmem_unload(void);
/* Caller holds the aspace lock. Live map/object offset is authoritative. */
int sce_mmap_revoke(struct thread *td, struct sce_proc *sp,
    struct vm_object *object, uint64_t start, uint64_t end);
/* Caller holds sp->aspace->lock: records cover [start, end) exactly (sce_vm.c). */
void sce_mmap_metadata_cover(struct sce_proc *sp, uintptr_t start,
    uintptr_t end);
#endif
#endif
