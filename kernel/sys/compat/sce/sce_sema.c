/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis semaphores 549-556. See docs/research/t2-sema.md for evidence vs
 * provisional policy. Measured: create attr 1 (2/3), private-name open ESRCH,
 * delete. READ: raw register layouts, the attr census and attr 0x100 on every
 * semaphore another module opens by name.
 *
 * An object is reached through per-image handles. Create returns the first
 * handle; open of a published (attr 0x100) name adds one. One jail-tree
 * mutex protects the registry, credits, counts and waiter transitions. No
 * allocation, user access or final destructor runs under that mutex.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/condvar.h>
#include <sys/jail.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/osd.h>
#include <sys/proc.h>
#include <sys/refcount.h>
#include <sys/sx.h>
#include <sys/ucred.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_sema.h>
#include <compat/orbis/orbis_proto.h>

static MALLOC_DEFINE(M_SEMA, "sce_sema", "Sony semaphores");
#define SEMA_OWNER_MAX 1024	/* handles per image */
#define SEMA_DOMAIN_MAX 8192	/* handles + objects per jail tree */
#define SEMA_WAITERS_MAX 1024
/* Attr bits read at 11.00 sceKernelCreateSema call sites (t2-sema.md):
 * 0, 1, 2, 0x100, 0x101, 0x102. Low bits select the queue (1 FIFO,
 * 2 priority); 0x100 is set on every semaphore opened by name elsewhere. */
#define SEMA_ATTR_SHARED 0x100U
#define SEMA_ATTR_MASK (SEMA_ATTR_SHARED | 0x3U)
/* Waiters of a deleted semaphore: ASSUMED, not measured. */
#define SEMA_DELETED EACCES

struct sema_object;
struct sema_handle;
TAILQ_HEAD(sema_objects, sema_object);
TAILQ_HEAD(sema_handles, sema_handle);
struct sema_domain {
	struct mtx lock;
	struct cv changed;
	u_int refs, count;
	uint32_t next_id;
	struct sema_objects objects, dead_objects;
	struct sema_handles handles, dead_handles;
};
struct sce_sema_owner {
	struct sema_domain *domain;
	u_int refs, count;
	bool dead;
};
struct sema_waiter {
	TAILQ_ENTRY(sema_waiter) link;
	int need, priority, error;
	bool done;
};
struct sema_object {
	TAILQ_ENTRY(sema_object) link;
	struct sema_domain *domain;
	u_int refs, handles, nwaiters;
	uint32_t attr;
	int count, init, max;
	bool live;
	char name[256];
	TAILQ_HEAD(, sema_waiter) waiters;
};
struct sema_handle {
	TAILQ_ENTRY(sema_handle) link;
	struct sce_sema_owner *owner;
	struct sema_object *object;
	uint32_t id;
};
static int sema_slot;

static void
sema_domain_drop(void *arg)
{
	struct sema_domain *d = arg;
	if (!refcount_release(&d->refs))
		return;
	KASSERT(d->count == 0 && TAILQ_EMPTY(&d->objects) &&
	    TAILQ_EMPTY(&d->handles) && TAILQ_EMPTY(&d->dead_objects) &&
	    TAILQ_EMPTY(&d->dead_handles), ("sema domain leak"));
	cv_destroy(&d->changed);
	mtx_destroy(&d->lock);
	free(d, M_SEMA);
}

static struct prison *
sema_root(struct prison *pr)
{
	while (pr != &prison0 && pr->pr_parent != &prison0)
		pr = pr->pr_parent;
	return (pr);
}

static struct sema_domain *
sema_domain(struct thread *td)
{
	struct prison *pr = sema_root(td->td_ucred->cr_prison);
	struct sema_domain *d, *fresh;
	void **rsv;

	fresh = malloc(sizeof(*fresh), M_SEMA, M_WAITOK | M_ZERO);
	mtx_init(&fresh->lock, "sce_sema", NULL, MTX_DEF);
	cv_init(&fresh->changed, "scesem");
	refcount_init(&fresh->refs, 1); /* OSD */
	fresh->next_id = 1;
	TAILQ_INIT(&fresh->objects);
	TAILQ_INIT(&fresh->dead_objects);
	TAILQ_INIT(&fresh->handles);
	TAILQ_INIT(&fresh->dead_handles);
	rsv = osd_reserve(sema_slot);
	mtx_lock(&pr->pr_mtx);
	d = osd_jail_get(pr, sema_slot);
	if (d == NULL) {
		d = fresh;
		fresh = NULL;
		(void)osd_jail_set_reserved(pr, sema_slot, rsv, d);
		rsv = NULL;
	}
	refcount_acquire(&d->refs);
	mtx_unlock(&pr->pr_mtx);
	if (rsv != NULL)
		osd_free_reserved(rsv);
	if (fresh != NULL)
		sema_domain_drop(fresh);
	return (d);
}

