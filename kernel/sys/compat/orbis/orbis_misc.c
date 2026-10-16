/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis entry points whose implementation is shared in sys/compat/sce
 * (mmap, munmap, mprotect and sysctl moved to sce_vm.c in S07).
 * Records: contracts/orbis/syscalls.toml.
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/mman.h>
#include <sys/proc.h>
#include <sys/syscallsubr.h>
#include <sys/sysent.h>
#include <sys/sysproto.h>

#include <compat/sce/sce.h>
#include <compat/orbis/orbis_proto.h>

int	sce_mdbg_service(struct thread *td, int op, const void *arg1,
	    const void *arg2);

/* 601 mdbg_service: Sony's own call, implemented in sys/compat/sce. */
int
sys_orbis_mdbg_service(struct thread *td, struct orbis_mdbg_service_args *uap)
{
	return (sce_mdbg_service(td, uap->op, uap->arg1, uap->arg2));
}
