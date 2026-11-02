/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Reporting budgets with bounded T3 create/delete/join. MEASURED tables: runtime/policies/budgets.toml,
 * checked against tests/experiments/t2_budget.expected by tools/contracts.
 * ASSUMED defaults, permissions and used snapshots: t2-budgets.md.
 *
 * The jail-tree OSD owns default budgets and links to created budgets.
 * Lock order: sp->lock, then domain lock; never nested with pr_mtx.
 * No VM accounting lock, allocation or copyin/out under either mutex.
 * No resource enforcement and no claimed live budget-wide accounting.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/jail.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/osd.h>
#include <sys/proc.h>
#include <sys/refcount.h>
#include <sys/sx.h>
#include <sys/syslog.h>
#include <sys/ucred.h>
#include <machine/atomic.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_budget.h>
#include <compat/sce/sce_budget_policy.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>

static MALLOC_DEFINE(M_SCE_BUDGET, "sce_budget", "Sony reporting budgets");

/* ASSUMED local bounds and numbering; defaults retain ids 0..3. */
#define SCE_BUDGET_NAME_MAX 32
#define SCE_BUDGET_FIRST_CREATED 4
#define SCE_BUDGET_MAX_CREATED 16

struct budget_domain;
struct sce_budget {
	struct budget_domain *domain;
	int id, ptype, nentries;
	bool created, live; /* live is protected by domain->lock */
	u_int refs; /* created: link + members + temporary holds */
	char name[SCE_BUDGET_NAME_MAX];
	struct sce_budget_entry entries[SCE_BUDGET_NENTRIES];
};
struct budget_domain {
	u_int refs;
	struct mtx lock;
	bool closing;
	struct sce_budget *created[SCE_BUDGET_MAX_CREATED];
	struct sce_budget budgets[4]; /* indexed by process type */
};
static int budget_slot;

static void
budget_domain_drop(void *arg)
{
	struct budget_domain *d = arg;

	if (refcount_release(&d->refs)) {
		mtx_destroy(&d->lock);
		free(d, M_SCE_BUDGET);
	}
}

void
sce_budget_hold(struct sce_budget *b)
{
	if (b != NULL) {
		if (b->created)
			refcount_acquire(&b->refs);
		else
			refcount_acquire(&b->domain->refs);
	}
}

void
sce_budget_drop(struct sce_budget *b)
{
	struct budget_domain *d;
	int slot;

	if (b == NULL)
		return;
	d = b->domain;
	if (b->created) {
		if (!refcount_release(&b->refs))
			return;
		slot = b->id - SCE_BUDGET_FIRST_CREATED;
		mtx_lock(&d->lock);
		KASSERT(!b->live && d->created[slot] == b,
		    ("freeing linked budget %d", b->id));
		d->created[slot] = NULL; /* dead members cannot alias a reused id */
		mtx_unlock(&d->lock);
		free(b, M_SCE_BUDGET);
	}
	budget_domain_drop(d);
}

static void
budget_osd_dtor(void *arg)
{
	struct budget_domain *d = arg;
	struct sce_budget *links[SCE_BUDGET_MAX_CREATED];
	int i, n = 0;

	mtx_lock(&d->lock);
	d->closing = true;
	for (i = 0; i < SCE_BUDGET_MAX_CREATED; i++) {
		if (d->created[i] != NULL && d->created[i]->live) {
			d->created[i]->live = false;
			links[n++] = d->created[i];
		}
	}
	mtx_unlock(&d->lock);
	for (i = 0; i < n; i++)
		sce_budget_drop(links[i]);
	budget_domain_drop(d);
}

int
sce_budget_ptype(const struct sce_budget *b)
{
	return (b->ptype);
}

static struct prison *
budget_root(struct prison *pr)
{
	while (pr != &prison0 && pr->pr_parent != &prison0)
		pr = pr->pr_parent;
	return (pr);
}

