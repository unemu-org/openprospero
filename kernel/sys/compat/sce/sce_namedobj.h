/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Process-local named object bookkeeping, not the mutex implementation.
 * Limits are MEASURED; ID allocation is ASSUMED.
 * Evidence: docs/research/t2-namedobj-limit.md.
 */
#ifndef _COMPAT_SCE_SCE_NAMEDOBJ_H_
#define	_COMPAT_SCE_SCE_NAMEDOBJ_H_

/* libkernel 11.00 mutex destruction extracts only the low 16 ID bits. */
#define	SCE_NAMEDOBJ_ID_MAX	0xffff
/* MEASURED PS4 11.00: per-process live capacity, EAGAIN when full. */
#define	SCE_NAMEDOBJ_MAX		4096
/* MEASURED: 31 name bytes accepted, 32 rejected; includes terminating NUL. */
#define	SCE_NAMEDOBJ_NAME_MAX	32

#ifdef _KERNEL
#include <sys/queue.h>

struct sce_namedobj {
	TAILQ_ENTRY(sce_namedobj) link;
	uintptr_t	object;		/* opaque user value; never dereferenced */
	int		id;
	int		type;
	char		name[SCE_NAMEDOBJ_NAME_MAX];
};

/* Protected by sce_proc.lock; sorted by ID, reusing the lowest free ID. */
struct sce_namedobj_table {
	TAILQ_HEAD(sce_namedobj_head, sce_namedobj) objects;
	u_int		count;
	u_int		pending;	/* reserved slots for sleeping allocations */
};

void	sce_namedobj_init(struct sce_namedobj_table *table);
void	sce_namedobj_destroy(struct sce_namedobj_table *table);
#endif

#endif /* !_COMPAT_SCE_SCE_NAMEDOBJ_H_ */
