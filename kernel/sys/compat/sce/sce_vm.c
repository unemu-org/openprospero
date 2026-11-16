/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * 16 KiB pages for Sony processes (chapter 05, S07), entirely in the
 * personality: the kernel's PAGE_SIZE stays 4 KiB, and the syscalls that
 * expose page granularity apply FreeBSD's own rules with a 16 KiB page.
 *
 *  - mmap: the file offset's in-page part is kept as FreeBSD does (the
 *    result carries it), lengths round up to 16 KiB, a MAP_FIXED address
 *    whose in-page offset differs from the file offset's fails EINVAL, and
 *    a placement chosen by the kernel is 16 KiB aligned (MAP_ALIGNED(14),
 *    which kern_mmap already supports; no vm change), MAP_ALIGNED_SUPER
 *    included (below).
 *  - munmap, mprotect: the range is widened to whole 16 KiB pages, as
 *    FreeBSD widens it to whole 4 KiB pages (round the address down, the
 *    end up); no error for a misaligned address. A widened range that
 *    wraps fails EINVAL (op-s98.14). Widening is safe because no two
 *    mappings of a Sony process share a 16 KiB page: images and modules
 *    are laid out in 16 KiB pages (sce_dynlib.c), mmap places on them and
 *    maps MAP_STACK as one plain mapping (below), and the stack and shared
 *    page sit on their own (orbis_sysvec.c, imgact_sce.c).
 *  - hw.pagesize reads 16384 (sysctl adapter); AT_PAGESZ and AT_PAGESIZES
 *    come from imgact_sce / the personality's auxv writer.
 *
 * ASSUMED, not measured: that the console behaves like FreeBSD at 16 KiB
 * (its kernel descends from FreeBSD 9); tests/experiments/pages16k.c is
 * the console check.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/capsicum.h>
#include <sys/file.h>
#include <sys/filedesc.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mman.h>
#include <sys/proc.h>
#include <sys/syscallsubr.h>
#include <sys/sysent.h>
#include <sys/sx.h>
#include <sys/syslog.h>
#include <machine/atomic.h>

#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/vm_extern.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_object.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_hmd.h>
#include <compat/orbis/orbis_proto.h>
#include <compat/orbis/dev/gc/graphics.h>

#if defined(SCE_HOST_AMD64)
_Static_assert(SCE_SUPERPAGE_SIZE == NBPDR && SCE_SUPERPAGE_SHIFT == PDRSHIFT,
    "guest superpage is amd64's 2 MiB page-directory page");
#endif

MALLOC_DECLARE(M_SCE_DYNLIB);

/*
 * Sony values, never a native flag allowlist. S02/S07 wrapper reads and
 * orbdata 477: docs/research/m3-mmap-bits.md has evidence per row.
 * Entries marked ASSUMED retain the pre-existing adapter's BSD extensions;
 * they are not evidence that PS4 supports these newer FreeBSD bits.
 */
#define	SCE_PROT_GPU		0x30
#define	SCE_MAP_NO_OVERWRITE	0x80
#define	SCE_MAP_RESERVE		0x100
#define	SCE_MAP_SYSTEM		0x2000
/* ASSUMED private dmem mode; retail meaning unknown. The libkernel_sys
 * qtHOLtFWq7Y wrapper always injects it. See t2-dmem-gpu-map.md. */
#define	SCE_MAP_DMEM_PRIVATE	0x800000

static const struct {
	uint32_t sony;
	int native;
} sce_mmap_bits[] = {
	{ 0x00000001, MAP_SHARED },
	{ 0x00000002, MAP_PRIVATE },
	{ 0x00000010, MAP_FIXED },
	{ 0x00000080, 0 },            /* NO_OVERWRITE: conditional below */
	{ 0x00000100, MAP_GUARD },    /* ReserveVirtualRange */
	{ 0x00000200, MAP_HASSEMAPHORE }, /* ASSUMED */
	{ 0x00000400, MAP_STACK },    /* made one plain mapping below */
	{ 0x00000800, MAP_NOSYNC },   /* ASSUMED */
	{ 0x00001000, MAP_ANON },
	{ 0x00002000, 0 },            /* SYSTEM: metadata, NOT MAP_GUARD */
	{ 0x00004000, MAP_EXCL },     /* ASSUMED */
	{ 0x00020000, MAP_NOCORE },   /* ASSUMED */
	{ 0x00040000, MAP_PREFAULT_READ }, /* ASSUMED */
	{ 0x00080000, MAP_32BIT },    /* ASSUMED */
	{ 0x00200000, 0 },            /* accepted; placement meaning unknown */
	{ 0x00400000, 0 },            /* NO_COALESCE: placement meaning unknown */
};

