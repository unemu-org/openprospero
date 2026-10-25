/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis-only /dev/dmem0..2. No host physical addresses or budget enforcement.
 * Lock order: sce_aspace sx -> VM map -> object. Faults never acquire the sx.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/fcntl.h>
#include <sys/file.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mman.h>
#include <sys/proc.h>
#include <sys/rwlock.h>
#include <sys/sx.h>
#include <sys/syscallsubr.h>
#include <sys/sysent.h>
#include <sys/sysproto.h>
#include <sys/ucred.h>
#include <sys/vnode.h>
#include <vm/vm.h>
#include <vm/pmap.h>
#include <vm/vm_object.h>
#include <vm/vm_map.h>
#include <vm/vm_page.h>
#include <vm/vm_pager.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_net.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

MALLOC_DECLARE(M_SCE_DYNLIB);

/* Central translation boundary: synthetic tokens are currently pool offsets. */
static int
sce_dmem_offset(uint64_t token, uint64_t *offset)
{
	if (token > INT64_MAX)
		return (EINVAL);
	*offset = token;
	return (0);
}

uint64_t
sce_dmem_token(uint64_t offset)
{
	return (offset);
}

void
sce_dmem_init(struct sce_aspace *sa)
{
	int i;

	for (i = 0; i < SCE_DMEM_UNITS; i++)
		TAILQ_INIT(&sa->dmem[i].allocations);
	sa->dmem[0].capacity = SCE_DMEM_CAPACITY;
}

void
sce_dmem_destroy(struct sce_aspace *sa)
{
	struct sce_dmem_allocation *a;
	int i, t;

	for (i = 0; i < SCE_DMEM_UNITS; i++) {
		while ((a = TAILQ_FIRST(&sa->dmem[i].allocations)) != NULL) {
			KASSERT(a->holds == 0, ("destroy registered dmem"));
			TAILQ_REMOVE(&sa->dmem[i].allocations, a, link);
			free(a, M_SCE_DYNLIB);
		}
		for (t = 0; t < SCE_DMEM_TYPES; t++)
			vm_object_deallocate(sa->dmem[i].objects[t]);
	}
}

/* No fd owns a domain: after exec it resolves the calling image's pools. */
static bool
sce_dmem_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

static int
sce_dmem_open(struct cdev *dev __unused, int flags, int fmt __unused,
    struct thread *td)
{
	if (!sce_dmem_orbis(td))
		return (EPERM);
	if ((flags & (FREAD | FWRITE)) != (FREAD | FWRITE))
		return (EACCES);
	return (0);
}

/* Normalize search coordinates, not tokens. Bounds are signed in wrappers. */
static int
sce_dmem_bounds(struct sce_dmem_pool *pool, uint64_t *start, uint64_t *end,
    uint64_t *align)
{
	if (*start > INT64_MAX || *end > INT64_MAX)
		return (EINVAL);
	if (*align == 0)
		*align = SCE_PAGE_SIZE;
	if (*align < SCE_PAGE_SIZE || *align > INT64_MAX ||
	    !powerof2(*align))
		return (EINVAL);
	/* With signed bounds and alignment <= 2^62, roundup cannot wrap. */
	*start = roundup2(*start, *align);
	*end = rounddown2(MIN(*end, pool->capacity), SCE_PAGE_SIZE);
	return (0);
}

/* One deterministic walker for first fit and largest gap, lowest tie. */
static void
sce_dmem_gap(struct sce_dmem_pool *pool, uint64_t start, uint64_t end,
    uint64_t align, uint64_t len, uint64_t *best, uint64_t *size)
{
	struct sce_dmem_allocation *a;
	uint64_t stop, gap;

	*best = *size = 0;
	TAILQ_FOREACH(a, &pool->allocations, link) {
		if (start >= end)
			break;
		if (a->end <= start)
			continue;
		stop = MIN(end, a->start);
		gap = stop > start ? stop - start : 0;
		if (gap > *size) {
			*best = start;
			*size = gap;
		}
		if (len != 0 && gap >= len)
			return;
		start = roundup2(a->end, align);
	}
	if (end > start && end - start > *size) {
		*best = start;
		*size = end - start;
	}
}

/* Caller holds the aspace lock. EINVAL for bad length/type/bounds, EAGAIN
 * when no gap fits. The allocation is recorded at once; sce_dmem_uncarve undoes it. */