static void
sema_owner_drop(struct sce_sema_owner *o)
{
	if (refcount_release(&o->refs)) {
		sema_domain_drop(o->domain);
		free(o, M_SEMA);
	}
}

static struct sce_sema_owner *
sema_owner(struct thread *td)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_sema_owner *o, *fresh;

	sx_slock(&sp->lock);
	o = sp->sema;
	if (o != NULL)
		refcount_acquire(&o->refs);
	sx_sunlock(&sp->lock);
	if (o != NULL)
		return (o);
	fresh = malloc(sizeof(*fresh), M_SEMA, M_WAITOK | M_ZERO);
	fresh->domain = sema_domain(td);
	refcount_init(&fresh->refs, 1); /* sce_proc */
	sx_xlock(&sp->lock);
	o = sp->sema;
	if (o == NULL) {
		o = sp->sema = fresh;
		fresh = NULL;
	}
	refcount_acquire(&o->refs); /* syscall */
	sx_xunlock(&sp->lock);
	if (fresh != NULL)
		sema_owner_drop(fresh);
	return (o);
}

static void
sema_object_drop(struct sema_object *v)
{
	if (--v->refs == 0)
		TAILQ_INSERT_TAIL(&v->domain->dead_objects, v, link);
}

/* Final frees run outside the mutex; credits return only after the free. */
static void
sema_gc(struct sema_domain *d)
{
	struct sema_objects objects;
	struct sema_handles handles;
	struct sema_object *v;
	struct sema_handle *h;
	struct sce_sema_owner *o;

	TAILQ_INIT(&objects);
	TAILQ_INIT(&handles);
	mtx_lock(&d->lock);
	TAILQ_CONCAT(&objects, &d->dead_objects, link);
	TAILQ_CONCAT(&handles, &d->dead_handles, link);
	mtx_unlock(&d->lock);
	while ((h = TAILQ_FIRST(&handles)) != NULL) {
		TAILQ_REMOVE(&handles, h, link);
		o = h->owner;
		free(h, M_SEMA);
		mtx_lock(&d->lock);
		o->count--;
		d->count--;
		mtx_unlock(&d->lock);
		sema_owner_drop(o);
	}
	while ((v = TAILQ_FIRST(&objects)) != NULL) {
		TAILQ_REMOVE(&objects, v, link);
		free(v, M_SEMA);
		mtx_lock(&d->lock);
		d->count--;
		mtx_unlock(&d->lock);
		sema_domain_drop(d); /* object's; the caller still pins d */
	}
}

static struct sema_handle *
sema_find(struct sce_sema_owner *o, uint32_t id)
{
	struct sema_handle *h;
	if (o->dead)
		return (NULL);
	TAILQ_FOREACH(h, &o->domain->handles, link)
		if (h->id == id && h->owner == o)
			return (h);
	return (NULL);
}

static bool
sema_pending(struct sema_object *v)
{
	struct sema_waiter *w;
	TAILQ_FOREACH(w, &v->waiters, link)
		if (!w->done)
			return (true);
	return (false);
}

/* Grant in queue order; the first unsatisfiable waiter blocks the rest
 * (provisional). Completed grants are immutable. */
static void
sema_grant(struct sema_object *v)
{
	struct sema_waiter *w;
	bool woke = false;
	TAILQ_FOREACH(w, &v->waiters, link) {
		if (w->done)
			continue;
		if (w->need > v->count)
			break;
		v->count -= w->need;
		w->done = true;
		w->error = 0;
		woke = true;
	}
	if (woke)
		cv_broadcast(&v->domain->changed);
}

static int
sema_abort(struct sema_object *v, int error)
{
	struct sema_waiter *w;
	int n = 0;
	TAILQ_FOREACH(w, &v->waiters, link) {
		if (!w->done) {
			w->done = true;
			w->error = error;
			n++;
		}
	}
	if (n != 0)
		cv_broadcast(&v->domain->changed);
	return (n);
}

