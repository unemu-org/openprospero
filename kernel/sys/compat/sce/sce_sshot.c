/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * ShellUI's sshotlib initialization only opens /dev/sshot (READ 11.00).
 * Descriptor admission only; capture ioctls, streams and mappings are absent.
 * Evidence and policy boundaries: docs/research/t2-shellui-heartbeat.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/proc.h>
#include <sys/sysent.h>
#include <sys/uio.h>
#include <vm/vm.h>
#include <vm/vm_object.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_sshot.h>

/* Start of the handlers (host tests execute production code below). */
static struct cdev *sce_sshot_dev;
static u_int sce_sshot_refs;

static bool
sce_sshot_orbis(struct thread *td)
{

	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
sce_sshot_busy(void)
{

	return (atomic_load_acq_int(&sce_sshot_refs) != 0);
}

static void
sce_sshot_file_free(void *data __unused)
{

	atomic_subtract_rel_int(&sce_sshot_refs, 1);
}

static int
sce_sshot_open(struct cdev *dev, int flags __unused, int fmt __unused,
    struct thread *td)
{
	int error;

	if (!sce_sshot_orbis(td))
		return (EPERM);
	/* A native exec or passed fd must retain the module's destructor text. */
	atomic_add_acq_int(&sce_sshot_refs, 1);
	error = devfs_set_cdevpriv(dev, sce_sshot_file_free);
	if (error != 0)
		sce_sshot_file_free(dev);
	return (error);
}

static int
sce_sshot_ioctl(struct cdev *dev __unused, u_long cmd __unused,
    caddr_t data __unused, int flags __unused, struct thread *td)
{

	/* No guessed output layouts, capture completion or success replies. */
	return (sce_sshot_orbis(td) ? ENOTTY : EPERM);
}

static int
sce_sshot_stream(struct cdev *dev __unused, struct uio *uio,
    int flags __unused)
{

	return (sce_sshot_orbis(uio->uio_td) ? ENODEV : EPERM);
}

static int
sce_sshot_mmap(struct cdev *dev __unused, vm_ooffset_t *offset __unused,
    vm_size_t size __unused, vm_object_t *object __unused, int prot __unused)
{

	return (sce_sshot_orbis(curthread) ? EINVAL : EPERM);
}

static struct cdevsw sce_sshot_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_sshot",
	.d_open = sce_sshot_open,
	.d_read = sce_sshot_stream,
	.d_write = sce_sshot_stream,
	.d_ioctl = sce_sshot_ioctl,
	.d_mmap_single = sce_sshot_mmap,
};

int
sce_sshot_load(void)
{
	struct make_dev_args args;

	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
	args.mda_devsw = &sce_sshot_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	/* ASSUMED conservative access policy, not a measured retail mode. */
	args.mda_mode = 0600;
	return (make_dev_s(&args, &sce_sshot_dev, "sshot"));
}

void
sce_sshot_unload(void)
{

	KASSERT(!sce_sshot_busy(), ("sshot unload with live descriptors"));
	if (sce_sshot_dev != NULL) {
		destroy_dev(sce_sshot_dev);
		sce_sshot_dev = NULL;
	}
}
/* End of the handlers. */
