/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Sony shm backing extents at 16 KiB granularity. See t2-ajm-boot.md (r91).
 * ASSUMED policy: expose the rounded shm extent to fstat as well. Regular
 * files and native callers retain native byte lengths. No path-name tests.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/capsicum.h>
#include <sys/file.h>
#include <sys/filedesc.h>
#include <sys/mman.h>
#include <sys/proc.h>
#include <security/audit/audit.h>
#include <compat/sce/sce.h>
#include <compat/orbis/orbis_proto.h>

int
sys_orbis_ftruncate(struct thread *td, struct orbis_ftruncate_args *uap)
{
	struct file *fp;
	off_t length = uap->length;
	int error;

	/* Match kern_ftruncate's order, rights, selected file and FWRITE error. */
	AUDIT_ARG_FD(uap->fd);
	if (length < 0)
		return (EINVAL);
	error = fget(td, uap->fd, &cap_ftruncate_rights, &fp);
	if (error != 0)
		return (error);
	AUDIT_ARG_FILE(td->td_proc, fp);
	if ((fp->f_flag & FWRITE) == 0)
		error = EINVAL;
	else {
		if (fp->f_type == DTYPE_SHM && !shm_largepage(fp->f_data)) {
			if (length > OFF_MAX - SCE_PAGE_MASK) {
				fdrop(fp, td);
				return (EFBIG);
			}
			length = roundup2(length, SCE_PAGE_SIZE);
		}
		error = fo_truncate(fp, length, td->td_ucred, td);
	}
	fdrop(fp, td);
	return (error);
}