/* Unpublish the name and fail pending waiters; other handles become stale. */
static void
sema_kill(struct sema_object *v)
{
	if (!v->live)
		return;
	v->live = false;
	TAILQ_REMOVE(&v->domain->objects, v, link);
	(void)sema_abort(v, SEMA_DELETED);
}

static void
sema_remove_handle(struct sema_handle *h)
{
	struct sema_object *v = h->object;
	struct sema_domain *d = v->domain;
	TAILQ_REMOVE(&d->handles, h, link);
	if (--v->handles == 0)
		sema_kill(v); /* the last handle ends the object (provisional) */
	sema_object_drop(v);
	TAILQ_INSERT_TAIL(&d->dead_handles, h, link);
}

void
sce_sema_detach(struct sce_sema_owner *o)
{
	struct sema_handle *h, *next;
	struct sema_domain *d;
	if (o == NULL)
		return;
	d = o->domain;
	mtx_lock(&d->lock);
	o->dead = true;
	TAILQ_FOREACH_SAFE(h, &d->handles, link, next)
		if (h->owner == o)
			sema_remove_handle(h);
	mtx_unlock(&d->lock);
	sema_gc(d);
	sema_owner_drop(o);
}

static int
sema_attach(void *obj, void *data)
{
	struct thread *td = data;
	struct sce_proc *sp;
	int error = 0;
	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (0);
	PROC_LOCK(td->td_proc);
	sp = sce_proc_hold(td->td_proc);
	PROC_UNLOCK(td->td_proc);
	if (sp == NULL)
		return (0);
	sx_slock(&sp->lock);
	if (sp->sema != NULL && sema_root(obj) !=
	    sema_root(td->td_ucred->cr_prison))
		error = EBUSY;
	sx_sunlock(&sp->lock);
	sce_proc_release(sp);
	return (error);
}

static void
sema_init(void *arg __unused)
{
	osd_method_t methods[PR_MAXMETHOD] = {
		[PR_METHOD_ATTACH] = sema_attach
	};
	sema_slot = osd_jail_register(sema_domain_drop, methods);
}
SYSINIT(sce_sema, SI_SUB_EXEC, SI_ORDER_FIRST, sema_init, NULL);
static void
sema_uninit(void *arg __unused)
{
	osd_jail_deregister(sema_slot);
}
SYSUNINIT(sce_sema, SI_SUB_EXEC, SI_ORDER_FIRST, sema_uninit, NULL);

/* Reserve credits before M_WAITOK allocation: one handle, plus the object. */
static int
sema_reserve(struct sce_sema_owner *o, u_int n)
{
	struct sema_domain *d = o->domain;
	int error;
	mtx_lock(&d->lock);
	error = o->dead ? ESRCH : (o->count >= SEMA_OWNER_MAX ||
	    d->count + n > SEMA_DOMAIN_MAX || d->next_id > INT_MAX) ?
	    ENOSPC : 0;
	if (error == 0) {
		o->count++;
		d->count += n;
	}
	mtx_unlock(&d->lock);
	return (error);
}

/* Publish h (owner reference transferred from the syscall) for object v. */
static void
sema_publish(struct thread *td, struct sema_handle *h, struct sce_sema_owner *o,
    struct sema_object *v)
{
	h->owner = o;
	h->object = v;
	h->id = o->domain->next_id++;
	v->handles++;
	v->refs++;
	TAILQ_INSERT_TAIL(&o->domain->handles, h, link);
	td->td_retval[0] = h->id;
}

int
sys_orbis_osem_create(struct thread *td, struct orbis_osem_create_args *uap)
{
	struct sce_sema_owner *o;
	struct sema_domain *d;
	struct sema_object *v;
	struct sema_handle *h;
	char name[256];
	int error;

	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (ENOSYS);
	if ((uap->attr & ~SEMA_ATTR_MASK) != 0 || (uap->attr & 3) == 3 ||
	    uap->init < 0 || uap->max <= 0 || uap->init > uap->max)
		return (EINVAL);
	if (uap->name == NULL)
		return (EINVAL);
	error = copyinstr(uap->name, name, sizeof(name), NULL);
	if (error != 0)
		return (error);
	o = sema_owner(td);
	d = o->domain;
	error = sema_reserve(o, 2);
	if (error != 0) {
		sema_owner_drop(o);
		return (error);
	}
	v = malloc(sizeof(*v), M_SEMA, M_WAITOK | M_ZERO);
	h = malloc(sizeof(*h), M_SEMA, M_WAITOK | M_ZERO);
	v->domain = d;
	v->attr = uap->attr;
	v->count = v->init = uap->init;
	v->max = uap->max;
	strcpy(v->name, name);
	TAILQ_INIT(&v->waiters);
	refcount_acquire(&d->refs); /* object */
	mtx_lock(&d->lock);
	/* Another creator can exhaust the ID space while allocation sleeps. */
	if (o->dead || d->next_id > INT_MAX) {
		o->count--;
		d->count -= 2;
		error = o->dead ? ESRCH : ENOSPC;
	} else {
		v->live = true;
		TAILQ_INSERT_TAIL(&d->objects, v, link);
		sema_publish(td, h, o, v);
	}
	mtx_unlock(&d->lock);
	if (error != 0) {
		free(h, M_SEMA);
		free(v, M_SEMA);
		sema_domain_drop(d);
		sema_owner_drop(o);
	}
	return (error);
}

