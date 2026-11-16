/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Sony state across fork, rfork and exec (ADR-013 and its fork-gate amendment).
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/eventhandler.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/sysent.h>
#include <sys/unistd.h>

#include <vm/vm.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_budget.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

MALLOC_DECLARE(M_SCE_DYNLIB);
static eventhandler_tag sce_fork_tag;
#if defined(SCE_HOST_AMD64) || defined(SCE_HOST_ARM64)
static eventhandler_tag sce_xi_exit_tag;

static void
sce_xi_process_exit(void *arg __unused, struct proc *p)
{

	if (p->p_sysent == sce_exec_sysvec)
		sce_xi_lifecycle_proc_exit(p);
}
#endif

/* Recheck the copying-fork gate with the exclusive lock already held.
 * Returns locked, including on interruption. A successful wait can drop the
 * lock: a mutator must repeat its GPU revoke, then check fork_copies in that
 * same lock hold before changing VM or metadata. This wait alone does not
 * preserve a previously revoked range against GPU re-pinning.
 * Both acquisition and gate sleep are interruptible: fork1 may need these
 * siblings at SINGLE_BOUNDARY. An interrupted wait returns the errno of
 * sx_xlock_sig/sx_sleep (EINTR or ERESTART, by the handler's SA_RESTART), as
 * any FreeBSD interruptible sleep does, before any change.
 * Copying forks have priority: a mutator waits while any copying fork is in
 * progress, so back-to-back copying forks can delay mutators indefinitely
 * (accepted; Sony callers fork rarely and mostly with RFMEM).
 */
int
sce_aspace_fork_wait(struct sce_aspace *sa)
{
	int error;

	sx_assert(&sa->lock, SA_XLOCKED);
	while (sa->fork_copies != 0) {
		error = sx_sleep(sa, &sa->lock, PCATCH,
		    "scefork", 0);
		if (error != 0)
			return (error);
	}
	return (0);
}

/* On success the caller owns the exclusive lock through its VM operation;
 * on error it owns no lock. */
int
sce_aspace_xlock(struct sce_aspace *sa)
{
	int error;

	error = sx_xlock_sig(&sa->lock);
	if (error != 0)
		return (error);
	error = sce_aspace_fork_wait(sa);
	if (error != 0)
		sx_xunlock(&sa->lock);
	return (error);
}

/* As sce_aspace_xlock(), but never sleeps on a closed copying-fork gate: it
 * then returns EWOULDBLOCK owning no lock. For callers that hold a lock a
 * sibling of the forking thread may need to reach SINGLE_BOUNDARY. */
int
sce_aspace_xlock_nowait(struct sce_aspace *sa)
{
	int error;

	error = sx_xlock_sig(&sa->lock);
	if (error == 0 && sa->fork_copies != 0) {
		sx_xunlock(&sa->lock);
		error = EWOULDBLOCK;
	}
	return (error);
}

/* All non-NULL table/name pointers belong to dynlib, except the static
 * executable's literal empty module name (its dynlib is NULL).
 */
static const void *
sce_obj_rebase(const struct sce_obj *old, struct sce_obj *obj, const void *p)
{

	if (p == NULL || old->dynlib == NULL)
		return (p);
	return (obj->dynlib + ((const char *)p - old->dynlib));
}

