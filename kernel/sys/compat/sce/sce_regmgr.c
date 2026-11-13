/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * 532: immutable policy and bounded durable currents per Sony jail tree.
 * op-hdt.9: docs/research/s28-regmgr-persist.md (format and fault rules).
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/endian.h>
#include <sys/jail.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/sx.h>
#include <sys/osd.h>
#include <sys/proc.h>
#include <sys/refcount.h>
#include <sys/syslog.h>
#include <sys/ucred.h>
#include <sys/taskqueue.h>
#include <machine/atomic.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/orbis_proto.h>
#include <compat/sce/sce_regmgr.h>
#include <compat/sce/sce_regmgr_policy.h>

/* Start of handlers (host tests supply copyin/copyout/atomic doubles). */
#include <compat/sce/sce_regmgr_store.h>
static MALLOC_DEFINE(M_REGMGR, "sce_regmgr", "Persistent Sony registry");
struct regmgr_domain {
	struct sx lock;
	u_int refs;
	struct task destroy_task;
	struct vnode *dir;
	bool loaded;
	int failed;
	unsigned int active;
	uint32_t schema;
	struct regmgr_record live, scratch;
};
_Static_assert(sizeof(struct regmgr_domain) <= 192 * 1024,
    "bounded registry domain including transaction scratch");
static int regmgr_slot;
static uint32_t regmgr_schema_id;
static volatile u_int regmgr_logged[3];

static void
regmgr_domain_destroy(void *arg, int pending __unused)
{
	struct regmgr_domain *d = arg;

	if (d->dir != NULL)
		sce_regmgr_store_close(d->dir);
	sx_destroy(&d->lock);
	free(d, M_REGMGR);
}

static void
regmgr_domain_drop(void *arg)
{
	struct regmgr_domain *d = arg;

	if (!refcount_release(&d->refs))
		return;
	/* OSD invokes destructors under its non-sleepable object/list locks.
	 * A final vnode release may perform inactive I/O. Use the existing
	 * system taskqueue, drained before this module's code can disappear. */
	if (d->dir != NULL)
		taskqueue_enqueue(taskqueue_thread, &d->destroy_task);
	else
		regmgr_domain_destroy(d, 0);
}

static struct regmgr_domain *
regmgr_domain(struct thread *td)
{
	struct prison *pr = td->td_ucred->cr_prison;
	struct regmgr_domain *d, *fresh;
	void **rsv;

	/* The syscall credential pins the jail and its ancestors. Child
	 * sandboxes share the top-level Sony jail's storage instance. */
	while (pr != &prison0 && pr->pr_parent != &prison0)
		pr = pr->pr_parent;
	/* A retained existing domain needs no speculative bounded allocation. */
	mtx_lock(&pr->pr_mtx);
	d = osd_jail_get(pr, regmgr_slot);
	if (d != NULL)
		refcount_acquire(&d->refs);
	mtx_unlock(&pr->pr_mtx);
	if (d != NULL)
		return (d);
	fresh = malloc(sizeof(*fresh), M_REGMGR, M_WAITOK | M_ZERO);
	sx_init(&fresh->lock, "sce_regmgr");
	TASK_INIT(&fresh->destroy_task, 0, regmgr_domain_destroy, fresh);
	fresh->schema = regmgr_schema_id;
	fresh->active = 1;
	refcount_init(&fresh->refs, 1); /* OSD */
	rsv = osd_reserve(regmgr_slot);
	mtx_lock(&pr->pr_mtx);
	d = osd_jail_get(pr, regmgr_slot);
	if (d == NULL) {
		d = fresh;
		fresh = NULL;
		(void)osd_jail_set_reserved(pr, regmgr_slot, rsv, d);
		rsv = NULL;
	}
	refcount_acquire(&d->refs); /* syscall, including unlocked user copies */
	mtx_unlock(&pr->pr_mtx);
	if (rsv != NULL)
		osd_free_reserved(rsv);
	if (fresh != NULL)
		regmgr_domain_drop(fresh);
	return (d);
}

static void
regmgr_init(void *arg __unused)
{
	regmgr_schema_id = regmgr_schema();
	regmgr_slot = osd_jail_register(regmgr_domain_drop, NULL);
}
SYSINIT(sce_regmgr, SI_SUB_EXEC, SI_ORDER_FIRST, regmgr_init, NULL);

