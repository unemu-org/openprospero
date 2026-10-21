/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis 538-546. See docs/research/m3-evf.md for evidence vs provisional
 * policy. Only create/delete and private-name open ESRCH were measured.
 * One jail-tree mutex protects registry, credits and waiter transitions.
 * No allocation, user access or final destructor runs under that mutex.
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
#include <compat/sce/sce_evf.h>
#include <compat/orbis/orbis_proto.h>

static MALLOC_DEFINE(M_EVF, "sce_evf", "Sony event flags");
#define EVF_OWNER_MAX 1024
#define EVF_DOMAIN_MAX 8192
#define EVF_WAITERS_MAX 1024
/* Attr bits read in 11.00 Sony callers (m3-evf.md): 1/2 queue, 0x10/0x20
 * waiters; 0x100 is set on every flag whose name another module opens, so
 * it is inferred (not measured) to mean a shared, openable flag. */
#define EVF_ATTR_SHARED 0x100U
#define EVF_ATTR_MASK (EVF_ATTR_SHARED | 0x33U)

struct evf_object;
TAILQ_HEAD(evf_objects, evf_object);
struct evf_domain {
	struct mtx lock;
	struct cv changed;
	u_int refs, count;
	uint32_t next_id;
	struct evf_objects objects, garbage;
};
struct sce_evf_owner {
	struct evf_domain *domain;
	u_int refs, count;
	bool dead;
};
struct evf_waiter {
	TAILQ_ENTRY(evf_waiter) link;
	uint64_t bits, result;
	uint32_t mode;
	int priority, error;
	bool done;
};
struct evf_object {
	TAILQ_ENTRY(evf_object) link;
	struct sce_evf_owner *owner;
	u_int refs, nwaiters;
	uint32_t id, attr;
	uint64_t bits;
	bool live;
	char name[256];
	TAILQ_HEAD(, evf_waiter) waiters;
};
static int evf_slot;

static void
evf_domain_drop(void *arg)
{
	struct evf_domain *d = arg;
	if (!refcount_release(&d->refs))
		return;
	KASSERT(d->count == 0 && TAILQ_EMPTY(&d->objects) &&
	    TAILQ_EMPTY(&d->garbage), ("EVF domain leak"));
	cv_destroy(&d->changed);
	mtx_destroy(&d->lock);
	free(d, M_EVF);
}

static struct prison *
evf_root(struct prison *pr)
{
	while (pr != &prison0 && pr->pr_parent != &prison0)
		pr = pr->pr_parent;
	return (pr);
}

static struct evf_domain *
evf_domain(struct thread *td)
{
	struct prison *pr = evf_root(td->td_ucred->cr_prison);
	struct evf_domain *d, *fresh;
	void **rsv;

	fresh = malloc(sizeof(*fresh), M_EVF, M_WAITOK | M_ZERO);
	mtx_init(&fresh->lock, "sce_evf", NULL, MTX_DEF);
	cv_init(&fresh->changed, "sceevf");
	refcount_init(&fresh->refs, 1); /* OSD */
	fresh->next_id = 1;
	TAILQ_INIT(&fresh->objects);
	TAILQ_INIT(&fresh->garbage);
	rsv = osd_reserve(evf_slot);
	mtx_lock(&pr->pr_mtx);
	d = osd_jail_get(pr, evf_slot);
	if (d == NULL) {
		d = fresh;
		fresh = NULL;
		(void)osd_jail_set_reserved(pr, evf_slot, rsv, d);
		rsv = NULL;
	}
	refcount_acquire(&d->refs);
	mtx_unlock(&pr->pr_mtx);
	if (rsv != NULL)
		osd_free_reserved(rsv);
	if (fresh != NULL)
		evf_domain_drop(fresh);
	return (d);
}

static void
evf_owner_drop(struct sce_evf_owner *o)
{
	if (refcount_release(&o->refs)) {
		evf_domain_drop(o->domain);
		free(o, M_EVF);
	}
}

