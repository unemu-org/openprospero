/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Orbis /dev/rng, op-hdt.33. READ ABI, ASSUMED host policy:
 * docs/research/s28-dev-rng.md. Native random devices remain untouched.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/kernel.h>
#include <sys/proc.h>
#include <sys/sysent.h>
#include <sys/uio.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_rng.h>

/* Start of the handlers (host tests compile production code below). */
static struct cdev *sce_rng_dev;
static u_int sce_rng_refs;

static bool
sce_rng_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
sce_rng_busy(void)
{
	return (atomic_load_acq_int(&sce_rng_refs) != 0);
}

static void
sce_rng_file_free(void *data __unused)
{
	atomic_subtract_rel_int(&sce_rng_refs, 1);
}

static int
sce_rng_open(struct cdev *dev, int flags __unused, int fmt __unused,
    struct thread *td)
{
	int error;

	if (!sce_rng_orbis(td))
		return (EPERM);
	/* Also hold the destructor text across an exec into native sysent. */
	atomic_add_acq_int(&sce_rng_refs, 1);
	error = devfs_set_cdevpriv(dev, sce_rng_file_free);
	if (error != 0)
		sce_rng_file_free(dev);
	return (error);
}

static int
sce_rng_ioctl(struct cdev *dev __unused, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	struct sce_rng_reply *reply;

	if (!sce_rng_orbis(td))
		return (EPERM);
	/* Full identity includes direction and size; no short-buffer writes.
	 * ASSUMED: altered/unknown commands fail ENOTTY (not a length input).
	 * Native sys_ioctl supplies the kernel buffer and does the copyout. */
	if (cmd != SCE_RNG_GET_RANDOM) {
		sce_unsupported(td, "rng", "ioctl %#lx: unsupported, ENOTTY", cmd);
		return (ENOTTY);
	}
	reply = (void *)data;
	reply->status = 0; /* READ older consumers require zero for success. */
	arc4random_buf(reply->bytes, sizeof(reply->bytes));
	return (0);
}

static int
sce_rng_read(struct cdev *dev __unused, struct uio *uio, int flags __unused)
{
	if (!sce_rng_orbis(uio->uio_td))
		return (EPERM);
	sce_unsupported(uio->uio_td, "rng", "read: unsupported, ENODEV");
	return (ENODEV); /* ASSUMED: no stream interface was READ. */
}

static int
sce_rng_write(struct cdev *dev __unused, struct uio *uio, int flags __unused)
{
	if (!sce_rng_orbis(uio->uio_td))
		return (EPERM);
	sce_unsupported(uio->uio_td, "rng", "write: unsupported, ENOTTY");
	return (ENOTTY); /* ASSUMED. No entropy injection interface. */
}

static struct cdevsw sce_rng_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_rng",
	.d_open = sce_rng_open,
	.d_read = sce_rng_read,
	.d_write = sce_rng_write,
	.d_ioctl = sce_rng_ioctl,
};

int
sce_rng_load(void)
{
	struct make_dev_args args;

	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
	args.mda_devsw = &sce_rng_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	/* ASSUMED permission policy: all titles may open the READ O_RDONLY
	 * interface; personality checks refuse native use, including ioctl. */
	args.mda_mode = 0444;
	return (make_dev_s(&args, &sce_rng_dev, "rng"));
}

void
sce_rng_unload(void)
{
	KASSERT(!sce_rng_busy(), ("rng unload with live descriptors"));
	if (sce_rng_dev != NULL) {
		destroy_dev(sce_rng_dev);
		sce_rng_dev = NULL;
	}
}
/* End of the handlers. */