int
sce_dmem_carve(struct sce_dmem_pool *pool, uint64_t start, uint64_t end,
    uint64_t align, uint64_t len, uint32_t type, bool pooled, uint64_t *out)
{
	struct sce_dmem_allocation *a, *r;
	uint64_t best, size;
	int error;

	if (len == 0 || (len & SCE_PAGE_MASK) != 0 || type >= SCE_DMEM_TYPES)
		return (EINVAL);
	error = sce_dmem_bounds(pool, &start, &end, &align);
	if (error != 0)
		return (error);
	sce_dmem_gap(pool, start, end, align, len, &best, &size);
	if (size < len)
		return (EAGAIN);
	a = malloc(sizeof(*a), M_SCE_DYNLIB, M_WAITOK | M_ZERO);
	a->start = best;
	a->end = best + len; /* bounded by the gap, cannot wrap */
	a->type = type;
	a->pooled = pooled;
	TAILQ_FOREACH(r, &pool->allocations, link) {
		if (r->start > best) {
			TAILQ_INSERT_BEFORE(r, a, link);
			break;
		}
	}
	if (r == NULL)
		TAILQ_INSERT_TAIL(&pool->allocations, a, link);
	*out = best;
	return (0);
}

/* Roll back the allocation sce_dmem_carve just made at start. */
void
sce_dmem_uncarve(struct sce_dmem_pool *pool, uint64_t start)
{
	struct sce_dmem_allocation *a;

	TAILQ_FOREACH(a, &pool->allocations, link) {
		if (a->start == start) {
			TAILQ_REMOVE(&pool->allocations, a, link);
			free(a, M_SCE_DYNLIB);
			return;
		}
	}
}

static int
sce_dmem_allocate(struct thread *td, struct sce_dmem_pool *pool,
    struct sce_dmem_alloc_args *arg, void *user_arg)
{
	uint64_t best;
	int error;

	/* Never echo user-supplied ABI padding in a successful result. */
	arg->pad = 0;
	error = sce_dmem_carve(pool, arg->start, arg->end, arg->align, arg->len,
	    arg->type, false, &best);
	if (error != 0)
		return (error);
	arg->start = sce_dmem_token(best);
	/* The caller holds the aspace lock through delivery and rollback. No
	 * mapping or release can observe the tentative allocation, even if copyout faults
	 * after another thread changes the destination's protection. */
	error = copyout(arg, user_arg, sizeof(*arg));
	if (error != 0) {
		sce_dmem_uncarve(pool, best);
		return (error);
	}
	if (arg->type != 0 && arg->type != 3 && arg->type != 10)
		sce_unsupported(td, "dmem", "type %u uses assumed WB fallback",
		    arg->type);
	return (0);
}

/* Private Orbis 54 transport, with the public payload first so other devices
 * receiving the same command still see the usual 40-byte INOUT buffer.
 * Native callers are rejected before the driver interprets this envelope. */
struct sce_dmem_alloc_io {
	struct sce_dmem_alloc_args arg;
	void *user_arg;
	bool delivered;
};

/* Native sys_ioctl's final copyout is too late to roll back allocation under
 * the domain lock. Pass its destination through kern_ioctl for this command,
 * preserving the public command's fd/capability checks. The dmem driver owns
 * delivery; other devices/commands retain native INOUT semantics. */
int
sys_orbis_ioctl(struct thread *td, struct orbis_ioctl_args *uap)
{
	struct sce_dmem_alloc_io io;
	struct ioctl_args native = {
		.fd = uap->fd,
		.com = uap->com,
		.data = uap->data,
	};
	int error;

	/* Match native ioctl's truncation, including sign-extended commands. */
	if ((uint32_t)uap->com == SCE_LOCAL_PEER_ENABLE ||
	    (uint32_t)uap->com == SCE_LOCAL_PEER_PID)
		return (sce_net_local_ioctl(td, uap->fd, (uint32_t)uap->com, uap->data));
	if ((uint32_t)uap->com == SCE_NET_P2P_INIT)
		return (sce_net_ioctl(td, uap->fd, uap->data));
	if ((uint32_t)uap->com != SCE_DMEM_ALLOCATE)
		return (sys_ioctl(td, &native));
	error = copyin(uap->data, &io.arg, sizeof(io.arg));
	if (error != 0)
		return (error);
	io.user_arg = uap->data;
	io.delivered = false;
	error = kern_ioctl(td, uap->fd, SCE_DMEM_ALLOCATE, (caddr_t)&io);
	if (error == 0 && !io.delivered)
		error = copyout(&io.arg, uap->data, sizeof(io.arg));
	return (error);
}