static struct sce_evf_owner *
evf_owner(struct thread *td)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_evf_owner *o, *fresh;

	sx_slock(&sp->lock);
	o = sp->evf;
	if (o != NULL)
		refcount_acquire(&o->refs);
	sx_sunlock(&sp->lock);
	if (o != NULL)
		return (o);
	fresh = malloc(sizeof(*fresh), M_EVF, M_WAITOK | M_ZERO);
	fresh->domain = evf_domain(td);
	refcount_init(&fresh->refs, 1); /* sce_proc */
	sx_xlock(&sp->lock);
	o = sp->evf;
	if (o == NULL) {
		o = sp->evf = fresh;
		fresh = NULL;
	}
	refcount_acquire(&o->refs); /* syscall */
	sx_xunlock(&sp->lock);
	if (fresh != NULL)
		evf_owner_drop(fresh);
	return (o);
}

static void
evf_drop(struct evf_object *v)
{
	if (--v->refs == 0)
		TAILQ_INSERT_TAIL(&v->owner->domain->garbage, v, link);
}

static void
evf_gc(struct evf_domain *d)
{
	struct evf_objects garbage;
	struct evf_object *v;
	struct sce_evf_owner *o;

	TAILQ_INIT(&garbage);
	mtx_lock(&d->lock);
	TAILQ_CONCAT(&garbage, &d->garbage, link);
	mtx_unlock(&d->lock);
	while ((v = TAILQ_FIRST(&garbage)) != NULL) {
		TAILQ_REMOVE(&garbage, v, link);
		o = v->owner;
		free(v, M_EVF);
		mtx_lock(&d->lock);
		o->count--;
		d->count--;
		mtx_unlock(&d->lock);
		evf_owner_drop(o);
	}
}

static struct evf_object *
evf_find(struct sce_evf_owner *o, uint32_t id)
{
	struct evf_object *v;
	TAILQ_FOREACH(v, &o->domain->objects, link)
		if (v->id == id && v->owner == o && !o->dead)
			return (v);
	return (NULL);
}

/* Completed results are immutable, even if cancel/delete wins the next lock. */
static void
evf_abort(struct evf_object *v, int error)
{
	struct evf_waiter *w;
	TAILQ_FOREACH(w, &v->waiters, link) {
		if (!w->done) {
			w->done = true;
			w->error = error;
		}
	}
	cv_broadcast(&v->owner->domain->changed);
}

static void
evf_remove(struct evf_object *v)
{
	v->live = false;
	TAILQ_REMOVE(&v->owner->domain->objects, v, link);
	evf_abort(v, EIDRM); /* provisional; console delete-waiter test did not run */
	evf_drop(v);
}

void
sce_evf_detach(struct sce_evf_owner *o)
{
	struct evf_object *v, *next;
	struct evf_domain *d;
	if (o == NULL)
		return;
	d = o->domain;
	mtx_lock(&d->lock);
	o->dead = true;
	TAILQ_FOREACH_SAFE(v, &d->objects, link, next)
		if (v->owner == o)
			evf_remove(v);
	mtx_unlock(&d->lock);
	evf_gc(d);
	evf_owner_drop(o);
}

static int
evf_attach(void *obj, void *data)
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
	if (sp->evf != NULL && evf_root(obj) !=
	    evf_root(td->td_ucred->cr_prison))
		error = EBUSY;
	sx_sunlock(&sp->lock);
	sce_proc_release(sp);
	return (error);
}

static void
evf_init(void *arg __unused)
{
	osd_method_t methods[PR_MAXMETHOD] = {
		[PR_METHOD_ATTACH] = evf_attach
	};
	evf_slot = osd_jail_register(evf_domain_drop, methods);
}
SYSINIT(sce_evf, SI_SUB_EXEC, SI_ORDER_FIRST, evf_init, NULL);
static void
evf_uninit(void *arg __unused)
{
	osd_jail_deregister(evf_slot);
}
SYSUNINIT(sce_evf, SI_SUB_EXEC, SI_ORDER_FIRST, evf_uninit, NULL);