static struct budget_domain *
budget_domain(struct thread *td)
{
	struct prison *pr = budget_root(td->td_ucred->cr_prison);
	struct budget_domain *d, *fresh;
	struct sce_budget *b;
	void **rsv;
	int i;

	fresh = malloc(sizeof(*fresh), M_SCE_BUDGET, M_WAITOK | M_ZERO);
	refcount_init(&fresh->refs, 1); /* OSD */
	mtx_init(&fresh->lock, "sce budget", NULL, MTX_DEF);
	for (i = 0; i < 4; i++) {
		b = &fresh->budgets[i];
		b->domain = fresh;
		b->ptype = i;
		b->nentries = SCE_BUDGET_NENTRIES;
		/* ASSUMED local default ids; only system id 0 was MEASURED. */
		b->id = i == 2 ? 0 : (i < 2 ? i + 1 : i);
		memcpy(b->entries, i == 2 ? sce_budget_system :
		    sce_budget_limits[i], sizeof(b->entries));
	}
	rsv = osd_reserve(budget_slot);
	mtx_lock(&pr->pr_mtx);
	d = osd_jail_get(pr, budget_slot);
	if (d == NULL) {
		d = fresh;
		fresh = NULL;
		(void)osd_jail_set_reserved(pr, budget_slot, rsv, d);
		rsv = NULL;
	}
	refcount_acquire(&d->refs);
	mtx_unlock(&pr->pr_mtx);
	if (rsv != NULL)
		osd_free_reserved(rsv);
	if (fresh != NULL)
		budget_domain_drop(fresh);
	return (d);
}

void
sce_budget_default(struct thread *td, struct sce_proc *sp)
{
	struct budget_domain *d;
	int ptype;

	/* Exec is single-threaded; never obtain pr_mtx under sp->lock. */
	d = budget_domain(td);
	sx_xlock(&sp->lock);
	ptype = sp->ptype;
	KASSERT(ptype >= 0 && ptype < 4, ("budget policy ptype %d", ptype));
	KASSERT(sp->budget == NULL, ("budget default over membership"));
	sp->budget = &d->budgets[ptype]; /* transfer domain reference */
	sx_xunlock(&sp->lock);
}

/* Transfer explicit identity past sv_onexec_old, which drops the old sp.
 * Native and foreign p_emuldata are never inspected. Failure before VM
 * replacement does not reach this point; failure after it drops this ref.
 */
struct sce_budget *
sce_budget_exec_hold(struct proc *p)
{
	struct sce_proc *sp;
	struct sce_budget *b = NULL;

	PROC_LOCK(p);
	sp = sce_proc_hold(p);
	PROC_UNLOCK(p);
	if (sp != NULL) {
		sx_slock(&sp->lock);
		if (sp->budget_set) {
			b = sp->budget;
			sce_budget_hold(b);
		}
		sx_sunlock(&sp->lock);
		sce_proc_release(sp);
	}
	return (b);
}

/* As with EVF/IPMI, a live membership cannot migrate to another jail tree. */
static int
budget_attach(void *obj, void *data)
{
	struct thread *td = data;
	struct sce_proc *sp;
	int error = 0;

	PROC_LOCK(td->td_proc);
	sp = sce_proc_hold(td->td_proc);
	PROC_UNLOCK(td->td_proc);
	if (sp == NULL)
		return (0);
	sx_slock(&sp->lock);
	if (sp->budget != NULL && budget_root(obj) !=
	    budget_root(td->td_ucred->cr_prison))
		error = EBUSY;
	sx_sunlock(&sp->lock);
	sce_proc_release(sp);
	return (error);
}

static void
budget_init(void *arg __unused)
{
	osd_method_t methods[PR_MAXMETHOD] = {
		[PR_METHOD_ATTACH] = budget_attach
	};
	budget_slot = osd_jail_register(budget_osd_dtor, methods);
}
SYSINIT(sce_budget, SI_SUB_EXEC, SI_ORDER_FIRST, budget_init, NULL);

static void
budget_uninit(void *arg __unused)
{
	osd_jail_deregister(budget_slot);
}
SYSUNINIT(sce_budget, SI_SUB_EXEC, SI_ORDER_FIRST, budget_uninit, NULL);

/* Owned by the live caller, or a temporary hold; always drop after use. */
static struct sce_budget *
budget_self(struct thread *td)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_budget *b;

	sx_slock(&sp->lock);
	b = sp->budget;
	sce_budget_hold(b);
	sx_sunlock(&sp->lock);
	return (b);
}

/* Return a hold; entries and type are immutable after publication. */
static struct sce_budget *
budget_lookup(struct budget_domain *d, int id)
{
	struct sce_budget *b = NULL;
	int i;

	if (id >= SCE_BUDGET_FIRST_CREATED &&
	    id < SCE_BUDGET_FIRST_CREATED + SCE_BUDGET_MAX_CREATED) {
		mtx_lock(&d->lock);
		b = d->created[id - SCE_BUDGET_FIRST_CREATED];
		if (b != NULL && b->live)
			sce_budget_hold(b);
		else
			b = NULL;
		mtx_unlock(&d->lock);
	} else {
		for (i = 0; i < 4; i++) {
			if (d->budgets[i].id == id) {
				b = &d->budgets[i];
				sce_budget_hold(b);
				break;
			}
		}
	}
	return (b);
}

