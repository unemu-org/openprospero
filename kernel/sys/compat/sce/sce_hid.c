/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Headless Sony HID focus lists. READ transport, ASSUMED compatibility
 * semantics and empty topology: docs/research/t2-hid.md. No input producer.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/ioccom.h>
#include <sys/fcntl.h>
#include <sys/filio.h>
#include <sys/jail.h>
#include <sys/malloc.h>
#include <sys/osd.h>
#include <sys/poll.h>
#include <sys/ucred.h>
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
#include <compat/sce/sce_hid.h>

static MALLOC_DEFINE(M_SCEHID, "sce_hid", "Sony HID jail state");

/* Start of the handlers (host tests compile production code below). */
static struct cdev *sce_hid_dev;
static u_int sce_hid_refs;
static struct mtx sce_hid_lock;
/* Full command identity, bounded for the entire module lifetime. */
#define SCE_HID_LOG_COMMANDS 16
static u_long sce_hid_logged[SCE_HID_LOG_COMMANDS];
static u_int sce_hid_nlogged;
/* Saturating count of calls beyond the table, not distinct commands. */
static u_int sce_hid_saturated;
static bool sce_hid_saturation_logged;

static bool
sce_hid_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
sce_hid_busy(void)
{
	return (atomic_load_acq_int(&sce_hid_refs) != 0);
}

/* OSD lifetime is the exact jail, not its parent or a numeric jail id.
 * No process pointers: lists survive close/exec and are replaced explicitly.
 * All list access uses the domain lock; no user copy under either mutex. */
struct sce_hid_domain {
	struct mtx lock;
	struct sce_hid_focus focus[2][4]; /* process/application, selector */
};
static int sce_hid_slot;

static void
sce_hid_domain_free(void *data)
{
	struct sce_hid_domain *domain = data;

	mtx_destroy(&domain->lock);
	free(domain, M_SCEHID);
}

static struct sce_hid_domain *
sce_hid_domain(struct thread *td)
{
	struct prison *pr = td->td_ucred->cr_prison;
	struct sce_hid_domain *domain, *fresh;
	void **reserved;

	fresh = malloc(sizeof(*fresh), M_SCEHID, M_WAITOK | M_ZERO);
	mtx_init(&fresh->lock, "sce hid jail", NULL, MTX_DEF);
	reserved = osd_reserve(sce_hid_slot);
	mtx_lock(&pr->pr_mtx);
	domain = osd_jail_get(pr, sce_hid_slot);
	if (domain == NULL) {
		domain = fresh;
		fresh = NULL;
		(void)osd_jail_set_reserved(pr, sce_hid_slot, reserved, domain);
		reserved = NULL;
	}
	mtx_unlock(&pr->pr_mtx);
	if (reserved != NULL)
		osd_free_reserved(reserved);
	if (fresh != NULL)
		sce_hid_domain_free(fresh);
	/* The calling thread's credential holds this exact prison alive. */
	return (domain);
}

static void
sce_hid_file_free(void *data)
{
	prison_free(data);
	atomic_subtract_rel_int(&sce_hid_refs, 1);
}

static int
sce_hid_open(struct cdev *dev __unused, int flags __unused, int fmt __unused,
    struct thread *td)
{
	struct prison *pr = td->td_ucred->cr_prison;
	int error;

	if (!sce_hid_orbis(td))
		return (EPERM);
	prison_hold(pr);
	atomic_add_acq_int(&sce_hid_refs, 1);
	error = devfs_set_cdevpriv(pr, sce_hid_file_free);
	if (error != 0)
		sce_hid_file_free(pr);
	return (error);
}

static int
sce_hid_access(struct thread *td)
{
	void *pr;
	int error;

	if (!sce_hid_orbis(td))
		return (EPERM);
	error = devfs_get_cdevpriv(&pr);
	if (error != 0)
		return (error);
	/* A passed descriptor must not carry state across a jail attach. */
	return (pr == td->td_ucred->cr_prison ? 0 : EXDEV);
}

static void
sce_hid_log(struct thread *td, u_long cmd)
{
	u_int i;
	const char *operation = cmd == 0 ? "write" : cmd == ~0UL ? "read" :
	    cmd == ~1UL ? "mmap" : "ioctl";
	int error = cmd == ~0UL ? ENODEV : cmd == ~1UL ? EINVAL : ENOTTY;

	/* Serialize lookup, emission and insertion so concurrent retries log once. */
	mtx_lock(&sce_hid_lock);
	for (i = 0; i < sce_hid_nlogged; i++) {
		if (sce_hid_logged[i] == cmd)
			goto out;
	}
	if (sce_hid_nlogged == SCE_HID_LOG_COMMANDS) {
		if (sce_hid_saturated != ~0U)
			sce_hid_saturated++;
		if (!sce_hid_saturation_logged)
			sce_hid_saturation_logged = sce_unsupported(td, "hid",
			    "further unsupported commands not individually logged");
		goto out;
	}
	/* A rate-limited refusal must remain eligible for a later retry. */
	if (sce_unsupported(td, "hid", "%s request %#lx size %lu: "
	    "unsupported, errno %d", operation, cmd, (u_long)IOCPARM_LEN(cmd), error))
		sce_hid_logged[sce_hid_nlogged++] = cmd;
out:
	mtx_unlock(&sce_hid_lock);
}

