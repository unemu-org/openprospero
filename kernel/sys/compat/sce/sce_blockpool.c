/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis memory pool ("blockpool"): 653 open, its ioctls (expand, block
 * statistics) and its mmap (reserve), 654 commit and 655 decommit.
 * Evidence, provisional choices and console questions:
 * docs/research/t1-memory.md; chapter 05.
 *
 * The pool belongs to sce_aspace, like the direct domain (sce_dmem.c):
 * every 653 fd is a handle to it, and its operations resolve the calling
 * Orbis process's aspace. Expand takes direct memory from that domain;
 * that memory is never mappable or releasable through /dev/dmem. Reserve
 * maps one OBJT_PHYS object with no CPU access; commit gives blocks of
 * that object the requested protection, decommit takes it away again and
 * invalidates the pages, so the next commit reads zeros. Committed bytes
 * are bounded by the expanded total; unmapping a reservation returns its
 * committed blocks (sce_mmap_metadata_remove).
 *
 * Lock order as sce_dmem.c: sce_aspace sx -> VM map -> object.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/fcntl.h>
#include <sys/file.h>
#include <sys/filedesc.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mman.h>
#include <sys/proc.h>
#include <sys/rwlock.h>
#include <sys/stat.h>
#include <sys/sx.h>
#include <sys/syscallsubr.h>
#include <sys/sysent.h>
#include <sys/user.h>

#include <vm/vm.h>
#include <vm/vm_param.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_object.h>
#include <vm/vm_page.h>
#include <vm/vm_pager.h>
#include <vm/vm_extern.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

/* Not a FreeBSD descriptor type: file_type_to_name() reports "unkn". */
#define	SCE_DTYPE_BLOCKPOOL	0x5ce
#define	SCE_PROT_CPU		(PROT_READ | PROT_WRITE | PROT_EXEC)
#define	SCE_PROT_GPU		0x30
#define	SCE_BPOOL_MASK		(SCE_BPOOL_BLOCK - 1)

static bool
sce_bpool_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

/* The pool's statistics: blocks are never "cached" here (no flush state). */
static void
sce_bpool_stats(struct sce_proc *sp, struct sce_bpool_stats *st)
{
	memset(st, 0, sizeof(*st));
	st->avail_flushed = (sp->aspace->bpool.total - sp->aspace->bpool.committed) /
	    SCE_BPOOL_BLOCK;
	st->alloc_flushed = sp->aspace->bpool.committed / SCE_BPOOL_BLOCK;
}

static int
sce_bpool_expand(struct sce_proc *sp, struct sce_bpool_expand_args *a)
{
	uint64_t align, offset;
	u_int shift = a->flags >> 24;
	int error;

	a->pad = 0;
	if ((a->flags & 0x00ffffffU) != 0 || shift > 62 || a->len == 0 ||
	    (a->len & SCE_BPOOL_MASK) != 0)
		return (EINVAL);
	align = MAX((uint64_t)1 << shift, SCE_BPOOL_BLOCK);
	error = sce_dmem_carve(&sp->aspace->dmem[sp->aspace->mem->unit], a->start,
	    a->end, align, a->len, 0, true, &offset);
	if (error != 0)
		return (error);
	sp->aspace->bpool.total += a->len;
	a->start = offset;
	return (0);
}

static int
sce_bpool_ioctl(struct file *fp __unused, u_long com, void *data,
    struct ucred *cred __unused, struct thread *td)
{
	struct sce_proc *sp;
	int error = 0;

	if (!sce_bpool_orbis(td))
		return (EPERM);
	sp = sce_proc_get(td->td_proc);
	error = sce_aspace_xlock(sp->aspace);
	if (error != 0)
		return (error);
	switch ((uint32_t)com) {
	case SCE_BPOOL_EXPAND:
		error = sce_bpool_expand(sp, data);
		break;
	case SCE_BPOOL_STATS:
		sce_bpool_stats(sp, data);
		break;
	default:
		error = ENOTTY;
		break;
	}
	sx_xunlock(&sp->aspace->lock);
	return (error);
}

/*
 * Reserve: reached only through Orbis 477 (sys_orbis_mmap holds the aspace
 * lock and names this thread as the mapper). libkernel asks for 0x33 and
 * MAP_SHARED; the range starts with no CPU access until 654 commits blocks.
 */
