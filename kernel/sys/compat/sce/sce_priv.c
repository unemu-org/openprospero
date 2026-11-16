/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * 165 sysarch for Sony processes (op-5xv.8, docs/research/m1-privileged.md):
 * only the operations Sony userspace reaches. orbdata shows one: libkernel's
 * amd64_set_fsbase passes AMD64_SET_FSBASE (0x81); the get is its read-only
 * pair. I386_SET_IOPERM fails EPERM; every other operation fails EINVAL, as an
 * unknown one does in FreeBSD.
 *
 * Privileges are not this file's job any more. Since op-gf6.24 (owner
 * decision 2026-10-21, docs/research/m3-sony-jail.md) a Sony image runs only
 * inside a jail (imgact_sce refuses it in prison0), and the jail limits the
 * live paths to privileges: prison_priv_check denies PRIV_IO, so
 * I386_SET_IOPERM would fail EPERM without this adapter too. The adapter
 * stays because the operation list is part of the 165 contract (an `adapter`
 * record), not because of the privilege; no MAC hook and no further
 * per-call privilege adapters are planned.
 *
 * Calls that are not live are withheld in the contract instead
 * (contracts/orbis/syscalls.toml `withheld`).
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/proc.h>
#include <sys/sysproto.h>

#include <machine/sysarch.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_xi.h>
#include <compat/orbis/orbis_proto.h>

#if defined(SCE_HOST_AMD64)
_Static_assert(SCE_SYSARCH_SET_IOPERM == I386_SET_IOPERM &&
    SCE_SYSARCH_GET_FSBASE == AMD64_GET_FSBASE &&
    SCE_SYSARCH_SET_FSBASE == AMD64_SET_FSBASE,
    "guest sysarch operations are amd64's");
#endif

/* 165 sysarch(op, parms): see above. */
_Static_assert(sizeof(struct orbis_sysarch_args) == sizeof(struct sysarch_args),
    "orbis_sysarch_args is sysarch_args");

int
sys_orbis_sysarch(struct thread *td, struct orbis_sysarch_args *uap)
{
	switch (uap->op) {
	case SCE_SYSARCH_GET_FSBASE:
	case SCE_SYSARCH_SET_FSBASE:
		if (sce_xi_translated(td->td_proc))
			return (sce_xi_sysarch_fsbase(td, uap->op, uap->parms));
#if defined(SCE_HOST_AMD64)
		return (sysarch(td, (struct sysarch_args *)uap));
#elif defined(__aarch64__)
		/* arm64 has no untranslated x86 execution. */
		sce_unsupported(td, "sysarch", "op %d (native x86 FS base on arm64): ENOSYS",
		    uap->op);
		return (ENOSYS);
#else
#error "sce_priv.c: unsupported architecture"
#endif
	case SCE_SYSARCH_SET_IOPERM:
		sce_unsupported(td, "sysarch", "op %d (I/O ports): EPERM",
		    uap->op);
		return (EPERM);
	default:
		sce_unsupported(td, "sysarch", "op %d", uap->op);
		return (EINVAL);
	}
}