static int
sce_mmap_translate(uint32_t sony, int *flagsp)
{
	uint32_t remaining = sony & ~0xff000000U;
	int flags = MAP_ALIGNED(sony >> 24);
	u_int i;

	for (i = 0; i < nitems(sce_mmap_bits); i++) {
		if ((remaining & sce_mmap_bits[i].sony) != 0) {
			remaining &= ~sce_mmap_bits[i].sony;
			flags |= sce_mmap_bits[i].native;
		}
	}
	if (remaining != 0)
		return (EINVAL);
	if ((sony & SCE_MAP_NO_OVERWRITE) != 0 && (flags & MAP_FIXED) != 0)
		flags |= MAP_EXCL;
	if ((sony & SCE_MAP_RESERVE) != 0)
		flags &= ~(MAP_SHARED | MAP_PRIVATE | MAP_ANON);
	else if ((flags & (MAP_ANON | MAP_STACK)) != 0 &&
	    (flags & (MAP_SHARED | MAP_PRIVATE)) == 0)
		flags |= MAP_PRIVATE;
	*flagsp = flags;
	return (0);
}

/*
 * GPU/system attributes and range names share records for future query/MAP
 * exports. Records are disjoint and sorted by start; absent records mean
 * default attributes and an empty name.
 * The aspace lock serializes adapter mmap/munmap with these edits. Native
 * VM entries remain the authority for CPU protections and placement. Charged
 * flexible records account for the title budget; SYSTEM is excluded.
 */
static void
sce_mmap_metadata_insert(struct sce_proc *sp, struct sce_mmap_attr *attr)
{
	struct sce_mmap_attr *r;

	TAILQ_FOREACH(r, &sp->aspace->mmap_attrs, link) {
		if (r->start > attr->start) {
			TAILQ_INSERT_BEFORE(r, attr, link);
			return;
		}
	}
	TAILQ_INSERT_TAIL(&sp->aspace->mmap_attrs, attr, link);
}

static void
sce_mmap_metadata_split(struct sce_proc *sp, uintptr_t at)
{
	struct sce_mmap_attr *r, *n;

	TAILQ_FOREACH(r, &sp->aspace->mmap_attrs, link) {
		if (r->start < at && at < r->end) {
			n = malloc(sizeof(*n), M_SCE_DYNLIB, M_WAITOK);
			*n = *r;
			n->start = at;
			r->end = at;
			TAILQ_INSERT_AFTER(&sp->aspace->mmap_attrs, r, n, link);
			break;
		}
	}
}

static void
sce_mmap_metadata_remove(struct sce_proc *sp, uintptr_t start, uintptr_t end)
{
	struct sce_mmap_attr *r, *n;

	sx_assert(&sp->aspace->lock, SA_XLOCKED);
	TAILQ_FOREACH_SAFE(r, &sp->aspace->mmap_attrs, link, n) {
		if (r->end <= start || r->start >= end)
			continue;
		/* MEASURED: refund only vanished bytes, including replacements.
		 * This is the single refund point, also used by revoke/reconcile. */
		if (r->charged)
			sp->aspace->flex_charged -= MIN(r->end, end) -
			    MAX(r->start, start);
		/* Blocks of a vanished pool mapping go back to the pool. */
		if (r->kind == SCE_MMAP_POOL && r->committed)
			sp->aspace->bpool.committed -= MIN(r->end, end) -
			    MAX(r->start, start);
		if (r->start < start && r->end > end) {
			n = malloc(sizeof(*n), M_SCE_DYNLIB, M_WAITOK);
			*n = *r;
			n->start = end;
			r->end = start;
			TAILQ_INSERT_AFTER(&sp->aspace->mmap_attrs, r, n, link);
			break;
		}
		if (r->start < start)
			r->end = start;
		else if (r->end > end)
			r->start = end;
		else {
			TAILQ_REMOVE(&sp->aspace->mmap_attrs, r, link);
			free(r, M_SCE_DYNLIB);
		}
	}
}

/* ASSUMED: FIXED admission credits only the charged overlap it replaces. */
static uint64_t
sce_mmap_charged(struct sce_proc *sp, uintptr_t start, uintptr_t end)
{
	struct sce_mmap_attr *r;
	uint64_t charged = 0;

	sx_assert(&sp->aspace->lock, SA_XLOCKED);
	TAILQ_FOREACH(r, &sp->aspace->mmap_attrs, link) {
		if (r->charged && r->end > start && r->start < end)
			charged += MIN(r->end, end) - MAX(r->start, start);
	}
	return (charged);
}

/*
 * vm_map_fixed may delete the old range and then fail to insert its
 * replacement. Keep attributes only where VM entries survived. The caller
 * holds sp->aspace->lock, as for the other adapter VM/metadata operations.
 */
static void
sce_mmap_metadata_reconcile(struct sce_proc *sp, vm_map_t map,
    uintptr_t start, uintptr_t end)
{
	vm_map_entry_t entry;
	uintptr_t hole_start, hole_end;

	/* Snapshot one hole at a time. Metadata may need a split record, so
	 * remove only after dropping the VM lock (no M_WAITOK under it). */
	while (start < end) {
		vm_map_lock_read(map);
		if (!vm_map_lookup_entry(map, start, &entry))
			entry = vm_map_entry_succ(entry);
		hole_start = start;
		if (entry == &map->header || entry->start >= end) {
			hole_end = end;
			start = end;
		} else {
			hole_end = MIN(end, entry->start);
			start = entry->end;
		}
		vm_map_unlock_read(map);
		if (hole_start < hole_end)
			sce_mmap_metadata_remove(sp, hole_start, hole_end);
	}
}

/*
 * Make records cover [start, end) exactly: split at both ends and fill holes
 * with default records (no GPU bits, no type, no name). The caller holds
 * sp->aspace->lock and edits the records in the range afterwards.
 */