static int
sce_hid_ioctl(struct cdev *dev __unused, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	const struct sce_hid_focus_request *request;
	struct sce_hid_domain *domain;
	struct sce_hid_focus focus;
	int error, i;

	error = sce_hid_access(td);
	if (error != 0)
		return (error);
	if (cmd == FIONBIO || cmd == FIOASYNC)
		return (0);
	if (cmd == SCE_HID_FOCUS) {
		request = (const void *)data;
		/* READ selectors 0, 1, 3; selector 2 is not established. The
		 * byte at +16 distinguishes process (0) and application (1).
		 * Do not inspect transport padding, including trailing bytes. */
		if ((request->selector != 0 && request->selector != 1 &&
		    request->selector != 3) || request->application > 1)
			return (EINVAL);
		error = copyin((const void *)(uintptr_t)request->address,
		    &focus, sizeof(focus));
		if (error != 0)
			return (error);
		/* READ count + up to four pids. ASSUMED validation and
		 * replacement semantics; no claim of retail authorization. */
		if (focus.count < 0 || focus.count > 4)
			return (EINVAL);
		for (i = 0; i < focus.count; i++)
			if (focus.pids[i] <= 0)
				return (EINVAL);
		for (; i < 4; i++)
			focus.pids[i] = 0;
		domain = sce_hid_domain(td);
		mtx_lock(&domain->lock);
		domain->focus[request->application][request->selector] = focus;
		mtx_unlock(&domain->lock);
		return (0);
	}
	/* READ these getters are keyed by a physical device id, not focus
	 * queries. ASSUMED no devices: ENODEV, no nested output touched. */
	if (cmd == SCE_HID_DEVICE_INFO || cmd == SCE_HID_BATTERY ||
	    cmd == SCE_HID_SPARK || cmd == SCE_HID_NAME)
		return (ENODEV);
	sce_hid_log(td, cmd);
	return (ENOTTY);
}

static int
sce_hid_read(struct cdev *dev __unused, struct uio *uio, int flags)
{
	int error;

	error = sce_hid_access(uio->uio_td);
	if (error != 0 || uio->uio_resid == 0)
		return (error);
	if ((flags & O_NONBLOCK) != 0)
		return (EAGAIN);
	mtx_lock(&sce_hid_lock);
	/* Empty forever; signals interrupt the wait, spurious wakes retry. */
	do {
		error = msleep(&sce_hid_dev, &sce_hid_lock,
		    PWAIT | PCATCH, "sce_hid", 0);
	} while (error == 0);
	mtx_unlock(&sce_hid_lock);
	return (error);
}

static int
sce_hid_poll(struct cdev *dev __unused, int events __unused, struct thread *td)
{
	return (sce_hid_access(td) == 0 ? 0 : POLLERR);
}

static int
sce_hid_write(struct cdev *dev __unused, struct uio *uio,
    int flags __unused)
{
	int error = sce_hid_access(uio->uio_td);

	if (error != 0)
		return (error);
	sce_hid_log(uio->uio_td, 0); /* Zero identifies stream writes. */
	return (ENOTTY);
}

static int
sce_hid_mmap(struct cdev *dev __unused, vm_ooffset_t *offset __unused,
    vm_size_t size __unused, vm_object_t *object __unused, int prot __unused)
{
	int error = sce_hid_access(curthread);

	if (error != 0)
		return (error);

	sce_hid_log(curthread, ~1UL); /* Mapping. */
	return (EINVAL);
}

static struct cdevsw sce_hid_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_hid",
	.d_open = sce_hid_open,
	.d_read = sce_hid_read,
	.d_poll = sce_hid_poll,
	.d_write = sce_hid_write,
	.d_ioctl = sce_hid_ioctl,
	.d_mmap_single = sce_hid_mmap,
};

int
sce_hid_load(void)
{
	struct make_dev_args args;
	int error;

	sce_hid_nlogged = 0;
	sce_hid_saturated = 0;
	sce_hid_saturation_logged = false;
	mtx_init(&sce_hid_lock, "sce hid diagnostics", NULL, MTX_DEF);
	sce_hid_slot = osd_jail_register(sce_hid_domain_free, NULL);
	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
	args.mda_devsw = &sce_hid_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	args.mda_mode = 0600;
	error = make_dev_s(&args, &sce_hid_dev, "hid");
	if (error != 0) {
		osd_jail_deregister(sce_hid_slot);
		mtx_destroy(&sce_hid_lock);
	}
	return (error);
}

void
sce_hid_unload(void)
{
	KASSERT(!sce_hid_busy(), ("hid unload with live descriptors"));
	if (sce_hid_dev == NULL)
		return;
	destroy_dev(sce_hid_dev);
	sce_hid_dev = NULL;
	osd_jail_deregister(sce_hid_slot);
	mtx_destroy(&sce_hid_lock);
}
/* End of the handlers. */