/* Direct-range protection is independent of CPU VA permissions. READ fixes
 * the ABI and the 0x10 use in AvSetting/VideoOutSecondary. ASSUMED headless
 * policy: 0x10 grants device-read access, zero revokes it; other modes remain
 * unsupported. No CPU/GPU page-table or hardware-engine success is promised.
 * This state is enforced by the registration API below, not an ioctl no-op. */
static int
sce_dmem_range(struct sce_dmem_pool *pool, uint64_t token, uint64_t len,
    uint64_t *start, uint64_t *end)
{
	int error;

	error = sce_dmem_offset(token, start);
	if (error != 0 || (*start & SCE_PAGE_MASK) != 0 || len == 0 ||
	    (len & SCE_PAGE_MASK) != 0 || *start > pool->capacity ||
	    len > pool->capacity - *start)
		return (EINVAL);
	*end = *start + len;
	return (0);
}

/* Check the entire range before splitting or changing anything. */
static int
sce_dmem_coverage(struct sce_dmem_pool *pool, uint64_t start, uint64_t end)
{
	struct sce_dmem_allocation *a;
	uint64_t cursor = start;

	TAILQ_FOREACH(a, &pool->allocations, link) {
		if (a->end <= cursor)
			continue;
		if (a->start > cursor || a->pooled)
			return (EACCES);
		cursor = MIN(end, a->end);
		if (cursor == end)
			return (0);
	}
	return (EACCES);
}

static void
sce_dmem_split(struct sce_dmem_pool *pool, uint64_t at)
{
	struct sce_dmem_allocation *a, *n;

	TAILQ_FOREACH(a, &pool->allocations, link) {
		if (a->start < at && at < a->end) {
			n = malloc(sizeof(*n), M_SCE_DYNLIB, M_WAITOK);
			*n = *a;
			n->start = at;
			a->end = at;
			TAILQ_INSERT_AFTER(&pool->allocations, a, n, link);
			break;
		}
	}
}

static int
sce_dmem_protect(struct thread *td, struct sce_dmem_pool *pool,
    const struct sce_dmem_protect_args *arg)
{
	struct sce_dmem_allocation *a;
	uint64_t start, end;
	int error;

	/* Never inspect a foreign process/domain through a caller's descriptor. */
	if (arg->pid != 0 && arg->pid != td->td_proc->p_pid)
		return (EPERM);
	if (arg->prot != 0 && arg->prot != SCE_DMEM_DEVICE_READ) {
		sce_unsupported(td, "dmem", "protect mode %#x: unsupported",
		    arg->prot);
		return (EOPNOTSUPP);
	}
	error = sce_dmem_range(pool, arg->start, arg->len, &start, &end);
	if (error != 0)
		return (error);
	error = sce_dmem_coverage(pool, start, end);
	if (error != 0)
		return (error);
	TAILQ_FOREACH(a, &pool->allocations, link) {
		if (a->start < end && a->end > start && a->holds != 0 &&
		    a->device_prot != arg->prot)
			return (EBUSY);
	}
	sce_dmem_split(pool, start);
	sce_dmem_split(pool, end);
	TAILQ_FOREACH(a, &pool->allocations, link)
		if (a->start >= start && a->end <= end)
			a->device_prot = arg->prot;
	return (0);
}

struct sce_dmem_registration {
	struct sce_aspace *aspace;
	struct sce_dmem_pool *pool;
	vm_object_t object;
	uint64_t start, end;
};

/* Lock order: device sx -> aspace sx -> map -> object. Validate live backing,
 * not merely advisory VA metadata or user accessibility. No VA is dereferenced
 * or retained: CPU unmap/replacement is safe while the object/range is held. */
