/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Empty NPDRM interface, owner policy 2026-10-23. No license/key storage,
 * activation, RIF processing or decryption. Evidence: docs/research/t2-npdrm.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/ioccom.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/sysent.h>
#include <sys/uio.h>
#include <vm/vm.h>
#include <vm/vm_object.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_npdrm.h>

/* Start of the handlers (host tests compile production code below). */
static struct cdev *sce_npdrm_dev;
static u_int sce_npdrm_refs;
static struct mtx sce_npdrm_lock;
/* Full command identity, bounded for the entire module lifetime. */
#define SCE_NPDRM_LOG_COMMANDS 16
static u_long sce_npdrm_logged[SCE_NPDRM_LOG_COMMANDS];
static u_int sce_npdrm_nlogged;
/* Saturating count of calls beyond the table, not distinct commands. */
static u_int sce_npdrm_saturated;
static bool sce_npdrm_saturation_logged;

static bool
sce_npdrm_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
sce_npdrm_busy(void)
{
	return (atomic_load_acq_int(&sce_npdrm_refs) != 0);
}

static void
sce_npdrm_file_free(void *data __unused)
{
	atomic_subtract_rel_int(&sce_npdrm_refs, 1);
}

static int
sce_npdrm_open(struct cdev *dev, int flags __unused, int fmt __unused,
    struct thread *td)
{
	int error;

	if (!sce_npdrm_orbis(td))
		return (EPERM);
	/* Descriptors retained across native exec also hold the destructor text. */
	atomic_add_acq_int(&sce_npdrm_refs, 1);
	error = devfs_set_cdevpriv(dev, sce_npdrm_file_free);
	if (error != 0)
		sce_npdrm_file_free(dev);
	return (error);
}

static void
sce_npdrm_log(struct thread *td, u_long cmd)
{
	u_int i;

	/* Serialize lookup, emission and insertion so concurrent retries log once. */
	mtx_lock(&sce_npdrm_lock);
	for (i = 0; i < sce_npdrm_nlogged; i++) {
		if (sce_npdrm_logged[i] == cmd)
			goto out;
	}
	if (sce_npdrm_nlogged == SCE_NPDRM_LOG_COMMANDS) {
		if (sce_npdrm_saturated != ~0U)
			sce_npdrm_saturated++;
		if (!sce_npdrm_saturation_logged)
			sce_npdrm_saturation_logged = sce_unsupported(td, "npdrm",
			    "further unsupported commands not individually logged");
		goto out;
	}
	/* A rate-limited refusal must remain eligible for a later retry. */
	if (sce_unsupported(td, "npdrm", "ioctl %#lx size %lu: "
	    "not implemented, ENOTTY", cmd, (u_long)IOCPARM_LEN(cmd)))
		sce_npdrm_logged[sce_npdrm_nlogged++] = cmd;
out:
	mtx_unlock(&sce_npdrm_lock);
}

static int
sce_npdrm_ioctl(struct cdev *dev __unused, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	if (!sce_npdrm_orbis(td))
		return (EPERM);
	if (cmd == SCE_NPDRM_EMPTY_QUERY) {
		/* ASSUMED empty/no-license interface; READ word is operation status.
		 * Native ioctl owns copyin/copyout of exactly these four bytes. */
		bzero(data, sizeof(int32_t));
		return (0);
	}
	sce_npdrm_log(td, cmd);
	return (ENOTTY);
}

static int
sce_npdrm_stream(struct cdev *dev __unused, struct uio *uio,
    int flags __unused)
{
	return (sce_npdrm_orbis(uio->uio_td) ? ENODEV : EPERM);
}

static int
sce_npdrm_mmap(struct cdev *dev __unused, vm_ooffset_t *offset __unused,
    vm_size_t size __unused, vm_object_t *object __unused, int prot __unused)
{
	return (sce_npdrm_orbis(curthread) ? EINVAL : EPERM);
}

static struct cdevsw sce_npdrm_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_npdrm",
	.d_open = sce_npdrm_open,
	.d_read = sce_npdrm_stream,
	.d_write = sce_npdrm_stream,
	.d_ioctl = sce_npdrm_ioctl,
	.d_mmap_single = sce_npdrm_mmap,
};

int
sce_npdrm_load(void)
{
	struct make_dev_args args;
	int error;

	sce_npdrm_nlogged = 0;
	sce_npdrm_saturated = 0;
	sce_npdrm_saturation_logged = false;
	mtx_init(&sce_npdrm_lock, "sce npdrm diagnostics", NULL, MTX_DEF);
	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
	args.mda_devsw = &sce_npdrm_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	args.mda_mode = 0600;
	error = make_dev_s(&args, &sce_npdrm_dev, "npdrm");
	if (error != 0)
		mtx_destroy(&sce_npdrm_lock);
	return (error);
}

void
sce_npdrm_unload(void)
{
	KASSERT(!sce_npdrm_busy(), ("npdrm unload with live descriptors"));
	if (sce_npdrm_dev == NULL)
		return;
	destroy_dev(sce_npdrm_dev);
	sce_npdrm_dev = NULL;
	mtx_destroy(&sce_npdrm_lock);
}
/* End of the handlers. */
