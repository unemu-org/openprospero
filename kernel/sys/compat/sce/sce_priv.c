/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Privileges a Sony process must not reach through calls that are live in
 * its table (op-5xv.8, docs/research/m1-privileged.md). Sony processes run
 * as whatever user starts them, root in the lab, so FreeBSD's own priv(9)
 * checks pass for them. This adapter closes one of the two live paths
 * measured; the other, sysctl writes through 202, is a known gap (op-s98.11,
 * owner decision 2026-10-19):
 *
 *  - 165 sysarch: only the operations Sony userspace reaches. orbdata shows
 *    one: libkernel's amd64_set_fsbase passes AMD64_SET_FSBASE (0x81); the
 *    get is its read-only pair. I386_SET_IOPERM fails EPERM (it would
 *    grant I/O port access); every other operation fails EINVAL, as an
 *    unknown one does in FreeBSD.
 *
 * Calls that are not live are withheld in the contract instead
 * (contracts/orbis/syscalls.toml `withheld`). If a third live call turns
 * out to reach a privilege, a mac_priv_check hook becomes the candidate
 * (one place instead of one adapter per call).
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/proc.h>
#include <sys/sysproto.h>

#include <machine/sysarch.h>

#include <compat/sce/sce.h>
#include <compat/orbis/orbis_proto.h>

/* 165 sysarch(op, parms): see above. */
_Static_assert(sizeof(struct orbis_sysarch_args) == sizeof(struct sysarch_args),
    "orbis_sysarch_args is sysarch_args");

int
sys_orbis_sysarch(struct thread *td, struct orbis_sysarch_args *uap)
{
	switch (uap->op) {
	case AMD64_GET_FSBASE:
	case AMD64_SET_FSBASE:
		return (sysarch(td, (struct sysarch_args *)uap));
	case I386_SET_IOPERM:
		sce_unsupported(td, "sysarch", "op %d (I/O ports): EPERM",
		    uap->op);
		return (EPERM);
	default:
		sce_unsupported(td, "sysarch", "op %d", uap->op);
		return (EINVAL);
	}
}
