/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis 538-546. See docs/research/m3-evf.md for evidence vs provisional
 * policy and t2-evf-named.md for measured named-handle semantics.
 * The jail-tree mutex protects registry, credits and object references.
 * Each object has its own mutex/CV for bits and waiter transitions. Never
 * acquire an object mutex with the registry mutex held: lookup pins a handle
 * first, then drops the registry mutex before taking the object mutex.
 * No allocation, user access or final destructor runs under either mutex.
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
#include <sys/sdt.h>
#include <sys/sx.h>
#include <sys/ucred.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_evf.h>
#include <compat/orbis/orbis_proto.h>

static MALLOC_DEFINE(M_EVF, "sce_evf", "Sony event flags");
#define EVF_OWNER_MAX 1024 /* handles per image */
#define EVF_DOMAIN_MAX 8192 /* handles + objects per jail tree */
#define EVF_WAITERS_MAX 1024
/* MEASURED: 0x100 publishes names; low selectors retain their old policy. */
#define EVF_ATTR_SHARED 0x100U
#define EVF_ATTR_MASK (EVF_ATTR_SHARED | 0x33U)
#define EVF_NAME_MAX 32 /* includes NUL, MEASURED */

/* Private SDT payload, all words uint64_t so readers need no kernel CTF.
 * Keep in sync with tests/orbis/evf_trace.py. No user pointers are traced.
 * state_valid distinguishes an unresolved handle from an actual zero flag;
 * result_valid means the result was successfully copied to the caller.
 */
struct evf_trace {
	uint64_t op, id, pattern, mode, timeout, before, after, result, error;
	uint64_t state_valid, result_valid;
	char name[EVF_NAME_MAX];
};
SDT_PROVIDER_DECLARE(sce);
SDT_PROBE_DEFINE3(sce, , , evf__state, "char *", "char *", "uint64_t *");

static void
evf_trace(const char *phase, struct evf_trace *t)
{
	SDT_PROBE3(sce, , , evf__state, phase, t->name, &t->op);
}

struct evf_object;
struct evf_handle;
TAILQ_HEAD(evf_objects, evf_object);
TAILQ_HEAD(evf_handles, evf_handle);
struct evf_domain {
	struct mtx lock;
	u_int refs, count;
	uint32_t next_id;
	struct evf_objects objects, garbage;
	struct evf_handles handles, dead_handles;
};
struct sce_evf_owner {
	struct evf_domain *domain;
	u_int refs, count;
	bool dead;
};
struct evf_waiter {
	TAILQ_ENTRY(evf_waiter) link;
	uint64_t bits, result, before, after;
	uint32_t mode, handle_id;
	int priority, error;
	bool done;
};
struct evf_object {
	TAILQ_ENTRY(evf_object) link;
	struct evf_domain *domain;
	struct mtx lock;
	struct cv changed;
	u_int refs, handles; /* domain mutex; syscall pins are on the handle */
	u_int nwaiters; /* object mutex, like bits/live/waiters below */
	uint32_t attr;
	uint64_t bits;
	bool live, boot, observed;
	char name[EVF_NAME_MAX];
	TAILQ_HEAD(, evf_waiter) waiters;
};
struct evf_handle {
	TAILQ_ENTRY(evf_handle) link;
	struct sce_evf_owner *owner;
	struct evf_object *object;
	uint32_t id;
	u_int refs; /* table plus syscalls; each handle owns one object ref */
	bool creator, closed; /* closed is protected by the object mutex */
};
/* ASSUMED fallback for direct service launches: domain-owned, undeletable,
 * FIFO/multiple. READ mini-syscore +0x1365 creates the real flag (0x121, 0).
 * A system creator may replace an unused fallback below. No preset bits. */
static const struct {
	const char *name;
	uint32_t attr;
	uint64_t bits;
} evf_boot[] = {
	{ "SceBootStatusFlags", 0x120, 0 }
};
static int evf_slot;