static int
sce_bpool_mmap(struct file *fp __unused, vm_map_t map, vm_offset_t *addr,
    vm_size_t size, vm_prot_t prot __unused, vm_prot_t cap_maxprot, int flags,
    vm_ooffset_t foff, struct thread *td)
{
	struct sce_proc *sp;
	vm_object_t obj;
	int error;

	if (!sce_bpool_orbis(td))
		return (ENODEV);
	sp = sce_proc_get(td->td_proc);
	if (!sx_xlocked(&sp->aspace->lock) || sp->aspace->dmem_mapper != td)
		return (ENODEV);
	if ((flags & (MAP_SHARED | MAP_PRIVATE)) != MAP_SHARED || foff != 0 ||
	    size == 0 || sp->aspace->dmem_map_offset != 0 ||
	    (sp->aspace->dmem_map_len & SCE_BPOOL_MASK) != 0)
		return (EINVAL);
	obj = vm_pager_allocate(OBJT_PHYS, NULL, size, VM_PROT_ALL, 0,
	    td->td_ucred);
	if (obj == NULL)
		return (ENOMEM);
	error = vm_mmap_object(map, addr, size, VM_PROT_NONE,
	    VM_PROT_ALL & cap_maxprot, flags, obj, 0, FALSE, td);
	if (error != 0) {
		vm_object_deallocate(obj);
		return (error);
	}
	sp->aspace->dmem_map_pool = true;
	return (0);
}

static int
sce_bpool_stat(struct file *fp __unused, struct stat *sb,
    struct ucred *cred __unused)
{
	memset(sb, 0, sizeof(*sb));
	sb->st_mode = S_IRUSR | S_IWUSR;
	return (0);
}

static int
sce_bpool_close(struct file *fp __unused, struct thread *td __unused)
{
	/* The pool belongs to the aspace; VM entries own their backing refs. */
	return (0);
}

static int
sce_bpool_fill_kinfo(struct file *fp __unused, struct kinfo_file *kif,
    struct filedesc *fdp __unused)
{
	kif->kf_type = KF_TYPE_UNKNOWN;
	return (0);
}

static const struct fileops sce_bpool_ops = {
	.fo_read = invfo_rdwr,
	.fo_write = invfo_rdwr,
	.fo_truncate = invfo_truncate,
	.fo_ioctl = sce_bpool_ioctl,
	.fo_poll = invfo_poll,
	.fo_kqfilter = invfo_kqfilter,
	.fo_stat = sce_bpool_stat,
	.fo_close = sce_bpool_close,
	.fo_chmod = invfo_chmod,
	.fo_chown = invfo_chown,
	.fo_sendfile = invfo_sendfile,
	.fo_fill_kinfo = sce_bpool_fill_kinfo,
	.fo_mmap = sce_bpool_mmap,
	.fo_cmp = file_kcmp_generic,
	.fo_flags = 0,
};

/*
 * 653 blockpool_open(flags): the dmem initializer calls it with 0 and keeps
 * the fd (READ 0x17244). Other flags are refused until measured (ASSUMED).
 */
int
sys_orbis_blockpool_open(struct thread *td,
    struct orbis_blockpool_open_args *uap)
{
	struct file *fp;
	int error, fd;

	if (uap->flags != 0) {
		sce_unsupported(td, "blockpool_open", "flags %#x", uap->flags);
		return (EINVAL);
	}
	(void)sce_proc_get(td->td_proc);
	error = falloc_noinstall(td, &fp);
	if (error != 0)
		return (error);
	finit(fp, FREAD | FWRITE, SCE_DTYPE_BLOCKPOOL, NULL, &sce_bpool_ops);
	error = finstall(td, fp, &fd, 0, NULL);
	fdrop(fp, td);
	if (error == 0)
		td->td_retval[0] = fd;
	return (error);
}

/* Whole 64 KiB blocks, nonzero, not wrapping (ASSUMED granularity). */
static int
sce_bpool_range(void *uaddr, size_t len, uintptr_t *startp, uintptr_t *endp)
{
	uintptr_t start = (uintptr_t)uaddr;

	if (len == 0 || ((start | len) & SCE_BPOOL_MASK) != 0 ||
	    start + len < start)
		return (EINVAL);
	*startp = start;
	*endp = start + len;
	return (0);
}

/*
 * True when pool reservation records cover [start, end) without a hole; with
 * committed_ok false, also when no block in it is committed yet.
 */
static bool
sce_bpool_covered(struct sce_proc *sp, uintptr_t start, uintptr_t end,
    bool committed_ok)
{
	struct sce_mmap_attr *r;
	uintptr_t cursor = start;

	TAILQ_FOREACH(r, &sp->aspace->mmap_attrs, link) {
		if (r->end <= cursor)
			continue;
		if (r->start > cursor || r->kind != SCE_MMAP_POOL ||
		    (r->committed && !committed_ok))
			return (false);
		cursor = r->end;
		if (cursor >= end)
			return (true);
	}
	return (false);
}

/*
 * 654 blockpool_map(addr, len, type, prot, flags): sceKernelMemoryPoolCommit
 * 0x19cf0 passes its arguments unchanged (READ); the argument order is the
 * public SDK's (ASSUMED). Blocks must lie in a reservation and be
 * decommitted; EINVAL otherwise, ENOMEM past the expanded total (ASSUMED).
 */
int
sys_orbis_blockpool_map(struct thread *td,
    struct orbis_blockpool_map_args *uap)
{
	struct sce_proc *sp;
	struct sce_mmap_attr *r;
	uintptr_t start, end;
	int error;

