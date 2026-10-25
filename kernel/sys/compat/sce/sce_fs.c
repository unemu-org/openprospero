/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis 395: 472-byte FreeBSD-11 statfs ABI, not stable/15's 2344 bytes.
 * READ: fs_cleaner 11.00 strides 0x1d8, type at 0x118, mount at 0x180.
 * See docs/research/t2-sdkver-fscleaner.md. Do not use the COMPAT11 helper:
 * it divides capacity by sizeof(ostatfs), then copies freebsd11_statfs.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/malloc.h>
#include <sys/mount.h>
#include <sys/proc.h>
#include <sys/syscallsubr.h>
#include <sys/uio.h>

#include <compat/orbis/orbis_proto.h>

_Static_assert(sizeof(struct freebsd11_statfs) == 472, "Orbis statfs stride");
_Static_assert(offsetof(struct freebsd11_statfs, f_fstypename) == 280,
    "Orbis statfs type");
_Static_assert(offsetof(struct freebsd11_statfs, f_mntonname) == 384,
    "Orbis statfs mount path");

static void
sce_statfs_convert(const struct statfs *src, struct freebsd11_statfs *dst)
{
	bzero(dst, sizeof(*dst));
	dst->f_version = FREEBSD11_STATFS_VERSION;
	dst->f_type = src->f_type;
	dst->f_flags = src->f_flags;
	dst->f_bsize = src->f_bsize;
	dst->f_iosize = src->f_iosize;
	dst->f_blocks = src->f_blocks;
	dst->f_bfree = src->f_bfree;
	dst->f_bavail = src->f_bavail;
	dst->f_files = src->f_files;
	dst->f_ffree = src->f_ffree;
	dst->f_syncwrites = src->f_syncwrites;
	dst->f_asyncwrites = src->f_asyncwrites;
	dst->f_syncreads = src->f_syncreads;
	dst->f_asyncreads = src->f_asyncreads;
	dst->f_namemax = src->f_namemax;
	dst->f_owner = src->f_owner;
	dst->f_fsid = src->f_fsid;
	strlcpy(dst->f_fstypename, src->f_fstypename, sizeof(dst->f_fstypename));
	strlcpy(dst->f_mntfromname, src->f_mntfromname, sizeof(dst->f_mntfromname));
	strlcpy(dst->f_mntonname, src->f_mntonname, sizeof(dst->f_mntonname));
}

int
sys_orbis_getfsstat(struct thread *td, struct orbis_getfsstat_args *uap)
{
	struct freebsd11_statfs out;
	struct statfs *buf = NULL;
	size_t capacity, count = 0, size, i;
	int error;

	if (uap->bufsize < 0)
		return (EINVAL);
	capacity = uap->buf != NULL ? uap->bufsize / sizeof(out) : 0;
	if (capacity > SIZE_MAX / sizeof(*buf))
		return (EINVAL);
	size = capacity * sizeof(*buf);
	/* Native filtering includes prison_canseemount, MAC, fsid privileges,
	 * and prison_enforce_statfs path rewriting. No host mount walk here. */
	error = kern_getfsstat(td, &buf, size, &count, UIO_SYSSPACE, uap->mode);
	if (error == 0) {
		if (uap->buf != NULL)
			count = MIN(count, capacity);
		for (i = 0; uap->buf != NULL && i < count; i++) {
			sce_statfs_convert(&buf[i], &out);
			error = copyout(&out, &uap->buf[i], sizeof(out));
			if (error != 0)
				break;
		}
		if (error == 0)
			td->td_retval[0] = count;
	}
	free(buf, M_STATFS);
	return (error);
}