static struct sce_aspace *
sce_aspace_copy(struct sce_aspace *old)
{
	struct sce_aspace *sa;
	struct sce_obj *o, *n;
	struct sce_mmap_attr *a, *b;
	int i;

	sx_assert(&old->lock, SA_SLOCKED);
	KASSERT(old->fork_copies != 0, ("Sony fork without closed gate"));
	sa = sce_aspace_alloc();
	sa->next_handle = old->next_handle;
	sa->startup_error = old->startup_error;
	sa->startup_done = old->startup_done;
	sa->gc_status_mapped = old->gc_status_mapped; /* native VM copies the area */
	sa->resolver_stub = old->resolver_stub;
	sa->next_tls_index = old->next_tls_index;
	sa->static_tls_size = old->static_tls_size;
	sa->static_tls_align = old->static_tls_align;
	if (old->static_exec != NULL) {
		sa->static_exec = malloc(sizeof(*sa->static_exec), M_SCE_DYNLIB,
		    M_WAITOK);
		*sa->static_exec = *old->static_exec;
	}
	/* Admission (sce_fork_memory_busy) forbids allocations/reservations;
	 * a pool expand is a dmem allocation, so the pool is empty too.
	 * Transient mapper fields and the gate start empty. Empty domains
	 * retain their capacities. */
	KASSERT(old->bpool.total == 0 && old->bpool.committed == 0,
	    ("Sony copying fork with a memory pool"));
	sa->mem = old->mem;
	for (i = 0; i < SCE_DMEM_UNITS; i++)
		sa->dmem[i].capacity = old->dmem[i].capacity;
	TAILQ_FOREACH(o, &old->objs, link) {
		n = malloc(sizeof(*n), M_SCE_DYNLIB, M_WAITOK);
		*n = *o;
		if (o->dynlib != NULL) {
			n->dynlib = malloc(o->dynlib_size, M_SCE_DYNLIB, M_WAITOK);
			memcpy(n->dynlib, o->dynlib, o->dynlib_size);
		}
		/* PLT state is private to a copying fork, including once-only logs. */
#define COPY_PLT(field, count) do { \
		if ((count) != 0) { \
			n->field = mallocarray((count), sizeof(*n->field), \
			    M_SCE_DYNLIB, M_WAITOK); \
			memcpy(n->field, o->field, (count) * sizeof(*n->field)); \
		} \
} while (0)
		COPY_PLT(plt_rela, o->nplt_slots);
		COPY_PLT(plt_cont, o->nplt_slots);
		COPY_PLT(plt_compact, o->nplt_slots);
		COPY_PLT(lazy_miss_logged, (o->nplt_slots + 63) / 64);
#undef COPY_PLT
		n->strtab = sce_obj_rebase(o, n, o->strtab);
		n->symtab = sce_obj_rebase(o, n, o->symtab);
		n->rela = sce_obj_rebase(o, n, o->rela);
		n->jmprel = sce_obj_rebase(o, n, o->jmprel);
		n->module.name = sce_obj_rebase(o, n, o->module.name);
		for (i = 0; i < o->nneeded; i++)
			n->needed[i].name = sce_obj_rebase(o, n, o->needed[i].name);
		for (i = 0; i < o->nneeded_files; i++)
			n->needed_files[i] = sce_obj_rebase(o, n, o->needed_files[i]);
		for (i = 0; i < o->nexports; i++)
			n->exports[i].name = sce_obj_rebase(o, n, o->exports[i].name);
		for (i = 0; i < o->nimports; i++)
			n->imports[i].name = sce_obj_rebase(o, n, o->imports[i].name);
		TAILQ_INSERT_TAIL(&sa->objs, n, link);
	}
	TAILQ_FOREACH(a, &old->mmap_attrs, link) {
		b = malloc(sizeof(*b), M_SCE_DYNLIB, M_WAITOK);
		*b = *a;
		TAILQ_INSERT_TAIL(&sa->mmap_attrs, b, link);
		/* ASSUMED, ADR-013: copied VM has its own flexible budget. */
		if (b->charged)
			sa->flex_charged += b->end - b->start;
	}
	KASSERT(sa->flex_charged == old->flex_charged,
	    ("Sony fork flexible ledger disagrees with records"));
	return (sa);
}