/* ASSUMED permission, shared with existing system-only compatibility APIs. */
static bool
budget_system(struct thread *td)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	bool allowed;

	sx_slock(&sp->lock);
	allowed = !sp->title && sp->ptype == 2;
	sx_sunlock(&sp->lock);
	return (allowed);
}

/* One diagnostic per process image and unsupported operation, no log flood. */
static void
budget_log(struct thread *td, u_int bit, const char *why)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);

	if (!atomic_testandset_int(&sp->budget_logged, bit))
		log(LOG_WARNING, "sce: pid %d (%s): budget: %s\n",
		    td->td_proc->p_pid, td->td_proc->p_comm, why);
}

int
sys_orbis_budget_getid(struct thread *td,
    struct orbis_budget_getid_args *uap __unused)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_budget *b;
	bool title;

	/* MEASURED: title ENOSYS, no signal (t4_dmem_ctx line 10,
	 * t4_flex_charge line 4). ASSUMED predicate: sp->title regardless of
	 * membership; only a ptype-0 title was measured, not one that joined
	 * a created budget.
	 */
	sx_slock(&sp->lock);
	title = sp->title;
	sx_sunlock(&sp->lock);
	if (title)
		return (ENOSYS);
	b = budget_self(td);
	if (b == NULL)
		return (ESRCH);
	td->td_retval[0] = b->id; /* no kernel arguments; rdi ignored (MEASURED) */
	sce_budget_drop(b);
	return (0);
}

int
sys_orbis_budget_get(struct thread *td, struct orbis_budget_get_args *uap)
{
	struct sce_budget *self, *b;
	const struct sce_budget_entry *entries;
	int count, error, available;

	self = budget_self(td);
	if (self == NULL)
		return (ESRCH);
	b = budget_lookup(self->domain, uap->id);
	if (b != NULL) {
		entries = b->entries;
		available = b->nentries;
	} else if (uap->id >= -5 && uap->id <= -2) {
		entries = sce_budget_limits[-2 - uap->id];
		available = SCE_BUDGET_NENTRIES;
	} else {
		sce_budget_drop(self);
		return (ESRCH); /* -1 is MEASURED; other absent ids ASSUMED */
	}
	error = copyin(uap->count, &count, sizeof(count));
	if (error == 0 && count < 0)
		error = EINVAL; /* ASSUMED; zero copies no entries */
	if (error == 0) {
		count = MIN(count, available);
		if (count != 0)
			error = copyout(entries, uap->entries, count * sizeof(*entries));
		if (error == 0)
			error = copyout(&count, uap->count, sizeof(count));
	}
	sce_budget_drop(b);
	sce_budget_drop(self);
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}

int
sys_orbis_budget_set(struct thread *td, struct orbis_budget_set_args *uap)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_budget *self, *target, *old = NULL;
	struct budget_domain *d;
	int error = 0;

	self = budget_self(td);
	if (self == NULL)
		return (ESRCH);
	d = self->domain;
	target = budget_lookup(d, uap->id);
	if (target == NULL) {
		sce_budget_drop(self);
		return (ESRCH);
	}
	sx_xlock(&sp->lock);
	mtx_lock(&d->lock);
	/* Lookup and join must linearize against 569, even for own membership. */
	if (target->created && !target->live)
		error = ESRCH;
	else if (sp->budget == target)
		sp->budget_set = true;
	else if (target->created && !sp->title && sp->ptype == 2) {
		old = sp->budget;
		sp->budget = target; /* transfer lookup hold to membership */
		sp->budget_set = true;
		/* INFERENCE: SysCore checks 610 before exec for kind-4 affinity. */
		sp->ptype = target->ptype;
		target = NULL;
	} else
		error = EPERM; /* ASSUMED */
	mtx_unlock(&d->lock);
	sx_xunlock(&sp->lock);
	sce_budget_drop(old);
	sce_budget_drop(target);
	sce_budget_drop(self);
	if (error == EPERM)
		budget_log(td, 2, "571 reassignment requires a system process and created budget");
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}

int
sys_orbis_budget_get_ptype_of_budget(struct thread *td,
    struct orbis_budget_get_ptype_of_budget_args *uap)
{
	struct sce_budget *self, *b;
	int error;

	self = budget_self(td);
	if (self == NULL)
		return (ESRCH);
	b = budget_lookup(self->domain, uap->id);
	error = b == NULL ? ESRCH : 0;
	if (error == 0)
		td->td_retval[0] = b->ptype;
	sce_budget_drop(b);
	sce_budget_drop(self);
	return (error);
}

