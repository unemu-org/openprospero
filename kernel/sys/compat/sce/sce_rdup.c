/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis 603: pull a descriptor from a process into the caller's table.
 * READ caller evidence and ASSUMED policy: docs/research/t2-rdup.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/capsicum.h>
#include <sys/fcntl.h>
#include <sys/file.h>
#include <sys/filedesc.h>
#include <sys/imgact.h>
#include <sys/lock.h>
#include <sys/proc.h>
#include <sys/ucred.h>

#include <compat/orbis/orbis_proto.h>
#include <compat/sce/sce.h>

static int sce_rdup(struct thread *td, struct orbis_rdup_args *uap);

int
sys_orbis_rdup(struct thread *td, struct orbis_rdup_args *uap)
{
	int error;

	error = sce_rdup(td, uap);
	if (error != 0)
		sce_rdup_log_failure(td, uap->pid, uap->fd, error);
	return (error);
}

static int
sce_rdup(struct thread *td, struct orbis_rdup_args *uap)
{
	struct filecaps fcaps;
	struct file *fp;
	struct proc *p;
	uint8_t fd_flags;
	int error, fd, flags;

	/* No special self/group selectors, and never interpret a PID as a TID. */
	if (uap->pid <= 0)
		return (ESRCH);
	error = pget(uap->pid, PGET_NOTWEXIT | PGET_NOTID, &p);
	if (error != 0)
		return (error);
	if (p->p_ucred->cr_prison != td->td_ucred->cr_prison) {
		PROC_UNLOCK(p);
		return (ESRCH);
	}
	/* pget returns locked. Hold exit off, and stabilize credentials against
	 * exec just as kern_pddupfd does. block_wait can drop the process lock,
	 * so check exit and jail membership after it returns. */
	_PHOLD(p);
	execve_block_wait(td, p);
	if ((p->p_flag & P_WEXIT) != 0)
		error = ESRCH;
	else if (p->p_ucred->cr_prison != td->td_ucred->cr_prison)
		error = ESRCH;
	else
		error = p_candebug(td, p);
	if (error == 0) {
		/* Never acquire the sleeping filedesc lock with PROC_LOCK held,
		 * nor nest the source and destination filedesc locks. */
		PROC_UNLOCK(p);
		error = fget_remote(td, p, uap->fd, &fcaps, &fd_flags, &fp);
		if (error == 0) {
			if ((fp->f_ops->fo_flags & DFLAG_PASSABLE) == 0)
				error = EOPNOTSUPP;
			else {
				/* dup-style: clear CLOEXEC/CLOFORK, keep capability
				 * restrictions and resolve-beneath protection. */
				flags = (fd_flags & FD_RESOLVE_BENEATH) != 0 ?
				    O_RESOLVE_BENEATH : 0;
				error = finstall(td, fp, &fd, flags, &fcaps);
			}
			/* finstall takes its own reference and moves caps on success. */
			fdrop(fp, td);
			filecaps_free(&fcaps);
			if (error == 0)
				td->td_retval[0] = fd;
		}
		PROC_LOCK(p);
	}
	execve_unblock(td, p);
	_PRELE(p);
	PROC_UNLOCK(p);
	return (error);
}