static void
sce_process_fork(void *arg __unused, struct proc *parent, struct proc *child,
    int flags)
{
	struct sce_proc *sp, *copy;
	struct sce_aspace *sa;
	struct vmspace *pvm;
	segsz_t ssize;

	if (sce_exec_sysvec == NULL || parent->p_sysent != sce_exec_sysvec)
		return;
	sp = sce_proc_get(parent);
	/* Initialize empty process state; assign its aspace exactly once before
	 * publication, after taking identity before the aspace snapshot. */
	copy = sce_proc_alloc(NULL);
	sa = sp->aspace;
	sx_slock(&sp->lock);
	copy->authinfo = sp->authinfo;
	copy->ptype = sp->ptype;
	copy->budget = sp->budget;
	copy->budget_set = sp->budget_set;
	sce_budget_hold(copy->budget);
	copy->proc_type_flags = sp->proc_type_flags;
	copy->title = sp->title;
	/* Native-oracle descendants stay selected without XI bootstrap. */
	copy->xi.selected = sp->xi.selected;
	memcpy(copy->sandbox_word, sp->sandbox_word, sizeof(copy->sandbox_word));
	memcpy(copy->sandbox_path, sp->sandbox_path, sizeof(copy->sandbox_path));
	memcpy(copy->appinfo, sp->appinfo, sizeof(copy->appinfo));
	sx_sunlock(&sp->lock);
	if ((flags & RFMEM) != 0) {
		sce_aspace_hold(sa);
		copy->aspace = sa;
	} else {
		sx_slock(&sa->lock);
		copy->aspace = sce_aspace_copy(sa);
		sx_sunlock(&sa->lock);
		/* vmspace_fork counts only GROWS_DOWN entries. Our fixed stack
		 * has no such flag; inherit its existing accounting explicitly.
		 * vm_map_growstack changes vm_ssize under the map lock; read it
		 * under that lock. The child's vmspace is not used by anyone
		 * yet (the child is still PRS_NEW). */
		pvm = parent->p_vmspace;
		vm_map_lock_read(&pvm->vm_map);
		ssize = pvm->vm_ssize;
		vm_map_unlock_read(&pvm->vm_map);
		child->p_vmspace->vm_ssize = ssize;
	}
	/* Handle tables, event knlist and P2P seed were initialized empty. */
	sce_dmem_attach(copy);
	/* p_emuldata lies outside fork1's zero and copy ranges of struct proc,
	 * so the child's field still holds what the proc_zone item last held.
	 * Exit hooks detach and clear it (sce_proc_free, other ABIs alike) and
	 * no other process_fork handler acts on a parent with this sysvec, so
	 * that value is never owned state: set it here unconditionally, under
	 * the child's lock, before the child leaves PRS_NEW. */
	PROC_LOCK(child);
	child->p_emuldata = copy;
	PROC_UNLOCK(child);
	sce_thread_fork(curthread, FIRST_THREAD_IN_PROC(child));
#if defined(SCE_HOST_AMD64) || defined(SCE_HOST_ARM64)
	if (!sce_xi_shared_fork(curthread, child, copy))
		sce_xi_lifecycle_fork(curthread, child, copy);
#endif
}

int
sce_fork_load(void)
{

	sce_fork_tag = EVENTHANDLER_REGISTER(process_fork, sce_process_fork,
	    NULL, EVENTHANDLER_PRI_ANY);
#if defined(SCE_HOST_AMD64) || defined(SCE_HOST_ARM64)
	if (sce_fork_tag == NULL)
		return (ENOMEM);
	sce_xi_exit_tag = EVENTHANDLER_REGISTER(process_exit, sce_xi_process_exit,
	    NULL, EVENTHANDLER_PRI_ANY);
	if (sce_xi_exit_tag == NULL) {
		EVENTHANDLER_DEREGISTER(process_fork, sce_fork_tag);
		return (ENOMEM);
	}
#endif
	return (sce_fork_tag == NULL ? ENOMEM : 0);
}

void
sce_fork_unload(void)
{

	EVENTHANDLER_DEREGISTER(process_fork, sce_fork_tag);
#if defined(SCE_HOST_AMD64) || defined(SCE_HOST_ARM64)
	EVENTHANDLER_DEREGISTER(process_exit, sce_xi_exit_tag);
#endif
}