void
sce_mmap_metadata_cover(struct sce_proc *sp, uintptr_t start, uintptr_t end)
{
	struct sce_mmap_attr *r, *attr;
	uintptr_t cursor = start;

	sx_assert(&sp->aspace->lock, SA_XLOCKED);
	sce_mmap_metadata_split(sp, start);
	sce_mmap_metadata_split(sp, end);
	TAILQ_FOREACH(r, &sp->aspace->mmap_attrs, link) {
		if (r->end <= start)
			continue;
		if (r->start >= end)
			break;
		if (cursor < r->start) {
			attr = malloc(sizeof(*attr), M_SCE_DYNLIB,
			    M_WAITOK | M_ZERO);
			attr->start = cursor;
			attr->end = r->start;
			attr->mtype = SCE_MTYPE_NONE;
			TAILQ_INSERT_BEFORE(r, attr, link);
		}
		cursor = r->end;
	}
	if (cursor < end) {
		attr = malloc(sizeof(*attr), M_SCE_DYNLIB, M_WAITOK | M_ZERO);
		attr->start = cursor;
		attr->end = end;
		attr->mtype = SCE_MTYPE_NONE;
		sce_mmap_metadata_insert(sp, attr);
	}
}

/* Release searches live objects and offsets, including unnamed aliases and
 * aliases split by 73/74/FIXED. No second VA-to-token table is maintained. */
int
sce_mmap_revoke(struct thread *td, struct sce_proc *sp, vm_object_t object,
    uint64_t start, uint64_t end)
{
	vm_map_t map = &td->td_proc->p_vmspace->vm_map;
	vm_map_entry_t entry;
	uintptr_t va, vend;
	uint64_t lo, hi;
	int error;

	sx_assert(&sp->aspace->lock, SA_XLOCKED);
	for (;;) {
		va = vend = 0;
		vm_map_lock_read(map);
		for (entry = vm_map_entry_first(map); entry != &map->header;
		    entry = vm_map_entry_succ(entry)) {
			if ((entry->eflags & MAP_ENTRY_IS_SUB_MAP) != 0 ||
			    entry->object.vm_object != object)
				continue;
			lo = MAX(start, entry->offset);
			hi = MIN(end, entry->offset + entry->end - entry->start);
			if (lo >= hi)
				continue;
			va = entry->start + lo - entry->offset;
			vend = entry->start + hi - entry->offset;
			break;
		}
		vm_map_unlock_read(map);
		if (va == vend)
			return (0);
		/* Reserve metadata splits before the destructive VM operation. */
		sce_mmap_metadata_split(sp, va);
		sce_mmap_metadata_split(sp, vend);
		error = kern_munmap(td, va, vend - va);
		if (error != 0)
			return (error);
		sce_mmap_metadata_remove(sp, va, vend);
	}
}

/* kern_mmap holds this actual file through fo_mmap. A concurrent fd reuse
 * after the preflight must not admit graphics RAM with an executable ceiling.
 * Other files keep their native maximum protections. */
static int
sce_mmap_check(struct file *fp, int prot __unused, int maxprot,
    int flags __unused)
{

	if (sce_hmd_device(fp) && (maxprot & ~PROT_READ) != 0)
		return (EACCES);
	return (orbis_graphics_device(fp) && (maxprot & PROT_EXEC) != 0 ? EACCES : 0);
}

#if defined(SCE_HOST_ARM64)
/* Retry anonymous/guard placement within the guest window. Native ARM's
 * no-hint search uses the translator's high data/anonymous cluster, so simply
 * retrying hint zero can choose host space again. Find an aligned hole under
 * the guest ceiling, then claim it with FIXED|EXCL: a concurrent native mapping
 * must cause a retry, never replacement. kern_mmap retains native accounting,
 * anonymous sharing, protection and guard semantics. No device is retried. */
static int
sce_mmap_guest_retry(struct thread *td, const struct mmap_req *mr)
{
	struct mmap_req retry = *mr;
	vm_map_t map = &td->td_proc->p_vmspace->vm_map;
	vm_map_entry_t entry;
	vm_offset_t addr, cursor, limit, alignment;
	bool occupied;
	int error, rv;

	limit = XI_GUEST_MAXUSER;
	if ((mr->mr_flags & MAP_32BIT) != 0)
		limit = MIN(limit, MAP_32BIT_MAX_ADDR);
	alignment = (vm_offset_t)1 <<
	    ((u_int)(mr->mr_flags & MAP_ALIGNMENT_MASK) >> MAP_ALIGNMENT_SHIFT);
	cursor = MAX(vm_map_min(map), XI_GUEST_MINUSER);
	retry.mr_flags |= MAP_FIXED | MAP_EXCL;
	while (cursor < limit && mr->mr_len <= limit - cursor) {
		addr = cursor;
		/* findspace splays the map tree, requiring the write lock. */
		vm_map_lock(map);
		rv = vm_map_find_aligned(map, &addr, mr->mr_len, limit, alignment);
		vm_map_unlock(map);
		if (rv != KERN_SUCCESS)
			return (vm_mmap_to_errno(rv));
		retry.mr_hint = addr;
		error = kern_mmap(td, &retry);
		if (error != ENOMEM)
			return (error);
		/* FreeBSD maps an exclusive-placement collision to ENOMEM.
		 * Retry only if a mapping now overlaps the hole; a real resource
		 * failure must retain its errno instead of scanning every address. */
		vm_map_lock_read(map);
		occupied = vm_map_lookup_entry(map, addr, &entry);
		if (!occupied) {
			entry = vm_map_entry_succ(entry);
			occupied = entry != &map->header &&
			    entry->start < addr + mr->mr_len;
		}
		vm_map_unlock_read(map);
		if (!occupied)
			return (error);
		cursor = addr + alignment;
	}
	return (ENOMEM);
}
#endif