/* Only attr 0x100 objects are found; the oldest live one wins on duplicate
 * names (provisional). Each open returns a new handle of the caller. */
int
sys_orbis_osem_open(struct thread *td, struct orbis_osem_open_args *uap)
{
	struct sce_sema_owner *o;
	struct sema_domain *d;
	struct sema_object *v;
	struct sema_handle *h;
	char name[256];
	int error;

	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (ENOSYS);
	if (uap->name == NULL)
		return (EINVAL);
	error = copyinstr(uap->name, name, sizeof(name), NULL);
	if (error != 0)
		return (error);
	o = sema_owner(td);
	d = o->domain;
	error = sema_reserve(o, 1);
	if (error != 0) {
		sema_owner_drop(o);
		return (error);
	}
	h = malloc(sizeof(*h), M_SEMA, M_WAITOK | M_ZERO);
	mtx_lock(&d->lock);
	TAILQ_FOREACH(v, &d->objects, link)
		if ((v->attr & SEMA_ATTR_SHARED) != 0 &&
		    strcmp(v->name, name) == 0)
			break;
	error = o->dead ? ESRCH : v == NULL ? ESRCH :
	    d->next_id > INT_MAX ? ENOSPC : 0;
	if (error == 0)
		sema_publish(td, h, o, v);
	else {
		o->count--;
		d->count--;
	}
	mtx_unlock(&d->lock);
	if (error != 0) {
		free(h, M_SEMA);
		sema_owner_drop(o);
	}
	return (error);
}

enum sema_op { SEMA_DELETE, SEMA_CLOSE, SEMA_POST, SEMA_CANCEL };

static int
sema_operation(struct thread *td, uint32_t id, enum sema_op op, int value,
    int *count)
{
	struct sce_sema_owner *o;
	struct sema_domain *d;
	struct sema_handle *h;
	struct sema_object *v;
	int error = 0;

	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (ENOSYS);
	if (op == SEMA_POST && value < 0)
		return (EINVAL);
	o = sema_owner(td);
	d = o->domain;
	mtx_lock(&d->lock);
	h = sema_find(o, id);
	v = h != NULL ? h->object : NULL;
	if (h == NULL)
		error = ESRCH;
	else if (op == SEMA_CLOSE)
		sema_remove_handle(h); /* also succeeds on a stale handle */
	else if (op == SEMA_DELETE) {
		/* The stale handle is released but reports the missing object. */
		error = v->live ? 0 : ESRCH;
		sema_kill(v);
		sema_remove_handle(h);
	} else if (!v->live)
		error = ESRCH;
	else if (op == SEMA_POST) {
		if (value > v->max - v->count)
			error = EINVAL; /* provisional; see t2-sema.md */
		else {
			v->count += value;
			sema_grant(v);
		}
	} else if (value < -1 || value > v->max)
		error = EINVAL;
	else {
		*count = sema_abort(v, ECANCELED);
		v->count = value == -1 ? v->init : value;
	}
	mtx_unlock(&d->lock);
	sema_gc(d);
	sema_owner_drop(o);
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}

