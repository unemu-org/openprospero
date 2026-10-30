/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * 532: immutable initial/baseline policy with a bounded, volatile current
 * overlay per Sony jail tree. No file I/O or persistence. op-hdt.8/10;
 * evidence and provisional write semantics: docs/research/s27-user.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/jail.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/osd.h>
#include <sys/proc.h>
#include <sys/refcount.h>
#include <sys/syslog.h>
#include <sys/ucred.h>
#include <machine/atomic.h>

#include <compat/sce/sce.h>
#include <compat/orbis/orbis_proto.h>
#include <compat/sce/sce_regmgr.h>
#include <compat/sce/sce_regmgr_policy.h>

/* Start of handlers (host tests supply copyin/copyout/atomic doubles). */
static MALLOC_DEFINE(M_REGMGR, "sce_regmgr", "Volatile Sony registry");
struct regmgr_domain {
	struct mtx lock;
	u_int refs;
	unsigned char present[(SCE_REGMGR_NPOLICIES + 7) / 8];
	unsigned char current[SCE_REGMGR_LEGACY_BYTES + SCE_REGMGR_USER_BYTES];
};
_Static_assert(sizeof(struct regmgr_domain) <= 68 * 1024,
    "bounded volatile registry domain");
static int regmgr_slot;
static volatile u_int regmgr_logged[3];

static void
regmgr_domain_drop(void *arg)
{
	struct regmgr_domain *d = arg;

	if (!refcount_release(&d->refs))
		return;
	mtx_destroy(&d->lock);
	free(d, M_REGMGR);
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
	/* A retained existing domain needs no speculative 64 KiB allocation. */
	mtx_lock(&pr->pr_mtx);
	d = osd_jail_get(pr, regmgr_slot);
	if (d != NULL)
		refcount_acquire(&d->refs);
	mtx_unlock(&pr->pr_mtx);
	if (d != NULL)
		return (d);
	fresh = malloc(sizeof(*fresh), M_REGMGR, M_WAITOK | M_ZERO);
	mtx_init(&fresh->lock, "sce_regmgr", NULL, MTX_DEF);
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
	regmgr_slot = osd_jail_register(regmgr_domain_drop, NULL);
}
SYSINIT(sce_regmgr, SI_SUB_EXEC, SI_ORDER_FIRST, regmgr_init, NULL);

static void
regmgr_uninit(void *arg __unused)
{
	osd_jail_deregister(regmgr_slot);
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
    void *value, size_t len)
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
	offset = sce_regmgr_overlay_offset(key);
	if (!initial && offset >= 0) {
		index = (u_int)(key - sce_regmgr_policies);
		d = regmgr_domain(td);
		mtx_lock(&d->lock);
		if ((d->present[index / 8] & (1U << (index % 8))) != 0) {
			memcpy(snapshot, d->current + offset, key->size);
			data = snapshot;
		} else if (data != NULL) {
			memcpy(snapshot, data, key->size);
			data = snapshot;
		}
		mtx_unlock(&d->lock);
		regmgr_domain_drop(d);
	}
	if (data == NULL)
		return (SCE_REGMGR_PRM_REGID); /* No approved fresh current. */
	return (copyout(data, value, key->size) == 0 ? 0 : SCE_REGMGR_COPYOUT);
}

/* READ libSceRegMgr@11.00#0x210/0x2f0/0x3b0: typed setter inputs. Length,
 * string terminator and error ordering are provisional; no getter len rules.
 * Prepare a snapshot only. The caller publishes after result copyout, so
 * neither an input fault nor an unwritable result changes current state. */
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
	if (sce_regmgr_overlay_offset(key) < 0)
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
regmgr_nonsys_str(struct thread *td, struct orbis_regmgr_call_args *uap)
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
	    (void *)(addr + sizeof(p)), p.capacity));
}

static uint32_t
regmgr_nonsys_int(struct orbis_regmgr_call_args *uap)
{
	struct { uint64_t token; uint32_t selector, value; } p;

	if (uap->value == NULL)
		return (SCE_REGMGR_PARAM);
	if (uap->len != sizeof(p))
		return (SCE_REGMGR_PRM_SIZE);
	if (copyin(uap->value, &p, sizeof(p)) != 0)
		return (SCE_REGMGR_COPYIN);
	if (p.token == UINT64_MAX)
		return (SCE_REGMGR_PRM_HASH);
	/* MEASURED for the seven startup tokens with selector 0; provisional
	 * PRM_REGID for all others. No token is aliased to an integer ID. */
	return (SCE_REGMGR_PRM_REGID);
}

int
sys_orbis_regmgr_call(struct thread *td, struct orbis_regmgr_call_args *uap)
{
	struct regmgr_domain *d = NULL;
	const struct sce_regmgr_policy *pending = NULL;
	unsigned char current[SCE_REGMGR_MAX_SIZE];
	uint32_t status;
	u_int index;
	int error;

	/* Check the result channel first, before changing a value buffer. A
	 * fault on the final status copy still returns EFAULT (ASSUMED). */
	error = copyin(uap->result, &status, sizeof(status));
	if (error != 0)
		return (error);
	switch (uap->op) {
	case 1:
	case 3:
	case 5:
		status = regmgr_prepare(td, uap, &d, &pending, current);
		break;
	case 0x11:
		/* READ libSceRegMgr@11.00#0xd90: IsInitOK returns the
		 * result word, with no value buffer. The immutable policy is
		 * already available when this module admits syscalls. Report
		 * that readiness; this does not initialize or mutate a registry.
		 * Zero is our ready status (READ ShellUI accepts nonnegative).
		 * Malformed query rejection is provisional. op-hdt.1. */
		status = (uap->id == 0 && uap->value == NULL &&
		    uap->len == 0) ? 0 : SCE_REGMGR_PARAM;
		break;
	case 2:
	case 4:
	case 6:
		status = regmgr_read(td, (uint32_t)uap->id,
		    uap->op / 2 - 1, false, uap->value, uap->len);
		break;
	case 7:
	case 8:
	case 9:
		status = regmgr_read(td, (uint32_t)uap->id,
		    uap->op - 7, true, uap->value, uap->len);
		break;
	case 0x19:
		regmgr_log(td, uap->op, "unmapped integer token: PRM_REGID/PRM_HASH");
		status = regmgr_nonsys_int(uap);
		break;
	case 0x1b:
		status = regmgr_nonsys_str(td, uap);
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
	error = copyout(&status, uap->result, sizeof(status));
	if (d != NULL) {
		if (error == 0) {
			index = (u_int)(pending - sce_regmgr_policies);
			mtx_lock(&d->lock);
			memcpy(d->current + sce_regmgr_overlay_offset(pending),
			    current, pending->size);
			d->present[index / 8] |= 1U << (index % 8);
			mtx_unlock(&d->lock);
		}
		regmgr_domain_drop(d);
	}
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}