static void
regmgr_uninit(void *arg __unused)
{
	osd_jail_deregister(regmgr_slot);
	taskqueue_drain_all(taskqueue_thread);
}
SYSUNINIT(sce_regmgr, SI_SUB_EXEC, SI_ORDER_FIRST, regmgr_uninit, NULL);

static void
regmgr_log(struct thread *td, int op, const char *failure)
{
	u_int bit;

	/* Each library op (including gaps) once per module lifetime. Arbitrary
	 * out-of-range numbers share one bounded diagnostic bucket. */
	bit = (op >= 0 && op <= 0x3a) ? (u_int)op : 64;
	(void)td;
	/* The bitset already bounds this logger. sce_unsupported's additional
	 * shared rate limit could discard an op's only diagnostic. */
	if (atomic_testandset_int(&regmgr_logged[bit / 32], bit % 32) == 0)
		log(LOG_WARNING, "sce: regmgr_call op %#x: %s\n", op,
		    failure);
}

/* Sleepable lock serializes attach, generation choice, all I/O, and
 * publication. No user memory is touched under this lock. */
static int
regmgr_load(struct thread *td, struct regmgr_domain *d)
{
	uint64_t sequence, best = 0;
	bool valid[2] = { false, false };
	int error, existing = 0;

	if (d->failed != 0 || d->loaded)
		return (d->failed);
	if (d->dir == NULL) {
		error = sce_regmgr_store_open(td, &d->dir);
		if (error != 0)
			return (error); /* Pre-mount failures are retryable. */
	}
	for (unsigned int slot = 0; slot < 2; slot++) {
		error = sce_regmgr_store_read(d->dir, slot, &d->scratch);
		if (error == ENOENT)
			continue;
		if (error != 0 && error != EFTYPE)
			return (error); /* Never reinterpret failed I/O as absence. */
		existing++;
		if (error == EFTYPE || !regmgr_valid(&d->scratch, d->schema))
			continue;
		regmgr_upgrade(&d->scratch, d->schema);
		valid[slot] = true;
		sequence = le64dec(d->scratch.header + 24);
		if (sequence == best && memcmp(&d->scratch, &d->live,
		    sizeof(d->live)) != 0) {
			d->failed = EIO;
			break;
		}
		if (sequence > best) {
			best = sequence;
			d->active = slot;
			memcpy(&d->live, &d->scratch, sizeof(d->live));
		}
	}
	if (d->failed != 0 || (existing != 0 && best == 0)) {
		log(LOG_ERR, "sce: regmgr: no unambiguous valid generation; EIO\n");
		d->failed = EIO;
		return (EIO);
	}
	if (best != 0 && (!valid[0] || !valid[1]))
		log(LOG_WARNING, "sce: regmgr: recovered generation %u sequence %ju; "
		    "peer missing or corrupt\n", d->active, (uintmax_t)best);
	if (existing == 0)
		memset(&d->live, 0, sizeof(d->live));
	d->loaded = true;
	return (0);
}

static int
regmgr_commit(struct thread *td, struct regmgr_domain *d,
    const struct sce_regmgr_policy *key, const unsigned char *current)
{
	uint64_t sequence;
	unsigned int index = (unsigned int)(key - sce_regmgr_policies);
	bool renamed;
	int error;

	sx_xlock(&d->lock);
	error = regmgr_load(td, d);
	if (error != 0)
		goto out;
	sequence = le64dec(d->live.header + 24);
	if (sequence == UINT64_MAX) {
		error = EOVERFLOW;
		goto out;
	}
	memcpy(&d->scratch, &d->live, sizeof(d->scratch));
	memcpy(d->scratch.current + regmgr_current_offset(key), current, key->size);
	d->scratch.present[index / 8] |= 1U << (index % 8);
	regmgr_seal(&d->scratch, sequence + 1, d->schema);
	error = sce_regmgr_store_write(d->dir, d->active ^ 1, &d->scratch, &renamed);
	if (error == 0) {
		memcpy(&d->live, &d->scratch, sizeof(d->live));
		d->active ^= 1;
	} else {
		log(LOG_ERR, "sce: regmgr: persistence failed %d "
		    "(rename_attempted=%d)\n", error, renamed);
		/* Rename attempted but durability is uncertain: deny all subsequent
		 * current reads/writes/readiness until a new domain loads disk. */
		if (renamed)
			d->failed = EIO;
	}
out:
	sx_xunlock(&d->lock);
	return (error);
}