int
sce_dmem_register(struct thread *td, int unit, uint64_t token, uint64_t len,
    uintptr_t address, uint32_t type, struct sce_dmem_registration **out)
{
	struct sce_dmem_registration *registration;
	struct sce_dmem_allocation *a;
	struct sce_dmem_pool *pool;
	struct sce_aspace *sa;
	vm_map_entry_t entry;
	vm_map_t map;
	vm_object_t object;
	uint64_t start, end;
	uintptr_t cursor, vend;
	int error;

	*out = NULL;
	if (!sce_dmem_orbis(td))
		return (EPERM);
	if (unit < 0 || unit >= SCE_DMEM_UNITS || type >= SCE_DMEM_TYPES ||
	    (address & SCE_PAGE_MASK) != 0 || address == 0 ||
	    len > UINTPTR_MAX - address)
		return (EINVAL);
	sa = sce_proc_get(td->td_proc)->aspace;
	pool = &sa->dmem[unit];
	registration = malloc(sizeof(*registration), M_SCE_DYNLIB,
	    M_WAITOK | M_ZERO);
	error = sce_aspace_xlock(sa);
	if (error != 0)
		goto free_registration;
	error = sce_dmem_range(pool, token, len, &start, &end);
	if (error == 0)
		error = sce_dmem_coverage(pool, start, end);
	if (error != 0)
		goto unlock;
	TAILQ_FOREACH(a, &pool->allocations, link) {
		if (a->end <= start || a->start >= end)
			continue;
		if (a->type != type || a->device_prot != SCE_DMEM_DEVICE_READ) {
			error = EACCES;
			goto unlock;
		}
		if (a->holds == UINT_MAX) {
			error = EBUSY;
			goto unlock;
		}
	}
	object = pool->objects[type];
	map = &td->td_proc->p_vmspace->vm_map;
	cursor = address;
	vend = address + len;
	vm_map_lock_read(map);
	if (object == NULL || !vm_map_range_valid(map, address, vend) ||
	    !vm_map_lookup_entry(map, address, &entry))
		error = EFAULT;
	while (error == 0 && cursor < vend) {
		if (entry == &map->header || entry->start > cursor ||
		    (entry->eflags & MAP_ENTRY_IS_SUB_MAP) != 0 ||
		    entry->object.vm_object != object ||
		    entry->offset + cursor - entry->start != start + cursor - address) {
			error = EFAULT;
			break;
		}
		cursor = MIN(vend, entry->end);
		entry = vm_map_entry_succ(entry);
	}
	vm_map_unlock_read(map);
	if (error != 0)
		goto unlock;
	sce_dmem_split(pool, start);
	sce_dmem_split(pool, end);
	TAILQ_FOREACH(a, &pool->allocations, link)
		if (a->start >= start && a->end <= end)
			a->holds++;
	vm_object_reference(object);
	sce_aspace_hold(sa);
	registration->aspace = sa;
	registration->pool = pool;
	registration->object = object;
	registration->start = start;
	registration->end = end;
	*out = registration;
	sx_xunlock(&sa->lock);
	return (0);

unlock:
	sx_xunlock(&sa->lock);
free_registration:
	free(registration, M_SCE_DYNLIB);
	return (error);
}

void
sce_dmem_unregister(struct sce_dmem_registration *registration)
{
	struct sce_dmem_allocation *a;
	struct sce_aspace *sa;

	if (registration == NULL)
		return;
	sa = registration->aspace;
	/* Cleanup must not be interrupted by a signal or fork-gate wait. No
	 * mappings change; removing holds cannot invalidate a copying snapshot
	 * (copying fork is already refused while any dmem allocation exists). */
	sx_xlock(&sa->lock);
	TAILQ_FOREACH(a, &registration->pool->allocations, link) {
		if (a->start >= registration->start && a->end <= registration->end) {
			KASSERT(a->holds != 0, ("dmem registration lost hold"));
			a->holds--;
		}
	}
	sx_xunlock(&sa->lock);
	vm_object_deallocate(registration->object);
	sce_aspace_release(sa);
	free(registration, M_SCE_DYNLIB);
}

/* No allocator mutation until all aliases have been revoked successfully. */
static int
sce_dmem_release(struct thread *td, struct sce_proc *sp,
    struct sce_dmem_pool *pool, const struct sce_dmem_release_args *arg)
{
	struct sce_dmem_allocation *a, *next, *split;
	uint64_t start, end;
	vm_object_t object;
	int error, t;