	error = sce_bpool_range(uap->addr, uap->len, &start, &end);
	if (error != 0)
		return (error);
	if (uap->type < 0 || uap->type >= SCE_DMEM_TYPES ||
	    (uap->prot & ~(SCE_PROT_CPU | SCE_PROT_GPU)) != 0)
		return (EINVAL);
	if (uap->flags != 0)
		sce_unsupported(td, "blockpool_map", "flags %#x ignored",
		    uap->flags);
	sp = sce_proc_get(td->td_proc);
	error = sce_aspace_xlock(sp->aspace);
	if (error != 0)
		return (error);
	for (;;) {
		error = sce_gpu_revoke(sp->aspace, start, end);
		if (error != 0 || sp->aspace->fork_copies == 0)
			break;
		error = sce_aspace_fork_wait(sp->aspace);
		if (error != 0)
			break;
	}
	if (error != 0) { sx_xunlock(&sp->aspace->lock); return (error); }
	if (!sce_bpool_covered(sp, start, end, false)) {
		error = EINVAL;
	} else if (sp->aspace->bpool.total - sp->aspace->bpool.committed <
	    end - start) {
		error = ENOMEM;
	} else {
		error = kern_mprotect(td, start, end - start,
		    uap->prot & SCE_PROT_CPU, 0);
	}
	if (error == 0) {
		sce_mmap_metadata_cover(sp, start, end);
		TAILQ_FOREACH(r, &sp->aspace->mmap_attrs, link) {
			if (r->end <= start)
				continue;
			if (r->start >= end)
				break;
			r->committed = true;
			r->mtype = uap->type;
			r->gpu_prot = uap->prot & SCE_PROT_GPU;
		}
		sp->aspace->bpool.committed += end - start;
	}
	sx_xunlock(&sp->aspace->lock);
	return (error);
}

/* Invalidate the pages behind [start, end): the next commit reads zeros. */
static void
sce_bpool_discard(vm_map_t map, uintptr_t start, uintptr_t end)
{
	vm_map_entry_t entry;
	vm_object_t obj;
	vm_ooffset_t lo, hi;

	vm_map_lock_read(map);
	if (!vm_map_lookup_entry(map, start, &entry))
		entry = vm_map_entry_succ(entry);
	for (; entry != &map->header && entry->start < end;
	    entry = vm_map_entry_succ(entry)) {
		obj = entry->object.vm_object;
		if ((entry->eflags & MAP_ENTRY_IS_SUB_MAP) != 0 || obj == NULL)
			continue;
		lo = entry->offset + (MAX(start, entry->start) - entry->start);
		hi = entry->offset + (MIN(end, entry->end) - entry->start);
		VM_OBJECT_WLOCK(obj);
		vm_object_page_remove(obj, OFF_TO_IDX(lo), OFF_TO_IDX(hi), 0);
		VM_OBJECT_WUNLOCK(obj);
	}
	vm_map_unlock_read(map);
}

/*
 * 655 blockpool_unmap(addr, len, flags): sceKernelMemoryPoolDecommit 0x19d20
 * passes its arguments unchanged (READ). The range must lie in reservations;
 * blocks that are not committed are left as they are (ASSUMED).
 */
int
sys_orbis_blockpool_unmap(struct thread *td,
    struct orbis_blockpool_unmap_args *uap)
{
	struct sce_proc *sp;
	struct sce_mmap_attr *r;
	uintptr_t start, end;
	int error;

	error = sce_bpool_range(uap->addr, uap->len, &start, &end);
	if (error != 0)
		return (error);
	if (uap->flags != 0)
		sce_unsupported(td, "blockpool_unmap", "flags %#x ignored",
		    uap->flags);
	sp = sce_proc_get(td->td_proc);
	error = sce_aspace_xlock(sp->aspace);
	if (error != 0)
		return (error);
	for (;;) {
		error = sce_gpu_revoke(sp->aspace, start, end);
		if (error != 0 || sp->aspace->fork_copies == 0)
			break;
		error = sce_aspace_fork_wait(sp->aspace);
		if (error != 0)
			break;
	}
	if (error != 0) { sx_xunlock(&sp->aspace->lock); return (error); }
	if (!sce_bpool_covered(sp, start, end, true))
		error = EINVAL;
	else
		error = kern_mprotect(td, start, end - start, PROT_NONE, 0);
	if (error == 0) {
		sce_bpool_discard(&td->td_proc->p_vmspace->vm_map, start, end);
		sce_mmap_metadata_cover(sp, start, end);
		TAILQ_FOREACH(r, &sp->aspace->mmap_attrs, link) {
			if (r->end <= start)
				continue;
			if (r->start >= end)
				break;
			if (r->committed)
				sp->aspace->bpool.committed -= r->end - r->start;
			r->committed = false;
			r->mtype = SCE_MTYPE_NONE;
			r->gpu_prot = 0;
		}
	}
	sx_xunlock(&sp->aspace->lock);
	return (error);
}
