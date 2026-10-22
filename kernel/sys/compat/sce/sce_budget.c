/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Reporting-only T2 budgets. MEASURED tables: runtime/policies/budgets.toml,
 * checked against tests/experiments/t2_budget.expected by tools/contracts.
 * ASSUMED defaults, permissions and used snapshots: t2-budgets.md.
 *
 * The jail-tree OSD owns an immutable table; each membership holds its
 * domain. Only sp->lock protects membership, never nested with pr_mtx.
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

struct budget_domain;
struct sce_budget {
	struct budget_domain *domain;
	int id, ptype;
	struct sce_budget_entry entries[SCE_BUDGET_NENTRIES];
};
struct budget_domain {
	u_int refs;
	struct sce_budget budgets[4]; /* indexed by process type */
};
static int budget_slot;

static void
budget_domain_drop(void *arg)
{
	struct budget_domain *d = arg;

	if (refcount_release(&d->refs))
		free(d, M_SCE_BUDGET);
}

void
sce_budget_hold(struct sce_budget *b)
{
	if (b != NULL)
		refcount_acquire(&b->domain->refs);
}

void
sce_budget_drop(struct sce_budget *b)
{
	if (b != NULL)
		budget_domain_drop(b->domain);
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
	for (i = 0; i < 4; i++) {
		b = &fresh->budgets[i];
		b->domain = fresh;
		b->ptype = i;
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
	budget_slot = osd_jail_register(budget_domain_drop, methods);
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

static struct sce_budget *
budget_find(struct budget_domain *d, int id)
{
	int i;

	for (i = 0; i < 4; i++)
		if (d->budgets[i].id == id)
			return (&d->budgets[i]);
	return (NULL);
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
	struct sce_budget *b = budget_self(td);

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
	int count, error;

	self = budget_self(td);
	if (self == NULL)
		return (ESRCH);
	b = budget_find(self->domain, uap->id);
	if (b != NULL)
		entries = b->entries;
	else if (uap->id >= -5 && uap->id <= -2)
		entries = sce_budget_limits[-2 - uap->id];
	else {
		sce_budget_drop(self);
		return (ESRCH); /* -1 is MEASURED; other absent ids ASSUMED */
	}
	error = copyin(uap->count, &count, sizeof(count));
	if (error == 0 && count < 0)
		error = EINVAL; /* ASSUMED; zero copies no entries */
	if (error == 0) {
		count = MIN(count, SCE_BUDGET_NENTRIES);
		if (count != 0)
			error = copyout(entries, uap->entries, count * sizeof(*entries));
		if (error == 0)
			error = copyout(&count, uap->count, sizeof(count));
	}
	sce_budget_drop(self);
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}

int
sys_orbis_budget_set(struct thread *td, struct orbis_budget_set_args *uap)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	struct sce_budget *self = budget_self(td);
	int error;

	if (self == NULL)
		return (ESRCH);
	/* READ SysCore +0x21d0/+0x17bed: child joins the budget inherited from
	 * its parent. No evidence for a privilege bit or arbitrary reassignment.
	 * ASSUMED T2 permission: own budget only; existing other id -> EPERM,
	 * missing id -> ESRCH. No authinfo bit grants native privilege.
	 */
	sx_xlock(&sp->lock);
	if (sp->budget->id == uap->id) {
		sp->budget_set = true;
		error = 0;
	} else
		error = budget_find(self->domain, uap->id) == NULL ? ESRCH : EPERM;
	sx_xunlock(&sp->lock);
	sce_budget_drop(self);
	if (error != 0)
		budget_log(td, 2, "571 reassignment outside inherited budget unsupported");
	else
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
	b = budget_find(self->domain, uap->id);
	error = b == NULL ? ESRCH : 0;
	if (error == 0)
		td->td_retval[0] = b->ptype;
	sce_budget_drop(self);
	return (error);
}

int
sys_orbis_budget_create(struct thread *td,
    struct orbis_budget_create_args *uap __unused)
{
	budget_log(td, 0, "568 create unsupported in reporting-only T2 (T3)");
	return (EOPNOTSUPP);
}

int
sys_orbis_budget_delete(struct thread *td,
    struct orbis_budget_delete_args *uap __unused)
{
	budget_log(td, 1, "569 delete unsupported in reporting-only T2 (T3)");
	return (EOPNOTSUPP);
}