static void
evf_domain_drop(void *arg)
{
	struct evf_domain *d = arg;
	struct evf_object *v;
	if (!refcount_release(&d->refs))
		return;
	/* Only domain-owned boot registry references can remain. No owner or
	 * syscall pins d now, so final destruction needs no mutex. */
	while ((v = TAILQ_FIRST(&d->objects)) != NULL) {
		KASSERT(v->boot && v->refs == 1 && v->handles == 0 &&
		    v->nwaiters == 0, ("EVF boot object leak"));
		TAILQ_REMOVE(&d->objects, v, link);
		cv_destroy(&v->changed);
		mtx_destroy(&v->lock);
		free(v, M_EVF);
		d->count--;
	}
	KASSERT(TAILQ_EMPTY(&d->handles) && TAILQ_EMPTY(&d->dead_handles),
	    ("EVF handle leak"));
	KASSERT(d->count == 0 && TAILQ_EMPTY(&d->objects) &&
	    TAILQ_EMPTY(&d->garbage), ("EVF domain leak"));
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
	struct evf_object *v;
	u_int i;
	void **rsv;

	fresh = malloc(sizeof(*fresh), M_EVF, M_WAITOK | M_ZERO);
	mtx_init(&fresh->lock, "sce_evf_table", NULL, MTX_DEF);
	refcount_init(&fresh->refs, 1); /* OSD */
	fresh->next_id = 1;
	TAILQ_INIT(&fresh->objects);
	TAILQ_INIT(&fresh->garbage);
	TAILQ_INIT(&fresh->handles);
	TAILQ_INIT(&fresh->dead_handles);
	for (i = 0; i < nitems(evf_boot); i++) {
		v = malloc(sizeof(*v), M_EVF, M_WAITOK | M_ZERO);
		v->domain = fresh;
		mtx_init(&v->lock, "sce_evf", NULL, MTX_DEF);
		cv_init(&v->changed, "sceevf");
		v->refs = 1; /* boot registry; no domain ref cycle */
		v->attr = evf_boot[i].attr;
		v->bits = evf_boot[i].bits;
		v->live = v->boot = true;
		strcpy(v->name, evf_boot[i].name);
		TAILQ_INIT(&v->waiters);
		TAILQ_INSERT_TAIL(&fresh->objects, v, link);
		fresh->count++;
	}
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
	mtx_assert(&v->domain->lock, MA_OWNED);
	if (--v->refs == 0)
		TAILQ_INSERT_TAIL(&v->domain->garbage, v, link);
}

/* The caller pins d. Objects borrow that lifetime through handles and
 * sleeping syscalls; boot objects borrow the OSD lifetime. No ref cycles. */
static void
evf_gc(struct evf_domain *d)
{
	struct evf_objects garbage;
	struct evf_handles handles;
	struct evf_object *v;
	struct evf_handle *h;
	struct sce_evf_owner *o;

	TAILQ_INIT(&garbage);
	TAILQ_INIT(&handles);
	mtx_lock(&d->lock);
	TAILQ_CONCAT(&garbage, &d->garbage, link);
	TAILQ_CONCAT(&handles, &d->dead_handles, link);
	mtx_unlock(&d->lock);
	while ((h = TAILQ_FIRST(&handles)) != NULL) {
		TAILQ_REMOVE(&handles, h, link);
		o = h->owner;
		free(h, M_EVF);
		mtx_lock(&d->lock);
		o->count--;
		d->count--;
		mtx_unlock(&d->lock);
		evf_owner_drop(o);
	}
	while ((v = TAILQ_FIRST(&garbage)) != NULL) {
		TAILQ_REMOVE(&garbage, v, link);
		KASSERT(v->refs == 0 && v->handles == 0 && v->nwaiters == 0,
		    ("EVF object still in use"));
		cv_destroy(&v->changed);
		mtx_destroy(&v->lock);
		free(v, M_EVF);
		mtx_lock(&d->lock);
		d->count--;
		mtx_unlock(&d->lock);
	}
}

static struct evf_handle *
evf_find(struct sce_evf_owner *o, uint32_t id)
{
	struct evf_handle *h;
	if (o->dead)
		return (NULL);
	TAILQ_FOREACH(h, &o->domain->handles, link)
		if (h->id == id && h->owner == o)
			return (h);
	return (NULL);
}

/* A syscall pin keeps both the handle and its object alive, even across a
 * sleep or unlocked copyout. The syscall's owner reference pins the domain. */