/* Shared 477/628 translation, admission and metadata, under the same sx. */
/* x86 page tables grant read with write or execute, so a PS4 process can
 * read its write-only or execute-only mappings, and the translator may read
 * such pages (interpreter store paths, instruction fetch). For translated
 * processes the native protection follows x86; the requested protection is
 * what the guest asked for and what its metadata records. */
static int
sce_host_prot(struct thread *td, int prot)
{

	if (sce_xi_translated(td->td_proc) &&
	    (prot & (PROT_WRITE | PROT_EXEC)) != 0)
		prot |= PROT_READ;
	return (prot);
}

static int
sce_mmap(struct thread *td, struct orbis_mmap_args *uap, bool direct, int mtype)
{
	struct mmap_req mr;
	struct file *fp;
	struct sce_proc *sp;
	struct sce_mmap_attr *attr;
	vm_offset_t addr = (uintptr_t)uap->addr;
	off_t pos = uap->pos;
	size_t size, pageoff;
	uint64_t charge, old;
	int flags, prot, align, error;

	prot = uap->prot & ~SCE_PROT_GPU;
	error = sce_mmap_translate(uap->flags & ~SCE_MAP_DMEM_PRIVATE, &flags);
	/* The file check below runs on kern_mmap's held file, before fo_mmap
	 * can replace a FIXED range. Anonymous/guard/stack paths skip it. */
	if (error == 0 && (uap->flags & SCE_MAP_DMEM_PRIVATE) != 0 &&
	    ((!direct && uap->fd < 0) ||
	    (flags & (MAP_ANON | MAP_GUARD | MAP_STACK)) != 0))
		error = EINVAL;
	if ((prot & ~(PROT_READ | PROT_WRITE | PROT_EXEC)) != 0 || error != 0) {
		sce_unsupported(td, "mmap", "prot %#x flags %#x",
		    uap->prot, uap->flags);
		return (EINVAL);
	}
	if (uap->len == 0)
		return (EINVAL);
	/*
	 * Check GUARD's original parameters before STACK or page rounding can
	 * hide them (kern_mmap). Translation has removed the reservation's
	 * Sony SHARED/PRIVATE/ANON bits; no other native GUARD flags are allowed.
	 */
	if ((flags & MAP_GUARD) != 0 && (prot != PROT_NONE || uap->fd != -1 ||
	    pos != 0 || (flags & ~(MAP_FIXED | MAP_GUARD | MAP_EXCL |
	    MAP_32BIT | MAP_ALIGNMENT_MASK)) != 0))
		return (EINVAL);
	/*
	 * MAP_STACK: libkernel maps a thread stack with flags 0x400 alone and
	 * fd -1, then places its own named "stack guard" with a second,
	 * MAP_FIXED mmap (orbdata, libkernel 11.00, function 0xd550). FreeBSD
	 * 15 would make a grow-down region with a 4 KiB kernel guard at its
	 * bottom and 124 KiB of stack above it in one 16 KiB page, so a widened
	 * munmap or mprotect of the stack would reach the guard (op-s98.14).
	 * Map it as one plain anonymous mapping instead, after FreeBSD's own
	 * checks for MAP_STACK (kern_mmap). Native processes do not come here.
	 */
	/*
	 * FreeBSD's order (kern_mmap): an explicit MAP_ANON needs fd -1 and
	 * offset 0 before MAP_STACK is looked at, so the offset MAP_STACK
	 * clears below cannot hide a bad one.
	 */
	if ((flags & MAP_ANON) != 0 && (uap->fd != -1 || pos != 0))
		return (EINVAL);
	if ((flags & MAP_STACK) != 0) {
		if (uap->fd != -1 ||
		    (uap->prot & (PROT_READ | PROT_WRITE)) !=
		    (PROT_READ | PROT_WRITE))
			return (EINVAL);
		flags = (flags & ~MAP_STACK) | MAP_ANON;
		pos = 0;
	}

	pageoff = pos & SCE_PAGE_MASK;
	pos -= pageoff;
	size = roundup2(uap->len + pageoff, SCE_PAGE_SIZE);
	if (size < uap->len)
		return (ENOMEM);

#if defined(SCE_HOST_ARM64)
	/* The native VM also holds runtime mappings above the guest window.
	 * A nonfixed hint may be ignored, as on amd64; a fixed range may not. */
	if ((flags & MAP_FIXED) != 0 && addr - pageoff < XI_GUEST_MINUSER)
		return (ENOMEM);
	if (size > XI_GUEST_MAXUSER)
		return (ENOMEM);
	if (addr > XI_GUEST_MAXUSER - size) {
		if ((flags & MAP_FIXED) != 0)
			return (ENOMEM);
		addr = 0;
	}
#endif
	if ((flags & MAP_FIXED) != 0) {
		addr -= pageoff;
		if ((addr & SCE_PAGE_MASK) != 0)
			return (EINVAL);
		error = sce_xi_guest_va(td, addr, addr + size);
		if (error != 0)
			return (error);
	} else {
		/*
		 * A placement the kernel chooses lands on a 16 KiB page, by an
		 * explicit alignment: vm_map_find applies it after every
		 * search, including kern_mmap's and vm_map_find_min's hints
		 * past RLIMIT_DATA, which are rounded to 4 KiB only.
		 * MAP_ALIGNED_SUPER carries no alignment of its own
		 * (pmap_align_superpage does nothing below 2 MiB, and above it
		 * follows the object's offset and colour), so it becomes 2 MiB
		 * from 2 MiB up and 16 KiB below (op-s98.14).
		 */
		align = flags & MAP_ALIGNMENT_MASK;
		if (align == MAP_ALIGNED_SUPER)
			align = size >= SCE_SUPERPAGE_SIZE ? MAP_ALIGNED(SCE_SUPERPAGE_SHIFT) :
			    MAP_ALIGNED(SCE_PAGE_SHIFT);
		else if (((u_int)align >> MAP_ALIGNMENT_SHIFT) < SCE_PAGE_SHIFT)
			align = MAP_ALIGNED(SCE_PAGE_SHIFT);
		flags = (flags & ~MAP_ALIGNMENT_MASK) | align;
		addr = roundup2(addr, SCE_PAGE_SIZE);
#if !defined(SCE_HOST_ARM64)
		/* ARM's host band is above the already checked guest limit. */
		if (sce_xi_translated(td->td_proc) &&
		    addr >= XI_AMD64_BAND_LO && addr < XI_AMD64_BAND_HI)
			addr = XI_AMD64_BAND_HI;
#endif
	}

	mr = (struct mmap_req){
		.mr_hint = addr,
		.mr_len = size,
		.mr_prot = sce_host_prot(td, prot),
		.mr_flags = flags,
		.mr_fd = uap->fd,
		.mr_pos = pos,
		.mr_check_fp_fn = (uap->flags & SCE_MAP_DMEM_PRIVATE) != 0 ?
		    sce_dmem_mmap_check : sce_mmap_check,
	};
	if (!direct && (flags & (MAP_ANON | MAP_GUARD)) == 0 &&
	    (uap->flags & SCE_MAP_DMEM_PRIVATE) == 0) {
		error = fget(td, uap->fd, &cap_mmap_rights, &fp);
		if (error != 0)
			return (error);
		if (orbis_graphics_device(fp)) {
			if ((prot & PROT_EXEC) != 0)
				error = EINVAL;
			/* devfs intersects this with fd/capability rights before
			 * inserting the VM entry; later 74 cannot add execute. */
			mr.mr_prot |= PROT_MAX(PROT_READ | PROT_WRITE);
		}
		if (sce_hmd_device(fp)) {
			if ((prot & ~PROT_READ) != 0)
				error = EACCES;
			mr.mr_prot |= PROT_MAX(PROT_READ);
		}
		fdrop(fp, td);
		if (error != 0)
			return (error);
	}
	sp = sce_proc_get(td->td_proc);
	/* MEASURED: charge at map time, excluding SYSTEM. ASSUMED: all raw
	 * anonymous maps, including PROT_NONE, SHARED and converted STACK;
	 * 16 KiB rounding. RESERVE has already cleared MAP_ANON. */
	charge = sp->aspace->mem->flex_charge &&
	    (flags & (MAP_ANON | MAP_GUARD)) == MAP_ANON &&
	    (uap->flags & SCE_MAP_SYSTEM) == 0 ? size : 0;
	attr = NULL;
	if (charge != 0 || direct || (uap->prot & SCE_PROT_GPU) != 0 ||
	    (uap->flags & SCE_MAP_SYSTEM) != 0 || uap->fd >= 0) {
		attr = malloc(sizeof(*attr), M_SCE_DYNLIB, M_WAITOK | M_ZERO);
		attr->gpu_prot = uap->prot & SCE_PROT_GPU;
		attr->mtype = mtype;
		attr->system = (uap->flags & SCE_MAP_SYSTEM) != 0;
		attr->kind = (flags & MAP_GUARD) != 0 ? SCE_MMAP_RESERVATION :
		    (flags & MAP_ANON) != 0 ? SCE_MMAP_FLEXIBLE : SCE_MMAP_OTHER;
	}
	error = sce_aspace_xlock(sp->aspace);
	if (error != 0) {
		free(attr, M_SCE_DYNLIB);
		return (error);
	}
	/* MAP_FIXED can replace exported pages, including with CPU-only memory. */
	if ((flags & (MAP_FIXED | MAP_EXCL)) == MAP_FIXED) {
		for (;;) {
			error = sce_gpu_revoke(sp->aspace, addr, addr + size);
			if (error != 0 || sp->aspace->fork_copies == 0)
				break;
			error = sce_aspace_fork_wait(sp->aspace);
			if (error != 0)
				break;
		}
		if (error != 0) {
			sx_xunlock(&sp->aspace->lock); free(attr, M_SCE_DYNLIB); return (error);
		}
	}
	/* sce_gpu_revoke may drop sa->lock. From here through insertion the
	 * lock stays held, so concurrent maps cannot consume this admission.
	 * MEASURED: exhaustion is EINVAL; ASSUMED: exact fit and net FIXED. */
	if (charge != 0) {
		old = (flags & (MAP_FIXED | MAP_EXCL)) == MAP_FIXED ?
		    sce_mmap_charged(sp, addr, addr + size) : 0;
		if (charge > sp->aspace->mem->flex_total -
		    (sp->aspace->flex_charged - old)) {
			/* Independent of sce_unsupported's shared per-call budget. */
			if (!atomic_testandset_int(&sp->flex_logged, 0))
				log(LOG_WARNING, "sce: pid %d (%s): flexible mmap refused: "
				    "requested %#jx charged %#jx limit %#jx prot %#x flags %#x: EINVAL\n",
				    td->td_proc->p_pid, td->td_proc->p_comm,
				    (uintmax_t)charge, (uintmax_t)sp->aspace->flex_charged,
				    (uintmax_t)sp->aspace->mem->flex_total, uap->prot, uap->flags);
			sx_xunlock(&sp->aspace->lock);
			free(attr, M_SCE_DYNLIB);
			return (EINVAL);
		}
	}
	sp->aspace->dmem_mapper = td;
	sp->aspace->dmem_map_len = uap->len;
	sp->aspace->dmem_map_offset = uap->pos;
	sp->aspace->dmem_map_flags = flags;
	sp->aspace->dmem_map_prot = uap->prot;
	sp->aspace->dmem_map_direct = false;
	sp->aspace->dmem_map_pool = false;
	error = direct ? sce_dmem_mmap(td, &mr) : kern_mmap(td, &mr);
#if defined(SCE_HOST_ARM64)
	/* ARM's native search can succeed outside the runtime identity view.
	 * Even hint zero can land high among translator mappings. Undo that
	 * placement and retry using an exclusive hole inside the guest window.
	 * Only anonymous/guard nonfixed mappings may be retried: repeating a
	 * device's fo_mmap could have side effects. No FIXED range is replaced.
	 * The existing aspace lock covers both attempts and metadata commits. */
	if (error == 0 && (td->td_retval[0] < XI_GUEST_MINUSER ||
	    td->td_retval[0] >= XI_GUEST_MAXUSER ||
	    size > XI_GUEST_MAXUSER - td->td_retval[0])) {
		error = kern_munmap(td, td->td_retval[0], size);
		if (error == 0) {
			error = ENOMEM;
			if (!direct &&
			    (flags & MAP_FIXED) == 0 &&
			    (flags & (MAP_ANON | MAP_GUARD)) != 0) {
				error = sce_mmap_guest_retry(td, &mr);
				if (error == 0 &&
				    (td->td_retval[0] < XI_GUEST_MINUSER ||
				    td->td_retval[0] >= XI_GUEST_MAXUSER ||
				    size > XI_GUEST_MAXUSER - td->td_retval[0])) {
					error = kern_munmap(td, td->td_retval[0], size);
					if (error == 0)
						error = ENOMEM;
				}
			}
		}
	}
#endif
	sp->aspace->dmem_mapper = NULL;
	if (error == 0) {
		addr = td->td_retval[0];
		sce_mmap_metadata_remove(sp, addr, addr + size);
		if (charge != 0) {
			attr->charged = true;
			sp->aspace->flex_charged += charge;
		}
		if (attr != NULL && sp->aspace->dmem_map_pool) {
			/* A pool reservation starts with no committed block; the
			 * GPU bits of 654 apply per block (sce_blockpool.c). */
			attr->kind = SCE_MMAP_POOL;
			attr->gpu_prot = 0;
		}
		if (attr != NULL && (sp->aspace->dmem_map_direct ||
		    sp->aspace->dmem_map_pool || attr->gpu_prot != 0 || attr->system ||
		    attr->charged)) {
			if (sp->aspace->dmem_map_direct) {
				attr->kind = SCE_MMAP_DIRECT;
				attr->direct_object = sp->aspace->dmem_map_object;
				attr->direct_type = sp->aspace->dmem_map_type;
			}
			attr->start = addr;
			attr->end = addr + size;
			sce_mmap_metadata_insert(sp, attr);
			attr = NULL;
		}
		td->td_retval[0] += pageoff;
	} else if ((flags & (MAP_FIXED | MAP_EXCL)) == MAP_FIXED &&
	    addr + size > addr)
		sce_mmap_metadata_reconcile(sp, &td->td_proc->p_vmspace->vm_map,
		    addr, addr + size);
	sx_xunlock(&sp->aspace->lock);
	free(attr, M_SCE_DYNLIB);
	return (error);
}

