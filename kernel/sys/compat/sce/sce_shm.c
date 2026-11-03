/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis shm_open flags and backing extents at 16 KiB granularity.
 * See t6-celeste-boot.md Blocker 5 and t2-ajm-boot.md (r91).
 * ASSUMED policy: expose the rounded shm extent to fstat as well. Regular
 * files and native callers retain native byte lengths. No path-name tests.
 * Contradicted for one case: retail fstat after ftruncate(0x1000) reports
 * 4096 (tests/experiments/t6_shm_flag.expected); bead op-q8o.13.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/capsicum.h>
#include <sys/file.h>
#include <sys/filedesc.h>
#include <sys/mman.h>
#include <sys/proc.h>
#include <sys/sysproto.h>
#include <security/audit/audit.h>
#include <compat/sce/sce.h>
#include <compat/orbis/orbis_proto.h>

/*
 * MEASURED PS4 11.00 title: tests/experiments/t6_shm_flag.expected.
 * The meaning of 0x200000 is unknown; it has no observable effect in the
 * measured create/reopen, missing-name and O_EXCL cases and is not kept in
 * F_GETFL. Clear only this bit, retaining COMPAT12's checks and errors.
 * Only the Orbis sysent calls this adapter; native processes are unchanged.
 */
int
sys_orbis_shm_open(struct thread *td, struct orbis_shm_open_args *uap)
{
#ifdef COMPAT_FREEBSD12
	struct freebsd12_shm_open_args ap = {
		.path = uap->path,
		.flags = uap->flags & ~0x200000,
		.mode = uap->mode,
	};

	return (freebsd12_shm_open(td, &ap));
#else
#error "Orbis 482 forwards to freebsd12_shm_open; options COMPAT_FREEBSD12 is required"
#endif
}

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