static struct evf_handle *
evf_get(struct sce_evf_owner *o, uint32_t id)
{
	struct evf_handle *h;
	mtx_lock(&o->domain->lock);
	h = evf_find(o, id);
	if (h != NULL)
		refcount_acquire(&h->refs);
	mtx_unlock(&o->domain->lock);
	if (h != NULL)
		mtx_lock(&h->object->lock);
	return (h);
}

/* d->lock held. Only the last handle reference releases its object ref. */
static void
evf_handle_retire(struct evf_handle *h)
{
	struct evf_domain *d = h->owner->domain;
	mtx_assert(&d->lock, MA_OWNED);
	KASSERT(h->closed, ("EVF live handle retired"));
	evf_drop(h->object);
	TAILQ_INSERT_TAIL(&d->dead_handles, h, link);
}

/* Called without either mutex; final destruction stays outside both. */
static void
evf_handle_drop(struct evf_handle *h)
{
	struct evf_domain *d = h->owner->domain;
	if (!refcount_release(&h->refs))
		return;
	mtx_lock(&d->lock);
	evf_handle_retire(h);
	mtx_unlock(&d->lock);
	evf_gc(d);
}

static struct evf_object *
evf_named(struct evf_domain *d, const char *name)
{
	struct evf_object *v;
	TAILQ_FOREACH(v, &d->objects, link)
		if ((v->attr & EVF_ATTR_SHARED) != 0 &&
		    strcmp(v->name, name) == 0)
			return (v);
	return (NULL);
}

/* Completed results are immutable, even if cancel/delete wins the next lock. */
static void
evf_abort(struct evf_object *v, int error)
{
	struct evf_waiter *w;
	mtx_assert(&v->lock, MA_OWNED);
	TAILQ_FOREACH(w, &v->waiters, link) {
		if (!w->done) {
			w->done = true;
			w->error = error;
		}
	}
	cv_broadcast(&v->changed);
}

static void
evf_kill(struct evf_object *v)
{
	mtx_assert(&v->lock, MA_OWNED);
	if (!v->live)
		return;
	mtx_lock(&v->domain->lock);
	v->live = false;
	TAILQ_REMOVE(&v->domain->objects, v, link);
	mtx_unlock(&v->domain->lock);
	evf_abort(v, EIDRM); /* ASSUMED: delete/exit with pending waiters */
}

static void
evf_remove_handle(struct evf_handle *h)
{
	struct evf_object *v = h->object;
	struct evf_domain *d = v->domain;
	struct evf_waiter *w;

	mtx_assert(&v->lock, MA_OWNED);
	if (h->closed)
		return;
	h->closed = true;
	/* ASSUMED: closing a handle aborts only its uncommitted waits. */
	TAILQ_FOREACH(w, &v->waiters, link)
		if (!w->done && w->handle_id == h->id) {
			w->done = true;
			w->error = EIDRM;
		}
	cv_broadcast(&v->changed);
	mtx_lock(&d->lock);
	TAILQ_REMOVE(&d->handles, h, link);
	v->handles--;
	if (refcount_release(&h->refs)) /* table reference */
		evf_handle_retire(h);
	mtx_unlock(&d->lock);
}