/* 477: only the Orbis syscall table reaches this adapter. */
int
sys_orbis_mmap(struct thread *td, struct orbis_mmap_args *uap)
{
	return (sce_mmap(td, uap, false, SCE_MTYPE_NONE));
}

/*
 * READ libkernel.sprx@11.00 +0x1941a..0x1943a -> +0x20d0: six arguments,
 * addr (value, not pointer), len, type, prot, flags, direct offset. The public
 * seventh argument, alignment, is encoded as log2(alignment) in flags[31:24]
 * at +0x193d4..0x19437. Common helper +0x17a50 supplies type -1.
 * ASSUMED: implicit SHARED and the selected unit, with 477's errors and
 * metadata; explicit type is recorded as 379 does, not a backing conversion.
 */
int
sys_orbis_mmap_dmem(struct thread *td, struct orbis_mmap_dmem_args *uap)
{
	struct orbis_mmap_args map = {
		.addr = uap->addr, .len = uap->len, .prot = uap->prot,
		.flags = uap->flags | MAP_SHARED, .fd = -1, .pos = uap->pos,
	};

	if (uap->type < SCE_MTYPE_NONE || uap->type >= SCE_DMEM_TYPES ||
	    (uap->flags & (MAP_ANON | MAP_STACK | SCE_MAP_RESERVE)) != 0)
		return (EINVAL);
	return (sce_mmap(td, &map, true, uap->type));
}