int
sys_orbis_evf_create(struct thread *td, struct orbis_evf_create_args *uap)
{
	struct sce_evf_owner *o;
	struct evf_domain *d;
	struct evf_object *v;
	char name[256];
	int error;

	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (ENOSYS);
	/* 0 defaults to FIFO/single. Other policies are provisional. 0x100 is
	 * stored only: publication by name is not implemented (open is ESRCH). */
	if ((uap->attr & ~EVF_ATTR_MASK) != 0 || (uap->attr & 3) == 3 ||
	    (uap->attr & 0x30) == 0x30)
		return (EINVAL);
	error = copyinstr(uap->name, name, sizeof(name), NULL);
	if (error != 0)
		return (error);
	o = evf_owner(td);
	d = o->domain;
	/* Credit before allocation bounds concurrent creators as well as live IDs. */
	mtx_lock(&d->lock);
	error = o->dead ? ESRCH : (o->count >= EVF_OWNER_MAX ||
	    d->count >= EVF_DOMAIN_MAX || d->next_id > INT_MAX) ? ENOSPC : 0;
	if (error == 0) {
		o->count++;
		d->count++;
	}
	mtx_unlock(&d->lock);
	if (error != 0) {
		evf_owner_drop(o);
		return (error);
	}
	v = malloc(sizeof(*v), M_EVF, M_WAITOK | M_ZERO);
	v->owner = o;
	v->attr = uap->attr;
	v->bits = uap->bits;
	strcpy(v->name, name);
	TAILQ_INIT(&v->waiters);
	mtx_lock(&d->lock);
	/* Another creator can exhaust the ID space while allocation sleeps. */
	if (o->dead || d->next_id > INT_MAX) {
		o->count--;
		d->count--;
		error = o->dead ? ESRCH : ENOSPC;
	} else {
		v->id = d->next_id++;
		v->refs = 1; /* registry; transfer syscall owner ref to object */
		v->live = true;
		TAILQ_INSERT_TAIL(&d->objects, v, link);
		td->td_retval[0] = v->id;
	}
	mtx_unlock(&d->lock);
	if (error != 0) {
		free(v, M_EVF);
		evf_owner_drop(o);
	}
	return (error);
}

int
sys_orbis_evf_open(struct thread *td, struct orbis_evf_open_args *uap)
{
	char name[256];
	int error;
	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (ENOSYS);
	error = copyinstr(uap->name, name, sizeof(name), NULL);
	/* 0x100 marks the flags Sony opens by name, but the open handle model
	 * (ownership, close/delete, duplicates) is unmeasured. See m3-evf.md. */
	return (error != 0 ? error : ESRCH);
}

/* Set evaluates and consumes in queue order under the mutex, so scheduling
 * cannot change the winner. Priority is a provisional enqueue-time snapshot. */
static bool
evf_satisfy(struct evf_object *v, struct evf_waiter *w)
{
	uint64_t matched = v->bits & w->bits;
	if ((w->mode & 3) == 1 ? matched != w->bits : matched == 0)
		return (false);
	w->result = v->bits;
	w->done = true;
	if (w->mode & 0x10)
		v->bits = 0;
	else if (w->mode & 0x20)
		v->bits &= ~w->bits;
	return (true);
}

static int
evf_operation(struct thread *td, uint32_t id, int op, uint64_t bits,
    int *count)
{
	struct sce_evf_owner *o;
	struct evf_domain *d;
	struct evf_object *v;
	struct evf_waiter *w;
	int error = 0;

	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (ENOSYS);
	o = evf_owner(td);
	d = o->domain;
	mtx_lock(&d->lock);
	v = evf_find(o, id);
	if (v == NULL)
		error = ESRCH;
	else if (op == 539 || op == 541)
		evf_remove(v); /* private object's last handle */
	else if (op == 545)
		v->bits &= bits; /* clear takes a KEEP mask */
	else if (op == 546) {
		*count = 0;
		TAILQ_FOREACH(w, &v->waiters, link)
			if (!w->done)
				(*count)++;
		v->bits = bits;
		evf_abort(v, ECANCELED);
	} else {
		v->bits |= bits;
		TAILQ_FOREACH(w, &v->waiters, link)
			if (!w->done)
				(void)evf_satisfy(v, w);
		cv_broadcast(&d->changed);
	}
	mtx_unlock(&d->lock);
	evf_gc(d);
	evf_owner_drop(o);
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}

