/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Process-local named object bookkeeping, not the mutex implementation.
 * Limits and ID allocation are ASSUMED; docs/research/m3-namedobj.md.
 */
#ifndef _COMPAT_SCE_SCE_NAMEDOBJ_H_
#define	_COMPAT_SCE_SCE_NAMEDOBJ_H_

#define	SCE_NAMEDOBJ_MAX		1024
/* libkernel 11.00 mutex destruction extracts only the low 16 ID bits. */
#define	SCE_NAMEDOBJ_ID_MAX	0xffff
/* Includes the terminating NUL. */
#define	SCE_NAMEDOBJ_NAME_MAX	256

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
	TAILQ_HEAD(, sce_namedobj) objects;
	u_int		count;
};

void	sce_namedobj_init(struct sce_namedobj_table *table);
void	sce_namedobj_destroy(struct sce_namedobj_table *table);
#endif

#endif /* !_COMPAT_SCE_SCE_NAMEDOBJ_H_ */