int
sys_orbis_osem_delete(struct thread *td, struct orbis_osem_delete_args *uap)
{
	return (sema_operation(td, uap->id, SEMA_DELETE, 0, NULL));
}
int
sys_orbis_osem_close(struct thread *td, struct orbis_osem_close_args *uap)
{
	return (sema_operation(td, uap->id, SEMA_CLOSE, 0, NULL));
}
int
sys_orbis_osem_post(struct thread *td, struct orbis_osem_post_args *uap)
{
	return (sema_operation(td, uap->id, SEMA_POST, uap->count, NULL));
}
int
sys_orbis_osem_cancel(struct thread *td, struct orbis_osem_cancel_args *uap)
{
	int count, error;
	error = sema_operation(td, uap->id, SEMA_CANCEL, uap->count, &count);
	/* State is committed before the copy; a bad pointer does not undo it. */
	if (error == 0 && uap->waiters != NULL)
		error = copyout(&count, uap->waiters, sizeof(count));
	return (error);
}

static int
sema_wait(struct thread *td, uint32_t id, int need, uint32_t *timeout,
    bool poll)
{
	struct sce_sema_owner *o;
	struct sema_domain *d;
	struct sema_handle *h;
	struct sema_object *v;
	struct sema_waiter w = { .need = need }, *next;
	sbintime_t deadline = 0, left;
	uint32_t us;
	int error, copy_error;

	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (ENOSYS);
	if (need <= 0)
		return (EINVAL);
	if (timeout != NULL) {
		error = copyin(timeout, &us, sizeof(us));
		if (error != 0)
			return (error);
		deadline = sbinuptime() + ustosbt(us);
	}
	/* Access to td_priority is synchronized by the thread lock. */
	thread_lock(td);
	w.priority = td->td_priority;
	thread_unlock(td);
	o = sema_owner(td);
	d = o->domain;
	mtx_lock(&d->lock);
	h = sema_find(o, id);
	if (h == NULL || !h->object->live) {
		error = ESRCH;
		goto unlock;
	}
	v = h->object;
	if (need > v->max) {
		error = EINVAL;
		goto unlock;
	}
	/* Queued waiters keep their turn: no barging past them. */
	if (!sema_pending(v) && v->count >= need) {
		v->count -= need;
		error = 0;
		goto unlock;
	}
	if (poll) {
		error = EBUSY;
		goto unlock;
	}
	if (deadline != 0 && sbinuptime() >= deadline) {
		error = ETIMEDOUT;
		goto unlock;
	}
	if (v->nwaiters >= SEMA_WAITERS_MAX) {
		error = ENOSPC;
		goto unlock;
	}
	v->refs++; /* sleeper: handles may disappear while the CV drops the lock */
	v->nwaiters++;
	next = NULL;
	if ((v->attr & 3) == 2)
		TAILQ_FOREACH(next, &v->waiters, link)
			if (!next->done && next->priority > w.priority)
				break;
	if (next != NULL)
		TAILQ_INSERT_BEFORE(next, &w, link);
	else
		TAILQ_INSERT_TAIL(&v->waiters, &w, link);
	/* A priority insert can become the head while the count suffices. */
	sema_grant(v);
	while (!w.done) {
		if (deadline != 0) {
			if (sbinuptime() >= deadline) {
				error = ETIMEDOUT;
				break;
			}
			error = cv_timedwait_sig_sbt(&d->changed, &d->lock,
			    deadline, 0, C_ABSOLUTE);
		} else
			error = cv_wait_sig(&d->changed, &d->lock);
		if (w.done)
			break;
		if (error == EWOULDBLOCK)
			error = ETIMEDOUT;
		if (error == ERESTART)
			error = EINTR;
		if (error != 0)
			break;
	}
	if (w.done)
		error = w.error;
	TAILQ_REMOVE(&v->waiters, &w, link);
	v->nwaiters--;
	/* A departing head can unblock the waiters queued behind it. */
	if (!w.done && v->live)
		sema_grant(v);
	sema_object_drop(v);
unlock:
	mtx_unlock(&d->lock);
	/* Remaining time is written on every outcome after copyin, including
	 * EINTR: the libkernel wrapper retries with the same pointer. */
	if (timeout != NULL) {
		left = deadline - sbinuptime();
		us = error == ETIMEDOUT || left <= 0 ? 0 : sbttous(left);
		copy_error = copyout(&us, timeout, sizeof(us));
		if (copy_error != 0)
			error = copy_error;
	}
	sema_gc(d);
	sema_owner_drop(o);
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}
int
sys_orbis_osem_wait(struct thread *td, struct orbis_osem_wait_args *uap)
{
	return (sema_wait(td, uap->id, uap->need, uap->timeout, false));
}
int
sys_orbis_osem_trywait(struct thread *td, struct orbis_osem_trywait_args *uap)
{
	return (sema_wait(td, uap->id, uap->need, NULL, true));
}
