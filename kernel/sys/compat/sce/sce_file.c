/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * S29.2: image preallocation on the caller's writable regular file.
 */
#include "opt_capsicum.h"
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/capsicum.h>
#include <sys/fcntl.h>
#include <sys/file.h>
#include <sys/filedesc.h>
#include <sys/lock.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/vnode.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_file.h>

int
sce_file_allocate(struct thread *td, int fd, void *user_arg)
{
	struct sce_file_allocate_args arg;
	struct filedesc *fdp;
	struct file *fp;
	int error;

	if (sce_exec_sysvec == NULL || td->td_proc->p_sysent != sce_exec_sysvec)
		return (EPERM);
	error = copyin(user_arg, &arg, sizeof(arg));
	if (error != 0)
		return (error);
	/* READ (F 0x23a60, SC 0xb28aa): +0x08 is 0, +0x10 is ShellCore's flag
	 * word, 0x80 or 0 by a registry setting, and +0x18 is -2. Both flag values
	 * preallocate (ASSUMED: the flag's meaning is unknown). Reject others. */
	if (arg.reserved != 0 || (arg.flags != 0 &&
	    arg.flags != SCE_FILE_ALLOCATE_FLAG) || arg.sentinel2 != -2 ||
	    arg.length == 0 || arg.length > OFF_MAX)
		return (EINVAL);

	/* Take one reference under the descriptor lock: ioctl restrictions and
	 * allocation rights must describe the same file, even across close/reuse.
	 * Release the descriptor lock before entering the filesystem. */
	fdp = td->td_proc->p_fd;
	FILEDESC_SLOCK(fdp);
	error = fget_cap_noref(fdp, fd, &cap_pwrite_rights, &fp, NULL);
#ifdef CAPABILITIES
	if (error == 0)
		error = cap_ioctl_check(fdp, fd, SCE_FILE_ALLOCATE);
#endif
	if (error == 0 && !fhold(fp))
		error = EBADF;
	FILEDESC_SUNLOCK(fdp);
	if (error != 0)
		return (error);
	if ((fp->f_flag & FWRITE) == 0)
		error = EBADF;
	else if (fp->f_type != DTYPE_VNODE || fp->f_vnode->v_type != VREG)
		error = ENODEV;
	else
		/* The native posix_fallocate vnode path handles write suspension,
		 * vnode locking, MAC checks and VOP_ALLOCATE iteration. */
		error = fo_fallocate(fp, 0, (off_t)arg.length, td);
	fdrop(fp, td);
	if (error == 0)
		error = copyout(&arg, user_arg, sizeof(arg));
	return (error);
}