/* READ wrapper returns the new int32 id in rax, sign extended into *out.
 * Everything about validation, allocation and permissions here is ASSUMED;
 * see s28-budget.md. Reporting only: no resource reservation/enforcement.
 */
int
sys_orbis_budget_create(struct thread *td,
    struct orbis_budget_create_args *uap)
{
	struct sce_budget_entry req[SCE_BUDGET_NENTRIES];
	struct sce_budget *self, *b;
	struct budget_domain *d;
	char name[SCE_BUDGET_NAME_MAX] = {0};
	u_int kinds = 0;
	int error, i, j, slot, id = -1;

	if (!budget_system(td)) {
		budget_log(td, 0, "568 create requires a system process");
		/* EPERM is retried ten times by libkernel; this refusal is final. */
		return (EACCES);
	}
	if (uap->ptype < 0 || uap->ptype > 3 ||
	    uap->count < 1 || uap->count > SCE_BUDGET_NENTRIES)
		return (EINVAL);
	error = copyinstr(uap->name, name, sizeof(name), NULL);
	if (error != 0)
		return (error);
	error = copyin(uap->entries, req, uap->count * sizeof(req[0]));
	if (error != 0)
		return (error);
	for (i = 0; i < uap->count; i++) {
		if (req[i].kind < 1 || req[i].kind > SCE_BUDGET_NENTRIES ||
		    (kinds & (1U << req[i].kind)) != 0)
			return (EINVAL);
		kinds |= 1U << req[i].kind;
		req[i].flags = sce_budget_limits[uap->ptype][req[i].kind - 1].flags;
		req[i].used = 0;
	}
	self = budget_self(td);
	if (self == NULL)
		return (ESRCH);
	d = self->domain;
	b = malloc(sizeof(*b), M_SCE_BUDGET, M_WAITOK | M_ZERO);
	b->domain = d;
	b->created = true;
	b->ptype = uap->ptype;
	b->nentries = uap->count;
	memcpy(b->name, name, sizeof(name));
	/* Normalize the immutable table by kind; granted retains request order. */
	for (i = 1, j = 0; i <= SCE_BUDGET_NENTRIES; i++) {
		for (slot = 0; slot < uap->count; slot++)
			if (req[slot].kind == (u_int)i)
				b->entries[j++] = req[slot];
	}
	/* Exact count is essential: ShellCore aliases a nine-entry vector. */
	error = uap->granted == NULL ? 0 :
	    copyout(req, uap->granted, uap->count * sizeof(req[0]));
	if (error == 0) {
		mtx_lock(&d->lock);
		if (d->closing)
			error = ESRCH;
		else {
			for (slot = 0; slot < SCE_BUDGET_MAX_CREATED; slot++)
				if (d->created[slot] == NULL)
					break;
			if (slot == SCE_BUDGET_MAX_CREATED)
				error = ENOMEM;
			else {
				id = b->id = SCE_BUDGET_FIRST_CREATED + slot;
				b->live = true;
				refcount_init(&b->refs, 1); /* table link */
				refcount_acquire(&d->refs); /* object lifetime */
				d->created[slot] = b;
			}
		}
		mtx_unlock(&d->lock);
	}
	if (error != 0)
		free(b, M_SCE_BUDGET); /* never published */
	sce_budget_drop(self);
	if (error == ENOMEM)
		budget_log(td, 3, "568 created budget table full");
	if (error == 0)
		td->td_retval[0] = id;
	return (error);
}

int
sys_orbis_budget_delete(struct thread *td,
    struct orbis_budget_delete_args *uap)
{
	struct sce_budget *self, *b = NULL;
	struct budget_domain *d;
	int error = ESRCH, slot;

	if (!budget_system(td)) {
		budget_log(td, 1, "569 delete requires a system process");
		return (EPERM);
	}
	self = budget_self(td);
	if (self == NULL)
		return (ESRCH);
	d = self->domain;
	if (uap->id >= 0 && uap->id < SCE_BUDGET_FIRST_CREATED)
		error = EPERM; /* defaults are permanent */
	else if (uap->id >= SCE_BUDGET_FIRST_CREATED &&
	    uap->id < SCE_BUDGET_FIRST_CREATED + SCE_BUDGET_MAX_CREATED) {
		mtx_lock(&d->lock);
		slot = uap->id - SCE_BUDGET_FIRST_CREATED;
		b = d->created[slot];
		if (b != NULL && b->live) {
			b->live = false;
			error = 0;
		} else
			b = NULL;
		mtx_unlock(&d->lock);
	}
	/* Unlink first; existing members and temporary holds delay reclamation. */
	sce_budget_drop(b);
	sce_budget_drop(self);
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}
