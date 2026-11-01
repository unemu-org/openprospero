/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis /dev/pfsctldev, op-hdt.39. READ ABI, ASSUMED validation:
 * docs/research/s29-mkfs.md; ADR-016 decision 2.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/kernel.h>
#include <sys/fcntl.h>
#include <sys/malloc.h>
#include <sys/mount.h>
#include <sys/namei.h>
#include <sys/vnode.h>
#include <sys/ioccom.h>
#include <sys/proc.h>
#include <sys/sysent.h>
#include <sys/uio.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_pfsctl.h>
#include <compat/sce/sce_ufs_mkfs.h>

/* Start of the handlers (host tests compile production code below). */
static struct cdev *sce_pfsctl_dev;
static u_int sce_pfsctl_refs;

static bool
sce_pfsctl_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
sce_pfsctl_busy(void)
{
	return (atomic_load_acq_int(&sce_pfsctl_refs) != 0);
}

static void
sce_pfsctl_file_free(void *data __unused)
{
	atomic_subtract_rel_int(&sce_pfsctl_refs, 1);
}

static int
sce_pfsctl_open(struct cdev *dev, int flags, int fmt __unused,
    struct thread *td)
{
	int error;

	if (!sce_pfsctl_orbis(td))
		return (EPERM);
	if ((flags & (FREAD | FWRITE)) != FREAD)
		return (EINVAL);
	/* Also hold the destructor text across an exec into native sysent. */
	atomic_add_acq_int(&sce_pfsctl_refs, 1);
	error = devfs_set_cdevpriv(dev, sce_pfsctl_file_free);
	if (error != 0)
		sce_pfsctl_file_free(dev);
	return (error);
}

static int
sce_pfsctl_shape(const struct sce_pfs_format *a)
{
	static const uint8_t options[8] = { 1, 0, 1, 1, 1, 0, 0, 0 };

	/* ASSUMED strict ShellCore shape; opt +0x6e is READ zero there.
	 * The key is opaque and deliberately has no effect on the UFS image. */
	if (a->zero0 != 0 || a->rounded != 0 || a->zero18 != 0 ||
	    a->zero20 != 0 || a->zero28 != 0 || a->field400 != 0x400 ||
	    a->zero34 != 0 || a->blocksize != 0x8000 || a->one3c != 1 ||
	    a->three40 != 3 || a->one44 != 1 || a->length == 0 ||
	    a->length > OFF_MAX || a->length % a->blocksize != 0 ||
	    memcmp(a->options, options, sizeof(options)) != 0)
		return (EINVAL);
	return (0);
}

static int
sce_pfsctl_format(struct thread *td, const struct sce_pfs_format *a)
{
	struct nameidata nd;
	struct mount *mp;
	struct vnode *vp;
	char *path;
	int error, close_error, mode;

	path = malloc(MAXPATHLEN, M_TEMP, M_WAITOK);
	error = copyinstr((void *)(uintptr_t)a->path, path, MAXPATHLEN, NULL);
	if (error != 0)
		goto out;
	/* vn_open resolves inside the caller's namespace and checks write
	 * access with its actual credentials; no creation or truncation. */
	NDINIT(&nd, LOOKUP, FOLLOW, UIO_SYSSPACE, path);
	mode = FWRITE;
	error = vn_open(&nd, &mode, 0, NULL);
	if (error != 0)
		goto out;
	NDFREE_PNBUF(&nd);
	vp = nd.ni_vp;
	/* Mount suspension may sleep; never wait with a locked vnode. */
	VOP_UNLOCK(vp);
	error = vn_start_write(vp, &mp, V_WAIT | V_PCATCH);
	if (error == 0) {
		vn_lock(vp, LK_EXCLUSIVE | LK_RETRY);
		/* Refuse active md backing images and executable text. */
		if ((vp->v_vflag & VV_MD) != 0 || VOP_IS_TEXT(vp))
			error = EBUSY;
		else
			error = sce_ufs_mkfs(vp, a->length, td);
		VOP_UNLOCK(vp);
		vn_finished_write(mp);
	}
	close_error = vn_close(vp, mode, td->td_ucred, td);
	if (error == 0)
		error = close_error;
out:
	free(path, M_TEMP);
	return (error);
}

static int
sce_pfsctl_ioctl(struct cdev *dev __unused, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	int error;

	if (!sce_pfsctl_orbis(td))
		return (EPERM);
	if (cmd != SCE_PFS_FORMAT) {
		sce_unsupported(td, "pfsctldev", "ioctl %#lx size %lu: "
		    "unsupported, ENOTTY", cmd, (u_long)IOCPARM_LEN(cmd));
		return (ENOTTY);
	}
	error = sce_pfsctl_shape((void *)data);
	return (error != 0 ? error : sce_pfsctl_format(td, (void *)data));
}

static int
sce_pfsctl_read(struct cdev *dev __unused, struct uio *uio, int flags __unused)
{
	if (!sce_pfsctl_orbis(uio->uio_td))
		return (EPERM);
	sce_unsupported(uio->uio_td, "pfsctldev", "read: unsupported, ENODEV");
	return (ENODEV); /* ASSUMED: no stream interface was READ. */
}

static int
sce_pfsctl_write(struct cdev *dev __unused, struct uio *uio, int flags __unused)
{
	if (!sce_pfsctl_orbis(uio->uio_td))
		return (EPERM);
	sce_unsupported(uio->uio_td, "pfsctldev", "write: unsupported, ENOTTY");
	return (ENOTTY); /* ASSUMED: no stream interface was READ. */
}

static struct cdevsw sce_pfsctl_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_pfsctldev",
	.d_open = sce_pfsctl_open,
	.d_read = sce_pfsctl_read,
	.d_write = sce_pfsctl_write,
	.d_ioctl = sce_pfsctl_ioctl,
};

int
sce_pfsctl_load(void)
{
	struct make_dev_args args;

	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
	args.mda_devsw = &sce_pfsctl_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	/* ASSUMED mode; READ open flags zero (O_RDONLY). */
	args.mda_mode = 0444;
	return (make_dev_s(&args, &sce_pfsctl_dev, "pfsctldev"));
}

void
sce_pfsctl_unload(void)
{
	KASSERT(!sce_pfsctl_busy(), ("pfsctldev unload with live descriptors"));
	if (sce_pfsctl_dev != NULL) {
		destroy_dev(sce_pfsctl_dev);
		sce_pfsctl_dev = NULL;
	}
}
/* End of the handlers. */