int
sys_orbis_evf_delete(struct thread *td, struct orbis_evf_delete_args *uap)
{
	return (evf_operation(td, uap->id, 539, 0, NULL));
}
int
sys_orbis_evf_close(struct thread *td, struct orbis_evf_close_args *uap)
{
	return (evf_operation(td, uap->id, 541, 0, NULL));
}
int
sys_orbis_evf_set(struct thread *td, struct orbis_evf_set_args *uap)
{
	return (evf_operation(td, uap->id, 544, uap->bits, NULL));
}
int
sys_orbis_evf_clear(struct thread *td, struct orbis_evf_clear_args *uap)
{
	return (evf_operation(td, uap->id, 545, uap->bits, NULL));
}
int
sys_orbis_evf_cancel(struct thread *td, struct orbis_evf_cancel_args *uap)
{
	int count, error;
	error = evf_operation(td, uap->id, 546, uap->bits, &count);
	if (error == 0 && uap->count != NULL)
		error = copyout(&count, uap->count, sizeof(count));
	return (error);
}

static int
evf_wait(struct thread *td, uint32_t id, uint64_t bits, uint32_t mode,
    uint64_t *result, uint32_t *timeout, bool poll)
{
	struct sce_evf_owner *o;
	struct evf_domain *d;
	struct evf_object *v;
	struct evf_waiter w = { .bits = bits, .mode = mode }, *next;
	sbintime_t deadline = 0, left;
	uint32_t us;
	int error, copy_error;

	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (ENOSYS);
	if (bits == 0 || ((mode & 3) != 1 && (mode & 3) != 2) ||
	    (mode & ~0x33U) != 0 || (mode & 0x30) == 0x30)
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
	o = evf_owner(td);
	d = o->domain;
	mtx_lock(&d->lock);
	v = evf_find(o, id);
	if (v == NULL) {
		error = ESRCH;
		goto unlock;
	}
	if (v->nwaiters >= EVF_WAITERS_MAX) {
		error = ENOSPC;
		goto unlock;
	}
	if (!(v->attr & 0x20)) {
		TAILQ_FOREACH(next, &v->waiters, link)
			if (!next->done) {
				error = EPERM;
				goto unlock;
			}
	}
	/* Immediate success includes consuming bits before a zero timeout. */
	if (evf_satisfy(v, &w)) {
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
	v->refs++; /* sleeper: registry may disappear while CV drops the lock */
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
	evf_drop(v);
unlock:
	mtx_unlock(&d->lock);
	/* Timeout is updated on success and every terminal wait outcome, including
	 * EINTR: libkernel retries with this remaining budget, not a fresh one. */
	if (timeout != NULL) {
		left = deadline - sbinuptime();
		us = error == ETIMEDOUT || left <= 0 ? 0 : sbttous(left);
		copy_error = copyout(&us, timeout, sizeof(us));
		if (copy_error != 0)
			error = copy_error;
	}
	if (error == 0 && result != NULL)
		error = copyout(&w.result, result, sizeof(w.result));
	evf_gc(d);
	evf_owner_drop(o);
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}
int
sys_orbis_evf_wait(struct thread *td, struct orbis_evf_wait_args *uap)
{
	return (evf_wait(td, uap->id, uap->bits, uap->mode,
	    uap->result, uap->timeout, false));
}
int
sys_orbis_evf_trywait(struct thread *td, struct orbis_evf_trywait_args *uap)
{
	return (evf_wait(td, uap->id, uap->bits, uap->mode,
	    uap->result, NULL, true));
}