static const struct sce_regmgr_policy *
regmgr_find(uint32_t id)
{
	u_int lo, hi, mid;

	lo = 0;
	hi = SCE_REGMGR_NPOLICIES;
	while (lo < hi) {
		mid = lo + (hi - lo) / 2;
		if (sce_regmgr_policies[mid].id < id)
			lo = mid + 1;
		else
			hi = mid;
	}
	if (lo < SCE_REGMGR_NPOLICIES && sce_regmgr_policies[lo].id == id)
		return (&sce_regmgr_policies[lo]);
	return (NULL);
}

static uint32_t
regmgr_read(struct thread *td, uint32_t id, u_int type, bool initial,
    void *value, size_t len, int *errorp)
{
	const struct sce_regmgr_policy *key;
	struct regmgr_domain *d;
	const unsigned char *data;
	unsigned char snapshot[SCE_REGMGR_MAX_SIZE];
	uint32_t special;
	u_int index;
	int offset;

	if (value == NULL)
		return (SCE_REGMGR_PARAM);
	/* MEASURED only for ops 2/7: do not generalize to other missing IDs. */
	if (id == UINT32_MAX && type == 0) {
		special = initial ? 0x01100001U : 0;
		return (copyout(&special, value, sizeof(special)) == 0 ? 0 :
		    SCE_REGMGR_COPYOUT);
	}
	key = regmgr_find(id);
	if (key == NULL)
		return (SCE_REGMGR_PRM_REGID); /* ASSUMED missing ID */
	if (key->type != type)
		return (SCE_REGMGR_PRM_TYPE); /* ASSUMED type mismatch */
	/* MEASURED NP_env capacity; conservative extension for other bytes.
	 * Int reads always copy four bytes, even with len 0/3, as measured.
	 * Oversized byte buffers retain their tail (ASSUMED). */
	if (type != 0 && len < key->size)
		return (SCE_REGMGR_PRM_SIZE);
	data = initial ? key->initial : key->current;
	if (!initial) {
		offset = regmgr_current_offset(key);
		index = (u_int)(key - sce_regmgr_policies);
		d = regmgr_domain(td);
		sx_xlock(&d->lock);
		*errorp = regmgr_load(td, d);
		if (*errorp != 0) {
			sx_xunlock(&d->lock);
			regmgr_domain_drop(d);
			return (0);
		}
		if ((d->live.present[index / 8] & (1U << (index % 8))) != 0) {
			memcpy(snapshot, d->live.current + offset, key->size);
			data = snapshot;
		} else if (data != NULL) {
			memcpy(snapshot, data, key->size);
			data = snapshot;
		}
		sx_xunlock(&d->lock);
		regmgr_domain_drop(d);
	}
	if (data == NULL)
		return (SCE_REGMGR_PRM_REGID); /* No approved fresh current. */
	return (copyout(data, value, key->size) == 0 ? 0 : SCE_REGMGR_COPYOUT);
}

/* SYSTEM admission uses the existing exec authinfo, caps[0] bit 62 (+0x08).
 * Measured services: t2_authinfo_services.expected; NPXS21006:
 * s27_authinfo_daemons.expected (SceRemotePlay). Title bit 61 lacks bit 62:
 * m3_authinfo.app.expected. No ptype/appinfo/path inference here.
 * Supervisor decision 2026-11-13, op-1y2.13: rpd-regmgr.md. */
static bool
regmgr_system(struct thread *td)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	bool system;

	sx_slock(&sp->lock);
	system = (sp->authinfo.caps[0] & (1ULL << 62)) != 0;
	sx_sunlock(&sp->lock);
	return (system);
}

/* READ libSceRegMgr@11.00#0x210/0x2f0/0x3b0: typed setter inputs. Length,
 * string terminator and error ordering are provisional; no getter len rules.
 * Prepare a snapshot only. Input faults never change current state. Final
 * status copyout follows durable commit and can fault after a committed write. */