	error = sce_dmem_offset(arg->start, &start);
	if (error != 0 || (start & SCE_PAGE_MASK) != 0 || arg->len == 0 ||
	    (arg->len & SCE_PAGE_MASK) != 0 || start > pool->capacity ||
	    arg->len > pool->capacity - start)
		return (EINVAL);
	end = start + arg->len;
	/* Pool memory goes back only with the pool (ASSUMED, t1-memory.md). */
	TAILQ_FOREACH(a, &pool->allocations, link) {
		if (a->start < end && a->end > start) {
			if (a->holds != 0 || a->boot_scanin)
				return (EBUSY);
			if (a->pooled)
				return (EINVAL);
		}
	}
	/* At most one middle split in a disjoint allocation list. */
	split = malloc(sizeof(*split), M_SCE_DYNLIB, M_WAITOK | M_ZERO);
	for (t = 0; t < SCE_DMEM_TYPES; t++) {
		object = pool->objects[t];
		if (object == NULL)
			continue;
		error = sce_mmap_revoke(td, sp, object, start, end);
		if (error != 0) {
			free(split, M_SCE_DYNLIB);
			return (error);
		}
	}
	/* All map locks were dropped by revoke. Remove dirty as well as clean
	 * pages in EVERY type object so cross-type reuse is zero-filled too. */
	for (t = 0; t < SCE_DMEM_TYPES; t++) {
		object = pool->objects[t];
		if (object == NULL)
			continue;
		VM_OBJECT_WLOCK(object);
		vm_object_page_remove(object, OFF_TO_IDX(start), OFF_TO_IDX(end), 0);
		VM_OBJECT_WUNLOCK(object);
	}
	TAILQ_FOREACH_SAFE(a, &pool->allocations, link, next) {
		if (a->end <= start || a->start >= end)
			continue;
		if (a->start < start && a->end > end) {
			*split = *a;
			split->start = end;
			a->end = start;
			TAILQ_INSERT_AFTER(&pool->allocations, a, split, link);
			split = NULL;
			break;
		}
		if (a->start < start)
			a->end = start;
		else if (a->end > end)
			a->start = end;
		else {
			TAILQ_REMOVE(&pool->allocations, a, link);
			free(a, M_SCE_DYNLIB);
		}
	}
	free(split, M_SCE_DYNLIB);
	return (0);
}

static int
sce_dmem_ioctl(struct cdev *dev, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	struct sce_dmem_alloc_io *io;
	struct sce_dmem_available_args *av;
	struct sce_dmem_pool *pool;
	struct sce_proc *sp;
	uint64_t start, end, align, best, size;
	int error = 0;

	if (!sce_dmem_orbis(td))
		return (EPERM);
	sp = sce_proc_get(td->td_proc);
	pool = &sp->aspace->dmem[dev2unit(dev)];
	error = sce_aspace_xlock(sp->aspace);
	if (error != 0)
		return (error);
	switch (cmd) {
	case SCE_DMEM_SIZE:
		*(uint64_t *)data = pool->capacity;
		break;
	case SCE_DMEM_ALLOCATE:
		io = (void *)data;
		error = sce_dmem_allocate(td, pool, &io->arg, io->user_arg);
		io->delivered = error == 0;
		break;
	case SCE_DMEM_PROTECT:
		error = sce_dmem_protect(td, pool, (const void *)data);
		break;
	case SCE_DMEM_RELEASE:
		error = sce_dmem_release(td, sp, pool, (void *)data);
		break;
	case SCE_DMEM_AVAILABLE:
		av = (void *)data;
		start = av->start;
		end = av->end;
		align = av->align;
		error = sce_dmem_bounds(pool, &start, &end, &align);
		if (error == 0) {
			sce_dmem_gap(pool, start, end, align, 0, &best, &size);
			av->start = best;
			av->size = size;
		}
		break;
	default:
		error = ENOTTY;
		break;
	}
	sx_xunlock(&sp->aspace->lock);
	return (error);
}

/* Called synchronously by kern_mmap through Orbis 477 with the sx held.
 * Native mmap, inherited fds and any other unadmitted path fail closed.
 * Never acquire the aspace lock here: 477 already holds it non-recursively. */