void
sce_evf_detach(struct sce_evf_owner *o)
{
	struct evf_handle *h;
	struct evf_domain *d;
	if (o == NULL)
		return;
	d = o->domain;
	mtx_lock(&d->lock);
	o->dead = true;
	for (;;) {
		TAILQ_FOREACH(h, &d->handles, link)
			if (h->owner == o)
				break;
		if (h == NULL)
			break;
		refcount_acquire(&h->refs);
		mtx_unlock(&d->lock);
		mtx_lock(&h->object->lock);
		/* ASSUMED: creator exit/exec unpublishes and invalidates
		 * openers. They can still close their stale handles. */
		if (h->creator)
			evf_kill(h->object);
		evf_remove_handle(h);
		mtx_unlock(&h->object->lock);
		evf_handle_drop(h);
		mtx_lock(&d->lock);
	}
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

/* Credits include pending allocations and garbage until its final free. */
static int
evf_reserve(struct sce_evf_owner *o, u_int n)
{
	struct evf_domain *d = o->domain;
	int error;
	mtx_lock(&d->lock);
	error = o->dead ? ESRCH : (o->count >= EVF_OWNER_MAX ||
	    d->count + n > EVF_DOMAIN_MAX || d->next_id > INT_MAX) ?
	    ENOSPC : 0;
	if (error == 0) {
		o->count++;
		d->count += n;
	}
	mtx_unlock(&d->lock);
	return (error);
}

/* Transfer the syscall owner reference to the new handle under d->lock. */
static void
evf_publish(struct thread *td, struct evf_handle *h, struct sce_evf_owner *o,
    struct evf_object *v, bool creator)
{
	h->owner = o;
	h->object = v;
	h->creator = creator;
	h->id = o->domain->next_id++;
	refcount_init(&h->refs, 1); /* table */
	v->handles++;
	v->refs++;
	v->observed = true;
	TAILQ_INSERT_TAIL(&o->domain->handles, h, link);
	td->td_retval[0] = h->id;
}

int
sys_orbis_evf_create(struct thread *td, struct orbis_evf_create_args *uap)
{
	struct sce_proc *sp;
	struct sce_evf_owner *o;
	struct evf_domain *d;
	struct evf_object *v, *fallback;
	struct evf_handle *h;
	char name[EVF_NAME_MAX];
	bool system;
	int error;

	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (ENOSYS);
	if ((uap->attr & ~EVF_ATTR_MASK) != 0 || (uap->attr & 3) == 3 ||
	    (uap->attr & 0x30) == 0x30)
		return (EINVAL);
	error = copyinstr(uap->name, name, sizeof(name), NULL);
	if (error != 0)
		return (error);
	sp = sce_proc_get(td->td_proc);
	sx_slock(&sp->lock);
	system = !sp->title && sp->ptype == 2;
	sx_sunlock(&sp->lock);
	o = evf_owner(td);
	d = o->domain;
	error = evf_reserve(o, 2);
	if (error != 0) {
		evf_owner_drop(o);
		return (error);
	}
	v = malloc(sizeof(*v), M_EVF, M_WAITOK | M_ZERO);
	h = malloc(sizeof(*h), M_EVF, M_WAITOK | M_ZERO);
	v->domain = d;
	mtx_init(&v->lock, "sce_evf", NULL, MTX_DEF);
	cv_init(&v->changed, "sceevf");
	v->attr = uap->attr;
	v->bits = uap->bits;
	strcpy(v->name, name);
	TAILQ_INIT(&v->waiters);
	mtx_lock(&d->lock);
	/* READ: the original launcher creates, rather than opens, the boot
	 * flag. ASSUMED bridge for the older direct-launch fallback: only a
	 * listed system image can replace a never-used, zero-bit placeholder.
	 * Never reset an observed flag or steal a creator; normal duplicate
	 * create still fails. Both publication and credit transfer are atomic.
	 * Keep the new object's real creator/delete/exit semantics. */
	fallback = (uap->attr & EVF_ATTR_SHARED) != 0 ?
	    evf_named(d, name) : NULL;
	if (!o->dead && d->next_id <= INT_MAX && system &&
	    uap->bits == 0 && fallback != NULL && fallback->boot &&
	    !fallback->observed &&
	    fallback->refs == 1 && fallback->handles == 0 &&
	    fallback->nwaiters == 0 && fallback->bits == 0) {
		/* Never observed means no handle/syscall can reach this boot
		 * object. d->lock alone excludes its first publication. */
		fallback->live = false;
		TAILQ_REMOVE(&d->objects, fallback, link);
		evf_drop(fallback);
	}
	/* Revalidate after sleeping, serialize duplicate-name publication. */
	error = o->dead ? ESRCH :
	    (uap->attr & EVF_ATTR_SHARED) != 0 && evf_named(d, name) != NULL ?
	    EPERM : d->next_id > INT_MAX ? ENOSPC : 0;
	if (error == 0) {
		v->live = true;
		TAILQ_INSERT_TAIL(&d->objects, v, link);
		evf_publish(td, h, o, v, true);
	}
	/* Success transferred o to h; concurrent exec can retire it as soon as
	 * we unlock. Pin the domain independently through garbage collection. */
	refcount_acquire(&d->refs);
	mtx_unlock(&d->lock);
	evf_gc(d);
	if (error != 0) {
		free(h, M_EVF);
		cv_destroy(&v->changed);
		mtx_destroy(&v->lock);
		free(v, M_EVF);
		mtx_lock(&d->lock);
		o->count--;
		d->count -= 2;
		mtx_unlock(&d->lock);
		evf_owner_drop(o);
	}
	evf_domain_drop(d);
	return (error);
}

int
sys_orbis_evf_open(struct thread *td, struct orbis_evf_open_args *uap)
{
	struct sce_evf_owner *o;
	struct evf_domain *d;
	struct evf_object *v;
	struct evf_handle *h;
	char name[EVF_NAME_MAX];
	int error;

	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (ENOSYS);
	error = copyinstr(uap->name, name, sizeof(name), NULL);
	if (error != 0)
		return (error);
	if (name[0] == '\0')
		return (ESRCH);
	o = evf_owner(td);
	d = o->domain;
	error = evf_reserve(o, 1);
	if (error != 0) {
		evf_owner_drop(o);
		return (error);
	}
	h = malloc(sizeof(*h), M_EVF, M_WAITOK | M_ZERO);
	mtx_lock(&d->lock);
	v = evf_named(d, name);
	error = o->dead || v == NULL || !(v->attr & EVF_ATTR_SHARED) ?
	    ESRCH : d->next_id > INT_MAX ? ENOSPC : 0;
	if (error == 0)
		evf_publish(td, h, o, v, false);
	mtx_unlock(&d->lock);
	if (error != 0) {
		free(h, M_EVF);
		mtx_lock(&d->lock);
		o->count--;
		d->count--;
		mtx_unlock(&d->lock);
		evf_owner_drop(o);
	}
	return (error);
}

/* Set evaluates and consumes in queue order under the mutex, so scheduling
 * cannot change the winner. Priority is a provisional enqueue-time snapshot. */
static bool
evf_satisfy(struct evf_object *v, struct evf_waiter *w)
{
	uint64_t matched = v->bits & w->bits;
	mtx_assert(&v->lock, MA_OWNED);
	if ((w->mode & 3) == 1 ? matched != w->bits : matched == 0)
		return (false);
	w->result = v->bits;
	w->before = v->bits;
	w->done = true;
	if (w->mode & 0x10)
		v->bits = 0;
	else if (w->mode & 0x20)
		v->bits &= ~w->bits;
	w->after = v->bits;
	return (true);
}

static int
evf_operation(struct thread *td, uint32_t id, int op, uint64_t bits,
    int *count)
{
	struct sce_evf_owner *o;
	struct evf_object *v;
	struct evf_handle *h;
	struct evf_waiter *w;
	struct evf_trace trace = { .op = op, .id = id, .pattern = bits,
	    .state_valid = 1 };
	int error = 0;

	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (ENOSYS);
	o = evf_owner(td);
	h = evf_get(o, id);
	v = h != NULL ? h->object : NULL;
	if (h == NULL || h->closed)
		error = ESRCH;
	else if (op == 541) {
		if (h->creator)
			error = EPERM;
		else
			evf_remove_handle(h); /* also releases a stale opener */
	} else if (!v->live)
		error = ESRCH;
	else if (op == 539) {
		if (!h->creator || v->boot)
			error = EPERM;
		else {
			evf_kill(v);
			evf_remove_handle(h);
		}
	} else if (op == 545) {
		trace.before = v->bits;
		v->bits &= bits; /* clear takes a KEEP mask */
		trace.after = v->bits;
		strcpy(trace.name, v->name);
		evf_trace("change", &trace);
	} else if (op == 546) {
		*count = 0;
		TAILQ_FOREACH(w, &v->waiters, link)
			if (!w->done)
				(*count)++;
		v->bits = bits;
		evf_abort(v, ECANCELED);
	} else {
		trace.before = v->bits;
		v->bits |= bits;
		trace.after = v->bits;
		strcpy(trace.name, v->name);
		/* Trace the set itself before any waiter consumes its bits. */
		evf_trace("change", &trace);
		TAILQ_FOREACH(w, &v->waiters, link)
			if (!w->done)
				(void)evf_satisfy(v, w);
		cv_broadcast(&v->changed);
	}
	if (h != NULL) {
		mtx_unlock(&v->lock);
		evf_handle_drop(h);
	}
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
	struct evf_object *v;
	struct evf_handle *h;
	struct evf_waiter w = { .bits = bits, .mode = mode,
	    .handle_id = id }, *next;
	struct evf_trace trace = { .op = poll ? 543 : 542, .id = id,
	    .pattern = bits, .mode = mode, .timeout = timeout != NULL };
	sbintime_t deadline = 0, left;
	uint32_t us;
	int error, copy_error;
	bool entered = false;

	if (td->td_proc->p_sysent != sce_exec_sysvec)
		return (ENOSYS);
	if (bits == 0 || ((mode & 3) != 1 && (mode & 3) != 2) ||
	    (mode & ~0x33U) != 0 || (mode & 0x30) == 0x30) {
		error = EINVAL;
		goto done;
	}
	if (timeout != NULL) {
		error = copyin(timeout, &us, sizeof(us));
		if (error != 0)
			goto done;
		/* Zero is an immediate poll, with no remaining budget to measure. */
		if (us != 0)
			deadline = sbinuptime() + ustosbt(us);
	}
	/* Access to td_priority is synchronized by the thread lock. */
	thread_lock(td);
	w.priority = td->td_priority;
	thread_unlock(td);
	o = evf_owner(td);
	h = evf_get(o, id);
	v = h != NULL ? h->object : NULL;
	if (h == NULL || h->closed || !v->live) {
		error = ESRCH;
		goto unlock;
	}
	strcpy(trace.name, v->name);
	trace.before = trace.after = v->bits;
	trace.state_valid = 1;
	evf_trace("enter", &trace);
	entered = true;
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
	if (timeout != NULL && deadline == 0) {
		error = ETIMEDOUT;
		goto unlock;
	}
	/* The syscall's handle pin survives removal of every table handle. */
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
			/* Preserve expiry before signal precedence. This read holds
			 * only this object's mutex, never the registry mutex. */
			if (sbinuptime() >= deadline) {
				error = ETIMEDOUT;
				break;
			}
			error = cv_timedwait_sig_sbt(&v->changed, &v->lock,
			    deadline, 0, C_ABSOLUTE);
		} else
			error = cv_wait_sig(&v->changed, &v->lock);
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
unlock:
	/* MEASURED: unsatisfied poll/wait returns the current snapshot too.
	 * The handle pin keeps the object alive through unlocked copyout. */
	if (error == ETIMEDOUT || error == EBUSY)
		w.result = v->bits;
	if (trace.state_valid) {
		/* Satisfaction can run in the setter, long before this thread
		 * resumes. Preserve that exact consumption, not the resume state. */
		trace.before = w.done && w.error == 0 ? w.before : v->bits;
		trace.after = w.done && w.error == 0 ? w.after : v->bits;
	}
	if (h != NULL)
		mtx_unlock(&v->lock);
	/* Timeout is updated on success and every terminal wait outcome, including
	 * EINTR: libkernel retries with this remaining budget, not a fresh one. */
	if (timeout != NULL) {
		if (deadline == 0)
			us = 0;
		else {
			left = deadline - sbinuptime();
			us = error == ETIMEDOUT || left <= 0 ? 0 : sbttous(left);
		}
		copy_error = copyout(&us, timeout, sizeof(us));
		if (copy_error != 0)
			error = copy_error;
	}
	if ((error == 0 || error == ETIMEDOUT || error == EBUSY) &&
	    result != NULL) {
		copy_error = copyout(&w.result, result, sizeof(w.result));
		if (copy_error != 0)
			error = copy_error;
		else
			trace.result_valid = 1;
	}
	if (h != NULL)
		evf_handle_drop(h);
	evf_owner_drop(o);
done:
	if (!entered)
		evf_trace("enter", &trace);
	trace.result = w.result;
	trace.error = error;
	evf_trace("return", &trace);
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