static uint32_t
regmgr_prepare(struct thread *td, struct orbis_regmgr_call_args *uap,
    struct regmgr_domain **domain, const struct sce_regmgr_policy **pending,
    unsigned char *current)
{
	const struct sce_regmgr_policy *key;

	if (uap->value == NULL)
		return (SCE_REGMGR_PARAM);
	key = regmgr_find((uint32_t)uap->id);
	if (key == NULL)
		return (SCE_REGMGR_PRM_REGID);
	if (key->type != (u_int)(uap->op - 1) / 2)
		return (SCE_REGMGR_PRM_TYPE);
	if (!regmgr_system(td) && sce_regmgr_overlay_offset(key) < 0)
		return (SCE_REGMGR_NOTSUPPORTED);
	if (key->type == 1 ? (uap->len == 0 || uap->len > key->size) :
	    (uap->len != key->size))
		return (SCE_REGMGR_PRM_SIZE);
	memset(current, 0, key->size);
	if (copyin(uap->value, current, uap->len) != 0)
		return (SCE_REGMGR_COPYIN);
	/* Store a canonical string, never caller padding following its NUL. */
	if (key->type == 1) {
		unsigned char *end = memchr(current, '\0', uap->len);
		size_t used;

		if (end == NULL)
			return (SCE_REGMGR_PARAM);
		used = end - current + 1;
		memset(current + used, 0, key->size - used);
	}
	*pending = key;
	*domain = regmgr_domain(td);
	return (0);
}

static uint32_t
regmgr_nonsys_str(struct thread *td, struct orbis_regmgr_call_args *uap,
    int *errorp)
{
	struct sce_regmgr_bytes_packet p;
	uintptr_t addr;

	if (uap->value == NULL)
		return (SCE_REGMGR_PARAM);
	if (uap->len < sizeof(p) || uap->len > sizeof(p) + 0x800)
		return (SCE_REGMGR_PRM_SIZE);
	if (copyin(uap->value, &p, sizeof(p)) != 0)
		return (SCE_REGMGR_COPYIN);
	/* Subtract only after the lower bound check; capacity never controls
	 * a copy size. Header is a snapshot: do not re-read user memory. */
	if (p.capacity != uap->len - sizeof(p))
		return (SCE_REGMGR_PRM_SIZE);
	if (p.token == UINT64_MAX)
		return (SCE_REGMGR_PRM_HASH); /* measured on op 0x19; extension */
	if (uap->id != 0 || p.selector != 0 ||
	    p.token != 0x6b976df7f847ea43ULL)
		return (SCE_REGMGR_PRM_REGID); /* ASSUMED unmeasured tokens */
	addr = (uintptr_t)uap->value;
	if (addr > UINTPTR_MAX - uap->len)
		return (SCE_REGMGR_COPYOUT);
	return (regmgr_read(td, 0x19800000, 1, false,
	    (void *)(addr + sizeof(p)), p.capacity, errorp));
}

static uint32_t
regmgr_nonsys_int(struct thread *td, struct orbis_regmgr_call_args *uap,
    int *errorp)
{
	struct sce_regmgr_int_packet p;
	uintptr_t addr;
	uint32_t id;

	if (uap->value == NULL)
		return (SCE_REGMGR_PARAM);
	if (uap->len != sizeof(p))
		return (SCE_REGMGR_PRM_SIZE);
	if (copyin(uap->value, &p, sizeof(p)) != 0)
		return (SCE_REGMGR_COPYIN);
	if (p.token == UINT64_MAX)
		return (SCE_REGMGR_PRM_HASH);
	if (uap->id != 0 || p.selector != 0)
		return (SCE_REGMGR_PRM_REGID);
	/* MEASURED title answers 0/9: t6_papc_regmgr.expected. Numeric alias
	 * and shared current storage are ASSUMED; t6-celeste-boot.md. Numeric
	 * access is checked at syscall entry, not in this typed read path. */
	switch (p.token) {
	case 0x17ac623a5b4a4093ULL:
		id = 0x03800a00;
		break;
	case 0x6b9c6df7f846f043ULL:
		id = 0x03800100;
		break;
	case 0x12356328ecf5617bULL:
		/* MEASURED title value 18: tests/experiments/t6_nonsys_tokens.expected.
		 * ASSUMED SYSTEM_language alias: named key 0x02020000, READ
		 * locale consumers and matching 18 (t6-celeste-boot.md Blocker 6).
		 * Shared typed current for every caller, including ShellCore. */
		id = 0x02020000;
		break;
	default:
		/* MEASURED title PRM_REGID for the nine other t6_nonsys_tokens
		 * tokens; other unmatched tokens remain provisional. */
		return (SCE_REGMGR_PRM_REGID);
	}
	addr = (uintptr_t)uap->value;
	if (addr > UINTPTR_MAX - sizeof(p))
		return (SCE_REGMGR_COPYOUT);
	return (regmgr_read(td, id, 0, false,
	    (void *)(addr + __offsetof(struct sce_regmgr_int_packet, value)),
	    sizeof(p.value), errorp));
}

