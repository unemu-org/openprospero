/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis adapters: system calls whose number is FreeBSD's but whose
 * arguments the personality checks before calling the FreeBSD code.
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

/* FreeBSD's mmap(2) protection and flag bits, the only ones passed on. */
#define	ORBIS_PROT_KNOWN	(PROT_READ | PROT_WRITE | PROT_EXEC)
#define	ORBIS_MAP_KNOWN		(MAP_SHARED | MAP_PRIVATE | MAP_FIXED |	\
	MAP_HASSEMAPHORE | MAP_STACK | MAP_NOSYNC | MAP_ANON | MAP_GUARD |	\
	MAP_EXCL | MAP_NOCORE | MAP_PREFAULT_READ | MAP_32BIT |		\
	MAP_ALIGNMENT_MASK)

/*
 * 477 mmap. The number and arity are FreeBSD's (orbdata: export mmap,
 * BPE9s9vQQXo, reaches 477 with six arguments). Sony's own prot and flag
 * bits (GPU access, direct memory) are not implemented: they are logged
 * and fail with EINVAL instead of being dropped (chapter 03: missing is an
 * error). Which value the console returns for them is not measured.
 */
int
sys_orbis_mmap(struct thread *td, struct orbis_mmap_args *uap)
{
	struct mmap_req mr;

	if ((uap->prot & ~ORBIS_PROT_KNOWN) != 0 ||
	    (uap->flags & ~ORBIS_MAP_KNOWN) != 0) {
		sce_unsupported(td, "mmap", "prot %#x flags %#x",
		    uap->prot, uap->flags);
		return (EINVAL);
	}
	mr = (struct mmap_req){
		.mr_hint = (uintptr_t)uap->addr,
		.mr_len = uap->len,
		.mr_prot = uap->prot,
		.mr_flags = uap->flags,
		.mr_fd = uap->fd,
		.mr_pos = uap->pos,
	};
	return (kern_mmap(td, &mr));
}

/* 601 mdbg_service: Sony's own call, implemented in sys/compat/sce. */
int
sys_orbis_mdbg_service(struct thread *td, struct orbis_mdbg_service_args *uap)
{
	return (sce_mdbg_service(td, uap->op, uap->arg1, uap->arg2));
}