/* Called with sa locked, before any child or VM is allocated. The provisional
 * EBUSY names ADR-013's unknown copying-fork memory accounting case. */
static bool
sce_fork_memory_busy(struct sce_aspace *sa)
{
	struct sce_mmap_attr *a;
	int i;

	for (i = 0; i < SCE_DMEM_UNITS; i++)
		if (!TAILQ_EMPTY(&sa->dmem[i].allocations))
			return (true);
	TAILQ_FOREACH(a, &sa->mmap_attrs, link)
		if (a->kind == SCE_MMAP_POOL || a->kind == SCE_MMAP_DIRECT)
			return (true);
	return (false);
}

static int
sce_fork(struct thread *td, int flags)
{
	struct fork_req fr = { 0 };
	struct sce_aspace *sa;
	int error, pid;

	sa = sce_proc_get(td->td_proc)->aspace;
	if ((flags & RFMEM) == 0) {
		error = sx_xlock_sig(&sa->lock);
		if (error != 0)
			return (error);
		if (sce_fork_memory_busy(sa)) {
			sx_xunlock(&sa->lock);
			sce_unsupported(td, "fork", "copy with live dmem or pool reservation");
			return (EBUSY);
		}
		error = sce_gpu_revoke(sa, 0, UINT64_MAX);
		if (error != 0) { sx_xunlock(&sa->lock); return (error); }
		/* Revoke can drop the lock and admit new dmem/pool state. */
		if (sce_fork_memory_busy(sa)) {
			sx_xunlock(&sa->lock);
			sce_unsupported(td, "fork", "copy with live dmem or pool reservation");
			return (EBUSY);
		}
		sa->fork_copies++;
		sx_xunlock(&sa->lock);
	}
	fr.fr_flags = flags;
	fr.fr_pidp = &pid;
	error = fork1(td, &fr);
	if ((flags & RFMEM) == 0) {
		/* Cleanup cannot fail or leave mutators asleep after an error. */
		sx_xlock(&sa->lock);
		if (--sa->fork_copies == 0)
			wakeup(sa);
		sx_xunlock(&sa->lock);
	}
	if (error == 0) {
		td->td_retval[0] = pid;
		td->td_retval[1] = 0;
	}
	return (error);
}

int
sys_orbis_fork(struct thread *td, struct orbis_fork_args *uap __unused)
{

	return (sce_fork(td, RFPROC | RFFDG));
}

#if defined(SCE_HOST_AMD64) || defined(SCE_HOST_ARM64)
/* The lifecycle adapter has already consumed native authority. Keep the
 * original Sony dmem/pool/GPU gate and process_fork metadata ownership. */
int
sce_xi_fork_shared(struct thread *td, int flags)
{
	return (sce_fork(td, flags));
}

int
sce_xi_fork_copy(struct thread *td, int flags)
{

	if (flags != (RFPROC | RFFDG) && flags != (RFPROC | RFCFDG))
		return (EINVAL);
	return (sce_fork(td, flags));
}
#endif

int
sys_orbis_vfork(struct thread *td, struct orbis_vfork_args *uap __unused)
{

	return (sce_fork(td, RFPROC | RFFDG | RFPPWAIT | RFMEM));
}

int
sys_orbis_rfork(struct thread *td, struct orbis_rfork_args *uap)
{
	int flags = uap->flags;

	/* Only ordinary process creation with these established flag bits.
	 * RFFDG and RFCFDG are mutually exclusive, as in native fork1. */
	if ((flags & RFPROC) == 0 ||
	    (flags & (RFMEM | RFCFDG | RFFDG)) == 0 ||
	    (flags & ~(RFPROC | RFMEM | RFCFDG | RFFDG)) != 0 ||
	    (flags & (RFCFDG | RFFDG)) == (RFCFDG | RFFDG)) {
		sce_unsupported(td, "rfork", "unsupported flags %#x", flags);
		return (EINVAL);
	}
	return (sce_fork(td, flags));
}