static int
sce_dmem_mmap_single(struct cdev *dev, vm_ooffset_t *offset, vm_size_t size,
    vm_object_t *object, int prot)
{
	struct thread *td = curthread;
	struct sce_dmem_pool *pool;
	struct sce_dmem_allocation *a;
	struct sce_proc *sp;
	uint64_t start, end, cursor;
	vm_object_t obj;
	int type = -1, error;

	if (!sce_dmem_orbis(td))
		return (EPERM);
	sp = sce_proc_get(td->td_proc);
	if (!sx_xlocked(&sp->aspace->lock) || sp->aspace->dmem_mapper != td)
		return (EPERM);
	sx_assert(&sp->aspace->lock, SA_XLOCKED);
	if ((sp->aspace->dmem_map_flags & (MAP_SHARED | MAP_PRIVATE)) !=
	    MAP_SHARED ||
	    sp->aspace->dmem_map_len == 0 ||
	    (sp->aspace->dmem_map_len & SCE_PAGE_MASK) != 0 ||
	    (sp->aspace->dmem_map_offset & SCE_PAGE_MASK) != 0)
		return (EINVAL);
	error = sce_dmem_offset(*offset, &start);
	pool = &sp->aspace->dmem[dev2unit(dev)];
	if (error != 0 || size == 0 || (size & SCE_PAGE_MASK) != 0 ||
	    start > pool->capacity || size > pool->capacity - start)
		return (EINVAL);
	end = start + size;
	cursor = start;
	TAILQ_FOREACH(a, &pool->allocations, link) {
		if (a->end <= cursor)
			continue;
		if (a->start > cursor || a->pooled ||
		    (type != -1 && type != (int)a->type))
			return (EINVAL);
		type = a->type;
		cursor = MIN(end, a->end);
		if (cursor == end)
			break;
	}
	if (cursor != end)
		return (EINVAL);
	obj = pool->objects[type];
	if (obj == NULL) {
		obj = vm_pager_allocate(OBJT_PHYS, NULL, pool->capacity,
		    prot, 0, td->td_ucred);
		if (obj == NULL)
			return (ENOMEM);
		VM_OBJECT_WLOCK(obj);
		error = vm_object_set_memattr(obj, type == 3 ?
		    VM_MEMATTR_WRITE_COMBINING : VM_MEMATTR_WRITE_BACK);
		VM_OBJECT_WUNLOCK(obj);
		if (error != 0) {
			vm_object_deallocate(obj);
			return (EINVAL); /* VM KPI returns kern_return_t, not errno */
		}
		pool->objects[type] = obj;
	}
	vm_object_reference(obj); /* mapping ref; kern_mmap rolls it back on error */
	*object = obj;
	*offset = start;
	sp->aspace->dmem_map_direct = true;
	return (0);
}

int
sys_orbis_dmem_container(struct thread *td,
    struct orbis_dmem_container_args *uap)
{
	if (uap->container != -1) {
		sce_unsupported(td, "dmem_container", "set pool %d denied",
		    uap->container);
		return (EPERM);
	}
	td->td_retval[0] = 0;
	return (0);
}

static struct cdevsw sce_dmem_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_dmem",
	.d_open = sce_dmem_open,
	.d_ioctl = sce_dmem_ioctl,
	.d_mmap_single = sce_dmem_mmap_single,
};
static struct cdev *sce_dmem_devs[SCE_DMEM_UNITS];

/* Validate the actual held file, not a pathname or a second fd lookup.
 * No meaning beyond admission is assigned to the private Sony flag. */
int
sce_dmem_mmap_check(struct file *fp, int prot __unused, int maxprot __unused,
    int flags __unused)
{
	struct cdevsw *dsw;
	struct cdev *dev;
	int ref, error;

	if (fp->f_type != DTYPE_VNODE || fp->f_vnode == NULL ||
	    fp->f_vnode->v_type != VCHR)
		return (EINVAL);
	dsw = devvn_refthread(fp->f_vnode, &dev, &ref);
	if (dsw == NULL)
		return (EINVAL);
	error = dsw == &sce_dmem_cdevsw ? 0 : EINVAL;
	dev_relthread(dev, ref);
	return (error);
}

void
sce_dmem_unload(void)
{
	int i;

	for (i = 0; i < SCE_DMEM_UNITS; i++) {
		if (sce_dmem_devs[i] != NULL) {
			destroy_dev(sce_dmem_devs[i]);
			sce_dmem_devs[i] = NULL;
		}
	}
}

int
sce_dmem_load(void)
{
	struct make_dev_args args;
	int i, error;

	for (i = 0; i < SCE_DMEM_UNITS; i++) {
		make_dev_args_init(&args);
		args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
		args.mda_devsw = &sce_dmem_cdevsw;
		args.mda_unit = i;
		args.mda_uid = UID_ROOT;
		args.mda_gid = GID_WHEEL;
		args.mda_mode = 0666; /* personality checks are the isolation boundary */
		error = make_dev_s(&args, &sce_dmem_devs[i], "dmem%d", i);
		if (error != 0) {
			sce_dmem_unload();
			return (error);
		}
	}
	return (0);
}
