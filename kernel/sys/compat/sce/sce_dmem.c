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
#include <sys/jail.h>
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
#include <compat/sce/sce_file.h>
#include <compat/sce/sce_lvd.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

MALLOC_DECLARE(M_SCE_DYNLIB);

/* All pools' allocation/grant/object fields are protected by this sx.
 * Order: caller aspace -> registry -> map -> object. Foreign access never
 * takes the owner's aspace lock. Last process detach withdraws a pool under
 * this lock; final aspace release frees it. Mappings retain ordinary VM object
 * references, not owner pointers.
 * No path from a VM fault or object destructor takes either sx. */
static struct sx sce_dmem_lock;
SX_SYSINIT(sce_dmem_lock, &sce_dmem_lock, "sce dmem registry");
static TAILQ_HEAD(, sce_dmem_pool) sce_dmem_pools =
    TAILQ_HEAD_INITIALIZER(sce_dmem_pools);
static uint64_t sce_dmem_next_image;

static int
sce_dmem_offset(struct sce_dmem_pool *pool, uint64_t token, uint64_t *offset)
{
	struct sce_dmem_allocation *a;

	TAILQ_FOREACH(a, &pool->allocations, link) {
		if (!a->retired && token >= a->token &&
		    token - a->token < a->end - a->start) {
			*offset = a->start + token - a->token;
			return (0);
		}
	}
	return (EACCES);
}

/* Called under the owner's aspace lock; only this owner mutates live ranges. */
uint64_t
sce_dmem_token(struct sce_dmem_pool *pool, uint64_t offset)
{
	struct sce_dmem_allocation *a;

	TAILQ_FOREACH(a, &pool->allocations, link)
		if (!a->retired && a->start <= offset && offset < a->end)
			return (a->token + offset - a->start);
	panic("dmem token without allocation");
}

uint64_t
sce_dmem_identity(void)
{
	uint64_t identity;

	sx_xlock(&sce_dmem_lock);
	identity = ++sce_dmem_next_image;
	KASSERT(identity != 0, ("dmem identity exhausted"));
	sx_xunlock(&sce_dmem_lock);
	return (identity);
}

/* Registry lock serializes detachment with grant publication. */
static void
sce_dmem_forget_locked(uint64_t identity)
{
	struct sce_dmem_pool *pool;
	struct sce_dmem_allocation *a;
	unsigned i;

	TAILQ_FOREACH(pool, &sce_dmem_pools, registry)
		TAILQ_FOREACH(a, &pool->allocations, link)
			for (i = 0; i < SCE_DMEM_GRANTS; i++)
				if (a->grants[i].image == identity)
					memset(&a->grants[i], 0, sizeof(a->grants[i]));
}

void
sce_dmem_forget(uint64_t identity)
{
	sx_xlock(&sce_dmem_lock);
	sce_dmem_forget_locked(identity);
	sx_xunlock(&sce_dmem_lock);
}

void
sce_dmem_attach(struct sce_proc *sp)
{
	unsigned i;

	sx_xlock(&sce_dmem_lock);
	KASSERT(!sp->dmem_live, ("duplicate dmem owner"));
	for (i = 0; i < SCE_DMEM_UNITS; i++) {
		KASSERT(sp->aspace->dmem[i].registered, ("attach withdrawn dmem"));
		sp->aspace->dmem[i].owners++;
	}
	sp->dmem_live = true;
	sx_xunlock(&sce_dmem_lock);
}

void
sce_dmem_detach(struct sce_proc *sp)
{
	struct sce_dmem_pool *pool;
	unsigned i;

	sx_xlock(&sce_dmem_lock);
	if (sp->dmem_live) {
		sp->dmem_live = false;
		sce_dmem_forget_locked(sp->dmem_identity);
		for (i = 0; i < SCE_DMEM_UNITS; i++) {
			pool = &sp->aspace->dmem[i];
			KASSERT(pool->owners != 0, ("missing dmem owner"));
			if (--pool->owners == 0) {
				TAILQ_REMOVE(&sce_dmem_pools, pool, registry);
				pool->registered = false;
			}
		}
	}
	sx_xunlock(&sce_dmem_lock);
}

