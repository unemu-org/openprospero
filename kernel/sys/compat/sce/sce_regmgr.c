/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * 532: immutable read-only policy, op-mol.26. Evidence and assumptions are
 * recorded in docs/research/t2-regmgr.md, "Kernel step 1". No file I/O,
 * allocation, mutable registry state, or per-jail state.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/proc.h>
#include <sys/syslog.h>
#include <machine/atomic.h>

#include <compat/sce/sce.h>
#include <compat/orbis/orbis_proto.h>
#include <compat/sce/sce_regmgr.h>
#include <compat/sce/sce_regmgr_policy.h>

/* Start of handlers (host tests supply copyin/copyout/atomic doubles). */
static volatile u_int regmgr_logged[3];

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
regmgr_read(uint32_t id, u_int type, bool initial, void *value, size_t len)
{
	const struct sce_regmgr_policy *key;
	const unsigned char *data;
	uint32_t special;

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
	return (copyout(data, value, key->size) == 0 ? 0 : SCE_REGMGR_COPYOUT);
}

static uint32_t
regmgr_nonsys_str(struct orbis_regmgr_call_args *uap)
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
	return (regmgr_read(0x19800000, 1, false,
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
	uint32_t status;
	int error;

	/* Check the result channel first, before changing a value buffer. A
	 * fault on the final status copy still returns EFAULT (ASSUMED). */
	error = copyin(uap->result, &status, sizeof(status));
	if (error != 0)
		return (error);
	switch (uap->op) {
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
		status = regmgr_read((uint32_t)uap->id,
		    uap->op / 2 - 1, false, uap->value, uap->len);
		break;
	case 7:
	case 8:
	case 9:
		status = regmgr_read((uint32_t)uap->id,
		    uap->op - 7, true, uap->value, uap->len);
		break;
	case 0x19:
		regmgr_log(td, uap->op, "unmapped integer token: PRM_REGID/PRM_HASH");
		status = regmgr_nonsys_int(uap);
		break;
	case 0x1b:
		status = regmgr_nonsys_str(uap);
		break;
	/* Preserve previous boot failure for r40's unsupported operations,
	 * plus GetVersion on libkernel's start path. No effect is simulated. */
	case 0:
	case 1:
	case 5:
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
	if (error == 0)
		td->td_retval[0] = 0;
	return (error);
}
