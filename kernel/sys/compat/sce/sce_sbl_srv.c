/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis /dev/sbl_srv, op-hdt.36. READ ABI, ASSUMED VM policy:
 * docs/research/s29-sbl-srv.md; ADR-016 decisions 1, 3 and 8.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/kernel.h>
#include <sys/ioccom.h>
#include <sys/proc.h>
#include <sys/sysent.h>
#include <sys/uio.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_sbl_srv.h>

/* Start of the handlers (host tests compile production code below). */
static struct cdev *sce_sbl_srv_dev;
static u_int sce_sbl_srv_refs;

static bool
sce_sbl_srv_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
sce_sbl_srv_busy(void)
{
	return (atomic_load_acq_int(&sce_sbl_srv_refs) != 0);
}

static void
sce_sbl_srv_file_free(void *data __unused)
{
	atomic_subtract_rel_int(&sce_sbl_srv_refs, 1);
}

static int
sce_sbl_srv_open(struct cdev *dev, int flags __unused, int fmt __unused,
    struct thread *td)
{
	int error;

	if (!sce_sbl_srv_orbis(td))
		return (EPERM);
	/* Also hold the destructor text across an exec into native sysent. */
	atomic_add_acq_int(&sce_sbl_srv_refs, 1);
	error = devfs_set_cdevpriv(dev, sce_sbl_srv_file_free);
	if (error != 0)
		sce_sbl_srv_file_free(dev);
	return (error);
}

static int
sce_sbl_srv_ioctl(struct cdev *dev __unused, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	struct sce_sbl_save_request *save;
	struct sce_sbl_keystone_request *keystone;
	size_t i;

	if (!sce_sbl_srv_orbis(td))
		return (EPERM);
	/* Dispatch on direction, size and identity. Native sys_ioctl provides
	 * the kernel buffer and handles copyin/copyout; no nested pointers. */
	switch (cmd) {
	case SCE_SBL_SAVE_GENERATE:
		save = (void *)data;
		memset(save, 0, sizeof(*save));
		memcpy(save->record.tag, SCE_SBL_SAVE_TAG,
		    sizeof(save->record.tag));
		arc4random_buf(save->record.key, sizeof(save->record.key));
		return (0);
	case SCE_SBL_SAVE_CONVERT:
		save = (void *)data;
		/* Validate the entire VM format before changing any output. The
		 * record carries its own key; there is no kernel key registry. */
		if (memcmp(save->record.tag, SCE_SBL_SAVE_TAG,
		    sizeof(save->record.tag)) != 0)
			return (EINVAL);
		for (i = 0; i < sizeof(save->record.reserved); i++)
			if (save->record.reserved[i] != 0)
				return (EINVAL);
		memcpy(save->key, save->record.key, sizeof(save->key));
		save->status = 0;
		return (0);
	case SCE_SBL_KEYSTONE_VERIFY:
	case SCE_SBL_KEYSTONE_VERIFY2:
		/* ADR-016 decision 8: no inspection of keystone contents. */
		keystone = (void *)data;
		keystone->status = 0;
		return (0);
	default:
		sce_unsupported(td, "sbl_srv", "ioctl %#lx size %lu: "
		    "unsupported, ENOTTY", cmd, (u_long)IOCPARM_LEN(cmd));
		return (ENOTTY);
	}
}

static int
sce_sbl_srv_read(struct cdev *dev __unused, struct uio *uio, int flags __unused)
{
	if (!sce_sbl_srv_orbis(uio->uio_td))
		return (EPERM);
	sce_unsupported(uio->uio_td, "sbl_srv", "read: unsupported, ENODEV");
	return (ENODEV); /* ASSUMED: no stream interface was READ. */
}

static int
sce_sbl_srv_write(struct cdev *dev __unused, struct uio *uio, int flags __unused)
{
	if (!sce_sbl_srv_orbis(uio->uio_td))
		return (EPERM);
	sce_unsupported(uio->uio_td, "sbl_srv", "write: unsupported, ENOTTY");
	return (ENOTTY); /* ASSUMED: no stream interface was READ. */
}

static struct cdevsw sce_sbl_srv_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_sbl_srv",
	.d_open = sce_sbl_srv_open,
	.d_read = sce_sbl_srv_read,
	.d_write = sce_sbl_srv_write,
	.d_ioctl = sce_sbl_srv_ioctl,
};

int
sce_sbl_srv_load(void)
{
	struct make_dev_args args;

	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
	args.mda_devsw = &sce_sbl_srv_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	/* ASSUMED permissions: all Orbis callers may use the READ O_RDWR
	 * interface; personality checks refuse native use at every entry. */
	args.mda_mode = 0666;
	return (make_dev_s(&args, &sce_sbl_srv_dev, "sbl_srv"));
}

void
sce_sbl_srv_unload(void)
{
	KASSERT(!sce_sbl_srv_busy(), ("sbl_srv unload with live descriptors"));
	if (sce_sbl_srv_dev != NULL) {
		destroy_dev(sce_sbl_srv_dev);
		sce_sbl_srv_dev = NULL;
	}
}
/* End of the handlers. */
