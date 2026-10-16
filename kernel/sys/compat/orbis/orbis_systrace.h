/*
 * Glue for the systrace_orbis DTrace provider module.
 *
 * sys/cddl/dev/systrace/systrace.c is compiled with
 * -DSYSTRACE_ABI_HEADER="<compat/orbis/orbis_systrace.h>" and includes
 * this header in place of its built-in per-ABI blocks.
 */
#ifndef _COMPAT_ORBIS_ORBIS_SYSTRACE_H_
#define	_COMPAT_ORBIS_ORBIS_SYSTRACE_H_

#include <compat/orbis/orbis_proto.h>
#include <compat/orbis/orbis_syscall.h>
#include <compat/orbis/orbis_systrace_args.c>

extern struct sysent orbis_sysent[];
extern const char *orbis_syscallnames[];

#define	MODNAME			"orbis"
#define	MAXSYSCALL		ORBIS_SYS_MAXSYSCALL
#define	SYSCALLNAMES		orbis_syscallnames
#define	SYSENT			orbis_sysent
#define	SYSTRACE_ABI_MODULE	systrace_orbis
#define	SYSTRACE_ABI_DEPEND	orbis

#endif /* !_COMPAT_ORBIS_ORBIS_SYSTRACE_H_ */