void
sce_dmem_init(struct sce_aspace *sa)
{
	uint64_t image;
	int i;

	image = sce_dmem_identity();
	sx_xlock(&sce_dmem_lock);
	for (i = 0; i < SCE_DMEM_UNITS; i++) {
		TAILQ_INIT(&sa->dmem[i].allocations);
		sa->dmem[i].image = image;
		sa->dmem[i].unit = i;
		TAILQ_INSERT_TAIL(&sce_dmem_pools, &sa->dmem[i], registry);
		sa->dmem[i].registered = true;
	}
	sa->dmem[0].capacity = SCE_DMEM_CAPACITY;
	sx_xunlock(&sce_dmem_lock);
}

void
sce_dmem_destroy(struct sce_aspace *sa)
{
	struct sce_dmem_allocation *a;
	int i, t;

	sx_xlock(&sce_dmem_lock);
	for (i = 0; i < SCE_DMEM_UNITS; i++) {
		if (sa->dmem[i].registered) {
			TAILQ_REMOVE(&sce_dmem_pools, &sa->dmem[i], registry);
			sa->dmem[i].registered = false;
		}
		while ((a = TAILQ_FIRST(&sa->dmem[i].allocations)) != NULL) {
			KASSERT(a->holds == 0, ("destroy registered dmem"));
			TAILQ_REMOVE(&sa->dmem[i].allocations, a, link);
			free(a, M_SCE_DYNLIB);
		}
		for (t = 0; t < SCE_DMEM_TYPES; t++)
			vm_object_deallocate(sa->dmem[i].objects[t]);
		if (sa->dmem[i].prison != NULL)
			prison_free(sa->dmem[i].prison);
	}
	sx_xunlock(&sce_dmem_lock);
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

/* Only the pool reference remains: there can be no surviving view to this
 * object. Registry serialization prevents a new foreign reference appearing;
 * copying fork with direct views is refused. Reclaim quarantined slices lazily. */
static void
sce_dmem_reap(struct sce_dmem_pool *pool)
{
	struct sce_dmem_allocation *a, *next;
	vm_object_t object;

	TAILQ_FOREACH_SAFE(a, &pool->allocations, link, next) {
		if (!a->retired)
			continue;
		object = pool->objects[a->type];
		VM_OBJECT_WLOCK(object);
		if (object->ref_count != 1) {
			VM_OBJECT_WUNLOCK(object);
			continue;
		}
		vm_object_page_remove(object, OFF_TO_IDX(a->start), OFF_TO_IDX(a->end), 0);
		VM_OBJECT_WUNLOCK(object);
		TAILQ_REMOVE(&pool->allocations, a, link);
		free(a, M_SCE_DYNLIB);
	}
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

/* ASSUMED: first-fit jail/unit tokens, including quarantined ranges. */
static int
sce_dmem_token_gap(struct sce_dmem_pool *owner, uint64_t start, uint64_t end,
    uint64_t align, uint64_t len, uint64_t *token, uint64_t *size)
{
	struct sce_dmem_pool *pool;
	struct sce_dmem_allocation *a;
	uint64_t next, stop, limit;

	*token = *size = 0;
	while (start < end) {
		next = start;
		stop = end;
		TAILQ_FOREACH(pool, &sce_dmem_pools, registry) {
			if (pool->unit != owner->unit ||
			    pool->prison != curthread->td_ucred->cr_prison)
				continue;
			TAILQ_FOREACH(a, &pool->allocations, link) {
				limit = a->token + a->end - a->start;
				if (limit <= start)
					continue;
				if (a->token <= start)
					next = MAX(next, roundup2(limit, align));
				else
					stop = MIN(stop, a->token);
			}
		}
		if (next != start) {
			start = next;
			continue;
		}
		if (stop - start > *size) {
			*token = start;
			*size = stop - start;
		}
		if (len != 0 && *size >= len)
			return (0);
		start = roundup2(stop, align);
	}
	return (len == 0 ? 0 : EAGAIN);
}

/* ASSUMED: dry-run the carve with normalized bounds under the registry lock.
 * Private offsets and jail/unit tokens must both fit the same request. */
static int
sce_dmem_search(struct sce_dmem_pool *pool, uint64_t start, uint64_t end,
    uint64_t align, uint64_t len, uint64_t *offset, uint64_t *token)
{
	uint64_t size;

	sce_dmem_gap(pool, start, end, align, len, offset, &size);
	if (size < len)
		return (EAGAIN);
	return (sce_dmem_token_gap(pool, *offset, end, align, len, token, &size));
}

/* ASSUMED: largest allocatable 16 KiB length and the token carve would return.
 * Success is monotonic in length; at most 49 bisections for signed bounds. */
static void
sce_dmem_available(struct sce_dmem_pool *pool, uint64_t start, uint64_t end,
    uint64_t align, uint64_t *token, uint64_t *size)
{
	uint64_t low = 0, high, mid, offset, candidate;

	high = end > start ? (end - start) / SCE_PAGE_SIZE : 0;
	while (low < high) {
		mid = low + (high - low + 1) / 2;
		if (sce_dmem_search(pool, start, end, align, mid * SCE_PAGE_SIZE,
		    &offset, &candidate) == 0)
			low = mid;
		else
			high = mid - 1;
	}
	*token = 0;
	*size = low * SCE_PAGE_SIZE;
	if (low != 0)
		sce_dmem_search(pool, start, end, align, *size, &offset, token);
}

/* Caller holds the aspace lock. EINVAL for bad length/type/bounds, EAGAIN
 * when no gap fits. The allocation is recorded at once; sce_dmem_uncarve undoes it. */
static int
sce_dmem_carve_locked(struct sce_dmem_pool *pool, uint64_t start, uint64_t end,
    uint64_t align, uint64_t len, uint32_t type, bool pooled, uint64_t *out)
{
	struct sce_dmem_allocation *a, *r;
	uint64_t best, token;
	int error;

	if (len == 0 || (len & SCE_PAGE_MASK) != 0 || type >= SCE_DMEM_TYPES)
		return (EINVAL);
	error = sce_dmem_bounds(pool, &start, &end, &align);
	if (error != 0)
		return (error);
	sce_dmem_reap(pool);
	error = sce_dmem_search(pool, start, end, align, len, &best, &token);
	if (error != 0)
		return (error);
	a = malloc(sizeof(*a), M_SCE_DYNLIB, M_WAITOK | M_ZERO);
	a->token = token;
	if (pool->prison == NULL) {
		pool->prison = curthread->td_ucred->cr_prison;
		prison_hold(pool->prison);
	}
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

int
sce_dmem_carve(struct sce_dmem_pool *pool, uint64_t start, uint64_t end,
    uint64_t align, uint64_t len, uint32_t type, bool pooled, uint64_t *out)
{
	int error;

	sx_xlock(&sce_dmem_lock);
	error = sce_dmem_carve_locked(pool, start, end, align, len, type, pooled, out);
	sx_xunlock(&sce_dmem_lock);
	return (error);
}

/* Roll back the allocation sce_dmem_carve just made at start. */
static void
sce_dmem_uncarve_locked(struct sce_dmem_pool *pool, uint64_t start)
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

void
sce_dmem_uncarve(struct sce_dmem_pool *pool, uint64_t start)
{
	sx_xlock(&sce_dmem_lock);
	sce_dmem_uncarve_locked(pool, start);
	sx_xunlock(&sce_dmem_lock);
}

static int
sce_dmem_allocate(struct thread *td, struct sce_dmem_pool *pool,
    struct sce_dmem_alloc_args *arg, void *user_arg, bool main)
{
	uint64_t best;
	int error;

	/* Never echo user-supplied ABI padding in a successful result. */
	arg->pad = 0;
	/* READ main wrapper supplies zero bounds and returns the token at +0.
	 * ASSUMED placement: reuse this domain's bounded allocator over its
	 * existing capacity. No separate budget or privileged memory pool. */
	if (main && (arg->start != 0 || arg->end != 0))
		return (EINVAL);
	error = sce_dmem_carve_locked(pool, arg->start,
	    main ? pool->capacity : arg->end, arg->align, arg->len,
	    arg->type, false, &best);
	if (error != 0)
		return (error);
	arg->start = sce_dmem_token(pool, best);
	/* The caller holds the aspace lock through delivery and rollback. No
	 * mapping or release can observe the tentative allocation, even if copyout faults
	 * after another thread changes the destination's protection. */
	error = copyout(arg, user_arg, sizeof(*arg));
	if (error != 0) {
		sce_dmem_uncarve_locked(pool, best);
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
	if ((uint32_t)uap->com == SCE_LVD_ATTACH)
		return (sce_lvd_user_ioctl(td, uap->fd, uap->data));
	if ((uint32_t)uap->com == SCE_FILE_ALLOCATE)
		return (sce_file_allocate(td, uap->fd, uap->data));
	if ((uint32_t)uap->com == SCE_LOCAL_PEER_ENABLE ||
	    (uint32_t)uap->com == SCE_LOCAL_PEER_PID)
		return (sce_net_local_ioctl(td, uap->fd, (uint32_t)uap->com, uap->data));
	if ((uint32_t)uap->com == SCE_NET_P2P_INIT)
		return (sce_net_ioctl(td, uap->fd, uap->data));
	if ((uint32_t)uap->com != SCE_DMEM_ALLOCATE &&
	    (uint32_t)uap->com != SCE_DMEM_ALLOCATE_MAIN)
		return (sys_ioctl(td, &native));
	error = copyin(uap->data, &io.arg, sizeof(io.arg));
	if (error != 0)
		return (error);
	io.user_arg = uap->data;
	io.delivered = false;
	error = kern_ioctl(td, uap->fd, (uint32_t)uap->com, (caddr_t)&io);
	if (error == 0 && !io.delivered)
		error = copyout(&io.arg, uap->data, sizeof(io.arg));
	return (error);
}

/* Translate opaque token coordinates to a fully covered owner-local range.
 * Default/device protection and per-image map-time grants are separate from
 * CPU VA permissions. Retail result/policies: t2-dmem-sharing.md. */
static int
sce_dmem_range(struct sce_dmem_pool *pool, uint64_t token, uint64_t len,
    uint64_t *start, uint64_t *end)
{
	struct sce_dmem_allocation *a;
	uint64_t cursor;
	int error;

	if (token > INT64_MAX || (token & SCE_PAGE_MASK) != 0 || len == 0 ||
	    (len & SCE_PAGE_MASK) != 0 || len > pool->capacity)
		return (EINVAL);
	error = sce_dmem_offset(pool, token, start);
	if (error != 0)
		return (error);
	if (*start > pool->capacity - len)
		return (EINVAL);
	*end = *start + len;
	cursor = *start;
	TAILQ_FOREACH(a, &pool->allocations, link) {
		if (a->end <= cursor)
			continue;
		if (a->start > cursor || a->retired ||
		    a->token + cursor - a->start != token + cursor - *start)
			return (EACCES);
		cursor = MIN(*end, a->end);
		if (cursor == *end)
			return (0);
	}
	return (EACCES);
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
		if (a->start > cursor || a->pooled || a->retired)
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
			n->token += at - n->start;
			n->start = at;
			a->end = at;
			TAILQ_INSERT_AFTER(&pool->allocations, a, n, link);
			break;
		}
	}
}

/* Resolve an image, not just a reusable PID. No registry/aspace lock here.
 * ASSUMED authorization: an owner may grant to its own live child; a trusted
 * system exec profile may grant to other visible Sony images in this jail.
 * ptype and inherited descriptors confer no broker authority. */
static int
sce_dmem_target(struct thread *td, int pid, struct sce_proc **result)
{
	struct proc *p;
	struct sce_proc *target, *owner = sce_proc_get(td->td_proc);
	bool system;
	int error;

	*result = NULL;
	if (pid == 0 || pid == td->td_proc->p_pid)
		return (0);
	if (pid < 0)
		return (EINVAL);
	sx_slock(&owner->lock);
	system = !owner->title;
	sx_sunlock(&owner->lock);
	sx_slock(&proctree_lock);
	p = pfind(pid);
	if (p == NULL) {
		sx_sunlock(&proctree_lock);
		return (ESRCH);
	}
	error = p_cansee(td, p);
	if (error == 0 && (p->p_sysent != sce_exec_sysvec ||
	    (p->p_flag & P_WEXIT) != 0 ||
	    p->p_ucred->cr_prison != td->td_ucred->cr_prison))
		error = ESRCH;
	if (error == 0 && !system && p->p_pptr != td->td_proc)
		error = EPERM;
	target = error == 0 ? sce_proc_hold(p) : NULL;
	PROC_UNLOCK(p);
	sx_sunlock(&proctree_lock);
	if (target != NULL) {
		*result = target; /* caller releases after publication/unlock */
	} else if (error == 0)
		error = ESRCH;
	return (error);
}

static int
sce_dmem_protect(struct thread *td, struct sce_dmem_pool *pool,
    const struct sce_dmem_protect_args *arg, uint64_t image)
{
	struct sce_dmem_allocation *a;
	uint64_t start, end;
	unsigned i, slot;
	int error;

	if ((arg->prot & ~0x33U) != 0)
		return (EOPNOTSUPP);
	error = sce_dmem_range(pool, arg->start, arg->len, &start, &end);
	if (error == 0)
		error = sce_dmem_coverage(pool, start, end);
	if (error != 0)
		return (error);
	/* PID zero changes the direct device default, not the owner's VA or
	 * implicit owner mapping authority. Foreign mappings remain deny-default. */
	if (image == 0) {
		TAILQ_FOREACH(a, &pool->allocations, link)
			if (a->start < end && a->end > start && a->holds != 0 &&
			    a->device_prot != arg->prot)
				return (EBUSY);
	} else {
		/* Preflight every intersected slice before splitting/updating. */
		TAILQ_FOREACH(a, &pool->allocations, link) {
			if (a->end <= start || a->start >= end)
				continue;
			for (i = 0; i < SCE_DMEM_GRANTS; i++)
				if (a->grants[i].image == image || a->grants[i].image == 0)
					break;
			if (i == SCE_DMEM_GRANTS && arg->prot != 0)
				return (EAGAIN);
		}
	}
	sce_dmem_split(pool, start);
	sce_dmem_split(pool, end);
	TAILQ_FOREACH(a, &pool->allocations, link) {
		if (a->start < start || a->end > end)
			continue;
		if (image == 0) {
			a->device_prot = arg->prot;
			continue;
		}
		slot = SCE_DMEM_GRANTS;
		for (i = 0; i < SCE_DMEM_GRANTS; i++) {
			if (a->grants[i].image == image) { slot = i; break; }
			if (slot == SCE_DMEM_GRANTS && a->grants[i].image == 0)
				slot = i;
		}
		if (slot < SCE_DMEM_GRANTS)
			a->grants[slot] = (struct sce_dmem_grant){
			    arg->pid, arg->prot, arg->prot == 0 ? 0 : image };
	}
	(void)td;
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
	sx_xlock(&sce_dmem_lock);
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
	sx_xunlock(&sce_dmem_lock);
	sx_xunlock(&sa->lock);
	return (0);

unlock:
	sx_xunlock(&sce_dmem_lock);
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
	sx_xlock(&sce_dmem_lock);
	TAILQ_FOREACH(a, &registration->pool->allocations, link) {
		if (a->start >= registration->start && a->end <= registration->end) {
			KASSERT(a->holds != 0, ("dmem registration lost hold"));
			a->holds--;
		}
	}
	sx_xunlock(&sce_dmem_lock);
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
	struct sce_dmem_allocation *a, *next;
	uint64_t start, end;
	vm_object_t object;
	int error, t;

	error = sce_dmem_range(pool, arg->start, arg->len, &start, &end);
	if (error != 0)
		return (error);
	TAILQ_FOREACH(a, &pool->allocations, link) {
		if (a->start < end && a->end > start) {
			if (a->holds != 0 || a->boot_scanin)
				return (EBUSY);
			if (a->pooled)
				return (EINVAL);
		}
	}
	for (t = 0; t < SCE_DMEM_TYPES; t++) {
		object = pool->objects[t];
		if (object != NULL &&
		    (error = sce_mmap_revoke(td, sp, object, start, end)) != 0)
			return (error);
	}
	sce_dmem_split(pool, start);
	sce_dmem_split(pool, end);
	TAILQ_FOREACH_SAFE(a, &pool->allocations, link, next) {
		if (a->start < start || a->end > end)
			continue;
		if (a->shared) {
			/* OPEN retail lifetime. ASSUMED safe retention: existing foreign
			 * VM refs retain bytes; no new maps/queries/grants. Quarantine
			 * backing and tokens until aliases disappear (lazy reap), or
			 * owner exit drops the pool reference. */
			a->retired = true;
			memset(a->grants, 0, sizeof(a->grants));
			continue;
		}
		for (t = 0; t < SCE_DMEM_TYPES; t++) {
			object = pool->objects[t];
			if (object == NULL)
				continue;
			VM_OBJECT_WLOCK(object);
			vm_object_page_remove(object, OFF_TO_IDX(a->start), OFF_TO_IDX(a->end), 0);
			VM_OBJECT_WUNLOCK(object);
		}
		TAILQ_REMOVE(&pool->allocations, a, link);
		free(a, M_SCE_DYNLIB);
	}
	sce_dmem_reap(pool);
	return (0);
}

/* Queryable tokens are global within a jail. Knowing a token grants no map
 * permission (MEASURED child GetType/DirectMemoryQuery before grant). */
static struct sce_dmem_allocation *
sce_dmem_find(struct thread *td, unsigned unit, uint64_t token, bool next,
    struct sce_dmem_pool **out)
{
	struct sce_dmem_pool *pool;
	struct sce_dmem_allocation *a, *best = NULL;

	TAILQ_FOREACH(pool, &sce_dmem_pools, registry) {
		if (pool->unit != unit || pool->prison != td->td_ucred->cr_prison)
			continue;
		TAILQ_FOREACH(a, &pool->allocations, link) {
			if (!a->retired && !a->pooled && token >= a->token &&
			    token - a->token < a->end - a->start) {
				*out = pool;
				return (a);
			}
			/* ASSUMED next-above search; containing is MEASURED s02_dmem.expected D5. */
			if (next && !a->retired && !a->pooled && a->token > token &&
			    (best == NULL || a->token < best->token)) {
				best = a;
				*out = pool;
			}
		}
	}
	return (best);
}

static int
sce_dmem_ioctl(struct cdev *dev, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	struct sce_dmem_alloc_io *io;
	struct sce_dmem_available_args *av;
	struct sce_dmem_pool *pool;
	struct sce_proc *sp, *target = NULL;
	uint64_t start, end, align, best, size, image = 0;
	struct sce_dmem_allocation *allocation;
	struct sce_dmem_pool *found;
	struct sce_dmem_type_args *ta;
	struct sce_dmem_query_args *qa;
	struct sce_dmem_transfer_args *tr;
	struct sce_dmem_info info = {0};
	int error = 0, ptype, t;

	if (!sce_dmem_orbis(td))
		return (EPERM);
	sp = sce_proc_get(td->td_proc);
	pool = &sp->aspace->dmem[dev2unit(dev)];
	sx_slock(&sp->lock);
	ptype = sp->ptype;
	sx_sunlock(&sp->lock);
	if (cmd == SCE_DMEM_PROTECT) {
		error = sce_dmem_target(td, ((struct sce_dmem_protect_args *)data)->pid, &target);
		if (error != 0)
			return (error);
	}
	error = sce_aspace_xlock(sp->aspace);
	if (error != 0) {
		if (target != NULL)
			sce_proc_release(target);
		return (error);
	}
	if (cmd == SCE_DMEM_RELEASE || cmd == SCE_DMEM_CHECKED_RELEASE) {
		const struct sce_dmem_release_args *release = (const void *)data;
		sx_xlock(&sce_dmem_lock);
		error = sce_dmem_range(pool, release->start, release->len, &start, &end);
		/* MEASURED s02_dmem.expected D5: checked holes return ENOENT atomically.
		 * ASSUMED ordinary Release keeps EACCES; retail unmeasured (experiment 3). */
		if (cmd == SCE_DMEM_CHECKED_RELEASE && error == EACCES)
			error = ENOENT;
		sx_xunlock(&sce_dmem_lock);
		/* Pool objects remain owned by the aspace; revalidate tokens below
		 * after every dropped-lock wait. Foreign shared aliases retain their
		 * allocation under the existing retired-allocation policy. */
		for (t = 0; error == 0 && t < SCE_DMEM_TYPES; t++)
			if (pool->objects[t] != NULL)
				error = sce_gpu_revoke_object(sp->aspace, pool->objects[t], start, end);
		if (error != 0) { sx_xunlock(&sp->aspace->lock); return (error); }
	}
	sx_xlock(&sce_dmem_lock);
	if (target != NULL) {
		if (!target->dmem_live) {
			error = ESRCH;
			goto out;
		}
		image = target->dmem_identity;
	}
	switch (cmd) {
	case SCE_DMEM_SIZE:
		*(uint64_t *)data = pool->capacity;
		break;
	case SCE_DMEM_ALLOCATE:
	case SCE_DMEM_ALLOCATE_MAIN:
		io = (void *)data;
		error = sce_dmem_allocate(td, pool, &io->arg, io->user_arg,
		    cmd == SCE_DMEM_ALLOCATE_MAIN);
		io->delivered = error == 0;
		break;
	case SCE_DMEM_PROTECT:
		error = sce_dmem_protect(td, pool, (const void *)data, image);
		break;
	case SCE_DMEM_TRANSFER:
		tr = (void *)data;
		error = sce_dmem_range(pool, tr->token, tr->len, &start, &end);
		if (error == 0)
			error = sce_dmem_coverage(pool, start, end);
		/* MEASURED own-class repeat is an accounting no-op. Cross-class
		 * accounting is OPEN; explicitly refuse, never fake a transfer. */
		if (error == 0 && tr->selector != (uint32_t)ptype)
			error = EOPNOTSUPP;
		tr->pad = 0;
		break;
	case SCE_DMEM_GET_TYPE:
		ta = (void *)data;
		allocation = sce_dmem_find(td, dev2unit(dev), ta->token, false, &found);
		error = allocation == NULL ? ENOENT : 0;
		if (allocation != NULL) {
			ta->start = allocation->token;
			ta->end = ta->start + allocation->end - allocation->start;
			ta->type = allocation->type;
			ta->pad = 0;
		}
		break;
	case SCE_DMEM_QUERY:
		qa = (void *)data;
		if (qa->container != (unsigned)dev2unit(dev) || qa->flags > 1 ||
		    qa->zero != 0 || qa->size != sizeof(info)) {
			error = EINVAL;
			break;
		}
		allocation = sce_dmem_find(td, dev2unit(dev), qa->token, qa->flags == 1, &found);
		if (allocation == NULL) { error = EACCES; break; }
		info.start = allocation->token;
		info.end = info.start + allocation->end - allocation->start;
		info.type = allocation->type;
		/* Snapshot complete; nested copyout follows both unlocks below. */
		break;
	case SCE_DMEM_RELEASE:
	case SCE_DMEM_CHECKED_RELEASE:
		if (cmd == SCE_DMEM_CHECKED_RELEASE) {
			const struct sce_dmem_release_args *release = (const void *)data;

			/* Revalidate coverage after GPU waits; preserve revoke errors. */
			error = sce_dmem_range(pool, release->start, release->len, &start, &end);
			if (error != 0) {
				if (error == EACCES)
					error = ENOENT;
				break;
			}
		}
		error = sce_dmem_release(td, sp, pool, (void *)data);
		break;
	case SCE_DMEM_AVAILABLE:
		av = (void *)data;
		start = av->start;
		end = av->end;
		align = av->align;
		error = sce_dmem_bounds(pool, &start, &end, &align);
		if (error == 0) {
			sce_dmem_reap(pool);
			sce_dmem_available(pool, start, end, align, &best, &size);
			av->start = best;
			av->size = size;
		}
		break;
	default:
		error = ENOTTY;
		break;
	}
out:
	sx_xunlock(&sce_dmem_lock);
	sx_xunlock(&sp->aspace->lock);
	if (target != NULL)
		sce_proc_release(target);
	if (error == 0 && cmd == SCE_DMEM_QUERY)
		error = copyout(&info, (void *)(uintptr_t)qa->info, sizeof(info));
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
	sx_xlock(&sce_dmem_lock);
	/* Pooled coordinates are owned but deliberately excluded from global
	 * direct queries/maps. Preserve their distinct invalid-mapping result. */
	pool = &sp->aspace->dmem[dev2unit(dev)];
	TAILQ_FOREACH(a, &pool->allocations, link)
		if (a->pooled && *offset >= a->token &&
		    *offset - a->token < a->end - a->start) {
			error = EINVAL;
			goto out;
		}
	a = sce_dmem_find(td, dev2unit(dev), *offset, false, &pool);
	error = EACCES;
	if (a == NULL || size == 0 || (size & SCE_PAGE_MASK) != 0 ||
	    (*offset & SCE_PAGE_MASK) != 0 ||
	    size > pool->capacity - (a->start + *offset - a->token))
		goto out;
	start = a->start + *offset - a->token;
	end = start + size;
	cursor = start;
	type = a->type;
	/* One object/type and contiguous tokens over the complete requested range. */
	TAILQ_FOREACH(a, &pool->allocations, link) {
		if (a->end <= cursor)
			continue;
		if (a->start > cursor || a->retired || a->pooled || a->type != (unsigned)type ||
		    a->token + cursor - a->start != *offset + cursor - start)
			goto out;
		if (pool != &sp->aspace->dmem[dev2unit(dev)]) {
			unsigned i;
			for (i = 0; i < SCE_DMEM_GRANTS; i++)
				if (a->grants[i].pid == td->td_proc->p_pid &&
				    a->grants[i].image == sp->dmem_identity)
					break;
			if (i == SCE_DMEM_GRANTS ||
			    ((unsigned)sp->aspace->dmem_map_prot & ~a->grants[i].prot) != 0 ||
			    a->grants[i].prot == 0)
				goto out;
		}
		cursor = MIN(end, a->end);
		if (cursor == end)
			break;
	}
	if (cursor != end)
		goto out;
	obj = pool->objects[type];
	if (obj == NULL) {
		obj = vm_pager_allocate(OBJT_PHYS, NULL, pool->capacity,
		    prot, 0, td->td_ucred);
		if (obj == NULL) {
			error = ENOMEM;
			goto out;
		}
		VM_OBJECT_WLOCK(obj);
		error = vm_object_set_memattr(obj, type == 3 ?
		    VM_MEMATTR_WRITE_COMBINING : VM_MEMATTR_WRITE_BACK);
		VM_OBJECT_WUNLOCK(obj);
		if (error != 0) {
			vm_object_deallocate(obj);
			error = EINVAL; /* VM KPI returns kern_return_t, not errno */
			goto out;
		}
		pool->objects[type] = obj;
	}
	vm_object_reference(obj); /* mapping ref; kern_mmap rolls it back on error */
	*object = obj;
	sp->aspace->dmem_map_delta = *offset - start;
	*offset = start;
	sp->aspace->dmem_map_direct = true;
	sp->aspace->dmem_map_object = obj;
	sp->aspace->dmem_map_type = type;
	/* shared is conservative even if kern_mmap subsequently fails. */
	if (pool != &sp->aspace->dmem[dev2unit(dev)])
		TAILQ_FOREACH(a, &pool->allocations, link)
			if (a->start < end && a->end > start)
				a->shared = true;
	error = 0;
out:
	sx_xunlock(&sce_dmem_lock);
	return (error);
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

/* ASSUMED policy A: wrappers use 1/2/4; aliases already work (MEASURED
 * s02_dmem.expected D4). No mode changes the existing alias policy. */
int
sys_orbis_enable_dmem_aliasing(struct thread *td,
    struct orbis_enable_dmem_aliasing_args *uap)
{
	if (!sce_dmem_orbis(td))
		return (EPERM);
	if (uap->mode != 1 && uap->mode != 2 && uap->mode != 4)
		return (EINVAL);
	td->td_retval[0] = 0;
	return (0);
}
