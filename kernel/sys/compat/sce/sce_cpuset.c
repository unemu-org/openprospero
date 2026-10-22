/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis cpusets (op-mol.15): exec from the dedicated jail root gets a named
 * child, exactly as cpuset(2) creates and attaches one. An existing child
 * is retained, including administrator assignments and sets assigned by 485.
 * Native set IDs remain opaque handles: 486's output is 485/487/488's input.
 * Retail system ID 2 is not a constant in the measured SysCore call path.
 * No privilege override, root-set modification, registry or holding daemon.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/cpuset.h>
#include <sys/jail.h>
#include <sys/proc.h>
#include <sys/smp.h>
#include <sys/syscallsubr.h>
#include <sys/sysproto.h>

#include <compat/orbis/orbis_proto.h>
#include <compat/sce/sce_cpuset.h>

/* Called single-threaded by exec, after mapping the new stack and before
 * copying out arguments. scratch is in that NEW stack, not a kernel pointer
 * passed to copyout. Never touch the old image's memory to create a set.
 * Native cpuset references own the complete fork/exec/exit lifetime. */
int
sce_cpuset_exec(struct thread *td, uintptr_t scratch)
{
	struct cpuset_args args;
	struct cpuset *set;
	struct proc *p;
	struct thread *ttd;
	int error;
	bool child;

	if (!jailed(td->td_ucred))
		return (EPERM);
	error = cpuset_which(CPU_WHICH_CPUSET, -1, &p, &ttd, &set);
	if (error != 0)
		return (error);
	/*
	 * A set other than the jail root is kept, including one an administrator
	 * assigned; the Sony image then shares it, so its 488 on that set also
	 * changes the other members' affinity (docs/research/t2-cpuset.md).
	 */
	child = set != td->td_ucred->cr_prison->pr_cpuset;
	cpuset_rel(set);
	if (child)
		return (0);
	args.setid = (cpusetid_t *)scratch;
	return (sys_cpuset(td, &args));
}

/* The native sized-mask copy rules, including nonzero excess bits. Copy
 * before resolving IDs or clipping so a bad user pointer remains EFAULT. */
static int
sce_cpuset_copyin(const cpuset_t *user, cpuset_t *mask, size_t size)
{
	const char *extra;
	size_t i;
	int error;
	int byte;

	CPU_ZERO(mask);
	error = copyin(user, mask, MIN(size, sizeof(*mask)));
	if (error != 0)
		return (error);
	extra = (const char *)user;
	for (i = sizeof(*mask); i < size; i++) {
		byte = fubyte(extra + i);
		if (byte == -1)
			return (EFAULT);
		if (byte != 0)
			return (EINVAL);
	}
	return (0);
}

int
sys_orbis_cpuset_setaffinity(struct thread *td,
    struct orbis_cpuset_setaffinity_args *uap)
{
	cpuset_t mask, current;
	int error;

	error = sce_cpuset_copyin(uap->mask, &mask, uap->cpusetsize);
	if (error != 0)
		return (error);
	/* Keep native capability, empty-input, invalid-selector and IRQ
	 * privilege errors. The jail cannot program interrupt affinity. */
	if (CPU_EMPTY(&mask) || uap->level < CPU_LEVEL_ROOT ||
	    uap->level > CPU_LEVEL_WHICH ||
	    (uap->which != CPU_WHICH_PID && uap->which != CPU_WHICH_TID &&
	    uap->which != CPU_WHICH_TIDPID && uap->which != CPU_WHICH_CPUSET &&
	    uap->which != CPU_WHICH_JAIL))
		return (kern_cpuset_setaffinity(td, uap->level, uap->which,
		    uap->id, &mask));
	/* Resolve through native visibility/cansched checks BEFORE clipping:
	 * an unknown set must stay ESRCH even when its requested mask would
	 * clip to empty. No mutation takes place in this getter. */
	CPU_ZERO(&current);
	error = kern_cpuset_getaffinity(td, uap->level, uap->which, uap->id,
	    sizeof(current), &current);
	if (error != 0)
		return (error);
	/* The credential pins the prison's root. These are the same mask
	 * snapshots native cpuset uses; concurrent administrative changes
	 * are checked again by the native setter. An empty intersection
	 * gets EDEADLK, never a made-up CPU or a success fallback. */
	CPU_AND(&mask, &mask, &td->td_ucred->cr_prison->pr_cpuset->cs_mask);
	CPU_AND(&mask, &mask, &all_cpus);
	return (kern_cpuset_setaffinity(td, uap->level, uap->which, uap->id,
	    &mask));
}