/*
 * The whole 16 KiB pages [addr, addr + len) touches. A length that wraps
 * once widened, or an end that wraps, fails EINVAL (op-s98.14). The rest is
 * FreeBSD's: kern_munmap refuses a range outside the map, and kern_mprotect
 * clamps it to the map (vm_map_protect), which is safe because no two
 * mappings of a Sony process share a 16 KiB page.
 */
static int
sce_page_range(uintptr_t addr0, size_t len, uintptr_t *addrp, size_t *sizep)
{
	uintptr_t addr = rounddown2(addr0, SCE_PAGE_SIZE);
	size_t size = roundup2(len + (addr0 - addr), SCE_PAGE_SIZE);
	int error;

	if (size < len || addr + size < addr)
		return (EINVAL);
	error = sce_xi_guest_va(curthread, addr, addr + size);
	if (error != 0)
		return (error);
	*addrp = addr;
	*sizep = size;
	return (0);
}

/*
 * 588: Orbis only. orbdata stub 0x1c90 and libkernel 11.00's 0x18290
 * wrapper: (address, length, name). Edge semantics are ASSUMED:
 * FreeBSD-style 16 KiB widening, EINVAL for zero/overflow/holes (atomic),
 * copyinstr's EFAULT/ENAMETOOLONG, including NULL. m3-mname.md records
 * evidence and the conservative 32-byte capacity, including NUL.
 */
