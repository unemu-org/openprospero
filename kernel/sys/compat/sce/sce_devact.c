/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Development-expiry query only. No activation, license/key storage,
 * remaining-time claim, RIF processing or decryption. Evidence: docs/research/t2-devact.md.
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
#include <compat/sce/sce_devact.h>

/* Start of the handlers (host tests compile production code below). */
static struct cdev *sce_devact_dev;
static u_int sce_devact_refs;
static struct mtx sce_devact_lock;
/* Full command identity, bounded for the entire module lifetime. */
#define SCE_DEVACT_LOG_COMMANDS 16
static u_long sce_devact_logged[SCE_DEVACT_LOG_COMMANDS];
static u_int sce_devact_nlogged;
/* Saturating count of calls beyond the table, not distinct commands. */
static u_int sce_devact_saturated;
static bool sce_devact_saturation_logged;

static bool
sce_devact_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
sce_devact_busy(void)
{
	return (atomic_load_acq_int(&sce_devact_refs) != 0);
}

static void
sce_devact_file_free(void *data __unused)
{
	atomic_subtract_rel_int(&sce_devact_refs, 1);
}

static int
sce_devact_open(struct cdev *dev, int flags __unused, int fmt __unused,
    struct thread *td)
{
	int error;

	if (!sce_devact_orbis(td))
		return (EPERM);
	/* Descriptors retained across native exec also hold the destructor text. */
	atomic_add_acq_int(&sce_devact_refs, 1);
	error = devfs_set_cdevpriv(dev, sce_devact_file_free);
	if (error != 0)
		sce_devact_file_free(dev);
	return (error);
}

static void
sce_devact_log(struct thread *td, u_long cmd)
{
	u_int i;
	const char *operation = cmd == 0 ? "write" : cmd == ~0UL ? "read" :
	    cmd == ~1UL ? "mmap" : "ioctl";
	int error = cmd == ~0UL ? ENODEV : cmd == ~1UL ? EINVAL : ENOTTY;

	/* Serialize lookup, emission and insertion so concurrent retries log once. */
	mtx_lock(&sce_devact_lock);
	for (i = 0; i < sce_devact_nlogged; i++) {
		if (sce_devact_logged[i] == cmd)
			goto out;
	}
	if (sce_devact_nlogged == SCE_DEVACT_LOG_COMMANDS) {
		if (sce_devact_saturated != ~0U)
			sce_devact_saturated++;
		if (!sce_devact_saturation_logged)
			sce_devact_saturation_logged = sce_unsupported(td, "devact",
			    "further unsupported commands not individually logged");
		goto out;
	}
	/* A rate-limited refusal must remain eligible for a later retry. */
	if (sce_unsupported(td, "devact", "%s request %#lx size %lu: "
	    "unsupported, errno %d", operation, cmd, (u_long)IOCPARM_LEN(cmd), error))
		sce_devact_logged[sce_devact_nlogged++] = cmd;
out:
	mtx_unlock(&sce_devact_lock);
}

static int
sce_devact_ioctl(struct cdev *dev __unused, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	if (!sce_devact_orbis(td))
		return (EPERM);
	if (cmd == SCE_DEVACT_NOT_EXPIRED) {
		/* READ: IsExpired2 needs transport success, a nonzero u32 at +0
		 * and status 0 at +12; +4/+8 are ignored. MEASURED retail reply
		 * satisfies this with a nonzero +0 whose meaning is unresolved
		 * (another wrapper copies +0/+4 as a u64), so we return the
		 * neutral nonzero 1 there (ASSUMED) and never replay the retail
		 * value. No path reaches this global development-expiry predicate.
		 * Native ioctl copies out exactly 16 inline bytes. */
		const uint32_t reply[4] = {0x00000001U, 0, 0, 0};

		memcpy(data, reply, sizeof(reply));
		return (0);
	}
	sce_devact_log(td, cmd);
	return (ENOTTY);
}

static int
sce_devact_stream(struct cdev *dev __unused, struct uio *uio,
    int flags __unused)
{
	if (!sce_devact_orbis(uio->uio_td))
		return (EPERM);
	sce_devact_log(uio->uio_td, ~0UL); /* Stream read. */
	return (ENODEV);
}

static int
sce_devact_write(struct cdev *dev __unused, struct uio *uio,
    int flags __unused)
{
	if (!sce_devact_orbis(uio->uio_td))
		return (EPERM);
	sce_devact_log(uio->uio_td, 0); /* Zero identifies stream writes. */
	return (ENOTTY);
}

static int
sce_devact_mmap(struct cdev *dev __unused, vm_ooffset_t *offset __unused,
    vm_size_t size __unused, vm_object_t *object __unused, int prot __unused)
{
	if (!sce_devact_orbis(curthread))
		return (EPERM);

	sce_devact_log(curthread, ~1UL); /* Mapping. */
	return (EINVAL);
}

static struct cdevsw sce_devact_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_devact",
	.d_open = sce_devact_open,
	.d_read = sce_devact_stream,
	.d_write = sce_devact_write,
	.d_ioctl = sce_devact_ioctl,
	.d_mmap_single = sce_devact_mmap,
};

int
sce_devact_load(void)
{
	struct make_dev_args args;
	int error;

	sce_devact_nlogged = 0;
	sce_devact_saturated = 0;
	sce_devact_saturation_logged = false;
	mtx_init(&sce_devact_lock, "sce devact diagnostics", NULL, MTX_DEF);
	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
	args.mda_devsw = &sce_devact_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	args.mda_mode = 0600;
	error = make_dev_s(&args, &sce_devact_dev, "devact");
	if (error != 0)
		mtx_destroy(&sce_devact_lock);
	return (error);
}

void
sce_devact_unload(void)
{
	KASSERT(!sce_devact_busy(), ("devact unload with live descriptors"));
	if (sce_devact_dev == NULL)
		return;
	destroy_dev(sce_devact_dev);
	sce_devact_dev = NULL;
	mtx_destroy(&sce_devact_lock);
}
/* End of the handlers. */