static int
regmgr_numeric_access(struct thread *td, struct orbis_regmgr_call_args *uap)
{
	struct sce_proc *sp;
	bool allowed;

	if ((uap->op != 2 && uap->op != 7) ||
	    ((uint32_t)uap->id != 0x03800a00 &&
	    (uint32_t)uap->id != 0x03800100))
		return (0);
	/* MEASURED title GetInt/GetIntInitVal: native EPERM, output untouched.
	 * ASSUMED system boundary matches other system-only APIs. ShellCore's
	 * existing profile is non-title, ptype 2; no identity or cap changes. */
	sp = sce_proc_get(td->td_proc);
	sx_slock(&sp->lock);
	allowed = !sp->title && sp->ptype == 2;
	sx_sunlock(&sp->lock);
	return (allowed ? 0 : EPERM);
}

int
sys_orbis_regmgr_call(struct thread *td, struct orbis_regmgr_call_args *uap)
{
	struct regmgr_domain *d = NULL;
	const struct sce_regmgr_policy *pending = NULL;
	unsigned char current[SCE_REGMGR_MAX_SIZE];
	uint32_t status;
	int error;

	/* Check the result channel first, before changing a value buffer. A
	 * fault on the final status copy still returns EFAULT (ASSUMED). */
	error = copyin(uap->result, &status, sizeof(status));
	if (error == 0)
		error = regmgr_numeric_access(td, uap);
	if (error != 0)
		return (error);
	switch (uap->op) {
	case 1:
	case 3:
	case 5:
		status = regmgr_prepare(td, uap, &d, &pending, current);
		if (status == 0)
			error = regmgr_commit(td, d, pending, current);
		break;
	case 0x11:
		/* READ result-word IsInitOK; ready only after disk load. */
		status = (uap->id == 0 && uap->value == NULL &&
		    uap->len == 0) ? 0 : SCE_REGMGR_PARAM;
		if (status == 0) {
			d = regmgr_domain(td);
			sx_xlock(&d->lock);
			error = regmgr_load(td, d);
			sx_xunlock(&d->lock);
		}
		break;
	case 2:
	case 4:
	case 6:
		status = regmgr_read(td, (uint32_t)uap->id,
		    uap->op / 2 - 1, false, uap->value, uap->len, &error);
		break;
	case 7:
	case 8:
	case 9:
		status = regmgr_read(td, (uint32_t)uap->id,
		    uap->op - 7, true, uap->value, uap->len, &error);
		break;
	case 0x19:
		status = regmgr_nonsys_int(td, uap, &error);
		if (status == SCE_REGMGR_PRM_REGID || status == SCE_REGMGR_PRM_HASH)
			regmgr_log(td, uap->op, "integer lookup: PRM_REGID/PRM_HASH");
		break;
	case 0x1b:
		status = regmgr_nonsys_str(td, uap, &error);
		break;
	/* Preserve previous boot failure for r40's unsupported operations,
	 * plus GetVersion on libkernel's start path. No effect is simulated. */
	case 0:
	case 0x0b:
	case 0x12:
	case 0x16:
	case 0x17:
	case 0x24:
		regmgr_log(td, uap->op, "read-only/unimplemented: ENOENT (ASSUMED)");
		return (ENOENT);
	default:
		regmgr_log(td, uap->op, "read-only/unimplemented: NOTSUPPORTED (ASSUMED)");
		status = SCE_REGMGR_NOTSUPPORTED;
		break;
	}
	/* Storage errors are native errno (ASSUMED); never publish a ready or
	 * successful setter word before persistence has completed. */
	if (error == 0)
		error = copyout(&status, uap->result, sizeof(status));
	if (d != NULL)
		regmgr_domain_drop(d);
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}