int
sys_orbis_mname(struct thread *td, struct orbis_mname_args *uap)
{
	struct sce_proc *sp;
	struct sce_mmap_attr *r;
	vm_map_t map;
	uintptr_t addr, end;
	size_t size;
	char name[sizeof(((struct sce_mmap_attr *)0)->name)] = { 0 };
	int error;

	if (uap->len == 0)
		return (EINVAL);
	error = sce_page_range((uintptr_t)uap->addr, uap->len, &addr, &size);
	if (error != 0)
		return (error);
	error = copyinstr(uap->name, name, sizeof(name), NULL);
	if (error != 0)
		return (error);
	end = addr + size;
	sp = sce_proc_get(td->td_proc);
	map = &td->td_proc->p_vmspace->vm_map;
	error = sce_aspace_xlock(sp->aspace);
	if (error != 0)
		return (error);
	vm_map_lock_read(map);
	/* PROT_NONE/guard entries count as mapped; no access permission needed. */
	if (!vm_map_range_valid(map, addr, end) ||
	    !vm_map_check_protection(map, addr, end, VM_PROT_NONE))
		error = EINVAL;
	vm_map_unlock_read(map);
	if (error != 0) {
		sx_xunlock(&sp->aspace->lock);
		return (error);
	}
	/* Adapter mmap/munmap share the aspace lock: the map stays put.
	 * Cover splits first so a rename never changes neighbouring records. */
	sce_mmap_metadata_cover(sp, addr, end);
	TAILQ_FOREACH(r, &sp->aspace->mmap_attrs, link) {
		if (r->end <= addr)
			continue;
		if (r->start >= end)
			break;
		memcpy(r->name, name, sizeof(name));
	}
	sx_xunlock(&sp->aspace->lock);
	td->td_retval[0] = 0;
	return (0);
}

/* 73 munmap: FreeBSD's rules at 16 KiB (orbdata: munmap, UqDGjXA5yUM). */
int
sys_orbis_munmap(struct thread *td, struct orbis_munmap_args *uap)
{
	struct sce_proc *sp;
	uintptr_t addr;
	size_t size;
	int error;

	if (uap->len == 0)
		return (EINVAL);
	error = sce_page_range((uintptr_t)uap->addr, uap->len, &addr, &size);
	if (error != 0)
		return (error);
	sp = sce_proc_get(td->td_proc);
	error = sce_aspace_xlock(sp->aspace);
	if (error != 0)
		return (error);
	for (;;) {
		error = sce_gpu_revoke(sp->aspace, addr, addr + size);
		if (error != 0 || sp->aspace->fork_copies == 0)
			break;
		error = sce_aspace_fork_wait(sp->aspace);
		if (error != 0)
			break;
	}
	if (error == 0) error = kern_munmap(td, addr, size);
	if (error == 0)
		sce_mmap_metadata_remove(sp, addr, addr + size);
	sx_xunlock(&sp->aspace->lock);
	return (error);
}

/*
 * Record Sony GPU protection on the live part of [addr, end). The caller
 * holds sp->aspace->lock and has just changed the CPU protection successfully.
 */
static void
sce_mmap_set_gpu(struct sce_proc *sp, vm_map_t map, uintptr_t addr,
    uintptr_t end, int gpu_prot, int mtype)
{
	struct sce_mmap_attr *r;

	sce_mmap_metadata_cover(sp, addr, end);
	TAILQ_FOREACH(r, &sp->aspace->mmap_attrs, link) {
		if (r->end <= addr)
			continue;
		if (r->start >= end)
			break;
		r->gpu_prot = gpu_prot;
		if (mtype != SCE_MTYPE_NONE)
			r->mtype = mtype;
	}
	/* No record for a hole the native protection clamped away. */
	sce_mmap_metadata_reconcile(sp, map, addr, end);
}

/*
 * 74 mprotect: FreeBSD's rules at 16 KiB (orbdata: mprotect, YQOfxL4QfeU),
 * plus Sony's GPU bits 0x10 (read) and 0x20 (write). READ: libSceGnmDriver
 * 11.00 maps a 64 KiB type-3 page with protection 0x13 (0x2c0) and toggles
 * it with sceKernelMprotect 0x10 (0x350) and 0x13 (0x370). The GPU bits
 * do not grant CPU access: the CPU part (bits 0-2) is applied exactly, so
 * 0x10 leaves the CPU no access, as the separate PS4 bits say. With no GPU
 * yet (T5) the GPU part is recorded for the MAP export; a CPU-only call
 * keeps recorded GPU bits (m3-dmem-design.md). t1-memory.md.
 *
 * A memory-pool reservation gets CPU access only through 654 commit: 74
 * and 379 over any block that is not committed fail EACCES (ASSUMED, the
 * console's errno is a question in t1-memory.md). Otherwise a title could
 * fault in phys-pager pages outside the pool's committed total.
 */
static bool
sce_protect_pool_ok(struct sce_proc *sp, uintptr_t start, uintptr_t end)
{
	struct sce_mmap_attr *r;

	TAILQ_FOREACH(r, &sp->aspace->mmap_attrs, link) {
		if (r->end <= start)
			continue;
		if (r->start >= end)
			break;
		if (r->kind == SCE_MMAP_POOL && !r->committed)
			return (false);
	}
	return (true);
}

static int
sce_protect(struct thread *td, void *uaddr, size_t len, int prot, int mtype)
{
	struct sce_proc *sp;
	uintptr_t addr;
	size_t size;
	int error;

	error = sce_page_range((uintptr_t)uaddr, len, &addr, &size);
	if (error != 0)
		return (error);
	sp = sce_proc_get(td->td_proc);
	error = sce_aspace_xlock(sp->aspace);
	if (error != 0)
		return (error);
	for (;;) {
		error = sce_gpu_revoke(sp->aspace, addr, addr + size);
		if (error != 0 || sp->aspace->fork_copies == 0)
			break;
		error = sce_aspace_fork_wait(sp->aspace);
		if (error != 0)
			break;
	}
	if (error != 0) { sx_xunlock(&sp->aspace->lock); return (error); }
	if (!sce_protect_pool_ok(sp, addr, addr + size)) {
		sx_xunlock(&sp->aspace->lock);
		return (EACCES);
	}
	error = kern_mprotect(td, addr, size,
	    sce_host_prot(td, prot & ~SCE_PROT_GPU), 0);
	if (error == 0 && size != 0 &&
	    ((prot & SCE_PROT_GPU) != 0 || mtype != SCE_MTYPE_NONE))
		sce_mmap_set_gpu(sp, &td->td_proc->p_vmspace->vm_map, addr,
		    addr + size, prot & SCE_PROT_GPU, mtype);
	sx_xunlock(&sp->aspace->lock);
	return (error);
}

int
sys_orbis_mprotect(struct thread *td, struct orbis_mprotect_args *uap)
{
	return (sce_protect(td, uap->addr, uap->len, uap->prot,
	    SCE_MTYPE_NONE));
}

/*
 * 379 mtypeprotect(addr, len, type, prot): sceKernelMtypeprotect 0x18f70
 * passes its four arguments unchanged (READ, orbsdk signature). Type and
 * protection change together. ASSUMED until measured: any live range is
 * accepted, the type is recorded per range (no page moves between the
 * direct pool's per-type objects, so the host cache mode stays that of the
 * backing, m3-dmem-design.md), and GPU bits are set as given (0 clears).
 */
int
sys_orbis_mtypeprotect(struct thread *td, struct orbis_mtypeprotect_args *uap)
{
	if (uap->type < 0 || uap->type >= SCE_DMEM_TYPES)
		return (EINVAL);
	if ((uap->prot & ~(PROT_READ | PROT_WRITE | PROT_EXEC |
	    SCE_PROT_GPU)) != 0)
		return (EINVAL);
	return (sce_protect(td, uap->addr, uap->len, uap->prot, uap->type));
}
