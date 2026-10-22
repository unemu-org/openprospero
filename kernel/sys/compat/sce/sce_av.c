/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Headless Orbis AV nodes. Topology 1/2, state 0, DP ff/1b and EDID's
 * signed Sony error are MEASURED unplugged retail (2026-10-22). The initial
 * disconnected MBUS snapshot is ASSUMED. Unknown controls fail.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/event.h>
#include <sys/fcntl.h>
#include <sys/filio.h>
#include <sys/ioccom.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/poll.h>
#include <sys/proc.h>
#include <sys/selinfo.h>
#include <sys/sysent.h>
#include <sys/uio.h>
#include <vm/vm.h>
#include <vm/vm_object.h>
#include <machine/atomic.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_av.h>

static MALLOC_DEFINE(M_SCEAV, "sce_av", "Orbis AV descriptors");

/* Start of the handlers (host tests compile production code below). */
enum sce_av_kind { SCE_AV_HDMI, SCE_AV_CONTROL, SCE_AV_MBUS, SCE_AV_COUNT };
static const char *const sce_av_names[] = { "hdmi", "av_control", "mbus_av" };
static struct cdev *sce_av_devs[SCE_AV_COUNT];
static u_int sce_av_refs;
static u_int sce_av_logged[SCE_AV_COUNT][65536 / 32];

struct sce_av_file {
	struct mtx lock;
	struct selinfo sel;
	enum sce_av_kind kind;
	bool pending;
	bool copying;
};

static bool
sce_av_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
sce_av_busy(void)
{
	/* Also holds module text for cdevpriv destructors and knotes after a
	 * process execs a native image while retaining its descriptors. */
	return (atomic_load_acq_int(&sce_av_refs) != 0);
}

static void
sce_av_file_free(void *data)
{
	struct sce_av_file *file = data;

	/* Knotes hold their file reference; last close has already detached. */
	knlist_destroy(&file->sel.si_note);
	seldrain(&file->sel);
	mtx_destroy(&file->lock);
	free(file, M_SCEAV);
	atomic_subtract_rel_int(&sce_av_refs, 1);
}

static int
sce_av_open(struct cdev *dev, int flags __unused, int fmt __unused,
    struct thread *td)
{
	struct sce_av_file *file;
	int error;

	if (!sce_av_orbis(td))
		return (EPERM);
	file = malloc(sizeof(*file), M_SCEAV, M_WAITOK | M_ZERO);
	file->kind = dev->si_drv0;
	file->pending = file->kind == SCE_AV_MBUS;
	mtx_init(&file->lock, "sce av fd", NULL, MTX_DEF);
	knlist_init_mtx(&file->sel.si_note, &file->lock);
	atomic_add_acq_int(&sce_av_refs, 1);
	error = devfs_set_cdevpriv(file, sce_av_file_free);
	if (error != 0)
		sce_av_file_free(file);
	return (error);
}

static int
sce_av_get(struct thread *td, struct sce_av_file **file)
{
	void *data;
	int error;

	if (!sce_av_orbis(td))
		return (EPERM);
	error = devfs_get_cdevpriv(&data);
	if (error == 0)
		*file = data;
	return (error);
}

static int
sce_av_ioctl(struct cdev *dev, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	const struct sce_av_pair *pair;
	const struct sce_av_pointer *ptr;
	uint8_t value;
	u_int kind, slot;
	int error;

	if (!sce_av_orbis(td))
		return (EPERM);
	if (cmd == FIONBIO || cmd == FIOASYNC)
		return (0);
	kind = dev->si_drv0;
	if (kind == SCE_AV_HDMI) {
		switch (cmd) {
		case SCE_HDMI_GET_CONFIG:
			pair = (const void *)data;
			value = 1; /* MEASURED device output; independent of HPD. */
			error = copyout(&value,
			    (void *)(uintptr_t)pair->first, sizeof(value));
			if (error != 0)
				return (error);
			value = 2; /* MEASURED transmitter type. */
			return (copyout(&value,
			    (void *)(uintptr_t)pair->second, sizeof(value)));
		case SCE_HDMI_GET_STATE:
			ptr = (const void *)data;
			value = 0; /* MEASURED cable unplugged. */
			return (copyout(&value,
			    (void *)(uintptr_t)ptr->address, sizeof(value)));
		case SCE_HDMI_GET_DP_STATE:
			pair = (const void *)data;
			value = 0xff; /* MEASURED connected and unplugged. */
			error = copyout(&value,
			    (void *)(uintptr_t)pair->first, sizeof(value));
			if (error != 0)
				return (error);
			value = 0x1b;
			return (copyout(&value,
			    (void *)(uintptr_t)pair->second, sizeof(value)));
		case SCE_HDMI_GET_EDID:
			/* Native sys_ioctl skips OUT copyout on any nonzero int error.
			 * Native amd64 retval sign-extends it into RAX and sets carry;
			 * Orbis inherits that hook. Leave outer and nested output alone. */
			return (SCE_HDMI_NO_SINK);
		}
	}
	slot = cmd & 0xffff;
	if (!atomic_testandset_int(&sce_av_logged[kind][slot / 32], slot % 32))
		sce_unsupported(td, sce_av_names[kind], "ioctl %#lx size %lu: "
		    "not implemented, ENOTTY", cmd, (u_long)IOCPARM_LEN(cmd));
	return (ENOTTY);
}

static int
sce_av_read(struct cdev *dev __unused, struct uio *uio, int flags)
{
	struct sce_av_event event = { .system = 9, .event = 0 };
	struct sce_av_file *file;
	int error;

	error = sce_av_get(uio->uio_td, &file);
	if (error != 0)
		return (error);
	if (file->kind != SCE_AV_MBUS)
		return (ENODEV);
	if (uio->uio_resid == 0)
		return (0);
	if (uio->uio_resid < sizeof(event))
		return (EINVAL);
	mtx_lock(&file->lock);
	while (!file->pending || file->copying) {
		if ((flags & O_NONBLOCK) != 0) {
			mtx_unlock(&file->lock);
			return (EAGAIN);
		}
		error = msleep(file, &file->lock, PWAIT | PCATCH, "sce_av", 0);
		if (error != 0) {
			mtx_unlock(&file->lock);
			return (error);
		}
	}
	/* Serialize readers sharing an open file without holding a mutex
	 * over uiomove. A fault preserves the snapshot for a later retry. */
	file->copying = true;
	mtx_unlock(&file->lock);
	error = uiomove(&event, sizeof(event), uio);
	mtx_lock(&file->lock);
	if (error == 0)
		file->pending = false;
	file->copying = false;
	wakeup(file);
	selwakeup(&file->sel);
	KNOTE_LOCKED(&file->sel.si_note, 0);
	mtx_unlock(&file->lock);
	return (error);
}

static int
sce_av_write(struct cdev *dev __unused, struct uio *uio, int flags __unused)
{
	return (sce_av_orbis(uio->uio_td) ? ENODEV : EPERM);
}

static int
sce_av_mmap(struct cdev *dev __unused, vm_ooffset_t *offset __unused,
    vm_size_t size __unused, vm_object_t *object __unused, int prot __unused)
{
	return (sce_av_orbis(curthread) ? EINVAL : EPERM);
}

static int
sce_av_poll(struct cdev *dev __unused, int events, struct thread *td)
{
	struct sce_av_file *file;
	int ready;

	if (sce_av_get(td, &file) != 0)
		return (POLLERR);
	mtx_lock(&file->lock);
	ready = 0;
	if (file->kind == SCE_AV_MBUS) {
		if (file->pending && !file->copying)
			ready = events & (POLLIN | POLLRDNORM);
		else if ((events & (POLLIN | POLLRDNORM)) != 0)
			selrecord(td, &file->sel);
	}
	mtx_unlock(&file->lock);
	return (ready);
}

static void
sce_av_detach(struct knote *kn)
{
	struct sce_av_file *file = kn->kn_hook;

	knlist_remove(&file->sel.si_note, kn, 0);
}

static int
sce_av_ready(struct knote *kn, long hint __unused)
{
	struct sce_av_file *file = kn->kn_hook;

	mtx_assert(&file->lock, MA_OWNED);
	/* A kqueue descriptor itself can survive exec or be transferred. */
	if (!sce_av_orbis(curthread)) {
		kn->kn_flags |= EV_ERROR;
		kn->kn_data = EPERM;
		return (1);
	}
	kn->kn_flags &= ~EV_ERROR;
	kn->kn_data = file->pending && !file->copying ?
	    sizeof(struct sce_av_event) : 0;
	return (kn->kn_data != 0);
}

static struct filterops sce_av_read_filter = {
	.f_isfd = 1,
	.f_detach = sce_av_detach,
	.f_event = sce_av_ready,
};

static int
sce_av_kqfilter(struct cdev *dev __unused, struct knote *kn)
{
	struct sce_av_file *file;
	int error;

	error = sce_av_get(curthread, &file);
	if (error != 0)
		return (error);
	if (file->kind != SCE_AV_MBUS || kn->kn_filter != EVFILT_READ)
		return (ENODEV);
	kn->kn_hook = file;
	kn->kn_fop = &sce_av_read_filter;
	knlist_add(&file->sel.si_note, kn, 0);
	return (0);
}

static struct cdevsw sce_av_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_av",
	.d_open = sce_av_open,
	.d_read = sce_av_read,
	.d_write = sce_av_write,
	.d_ioctl = sce_av_ioctl,
	.d_poll = sce_av_poll,
	.d_kqfilter = sce_av_kqfilter,
	.d_mmap_single = sce_av_mmap,
};

void
sce_av_unload(void)
{
	u_int i;

	/* sce_inuse() includes cdevpriv references, including native execs. */
	KASSERT(!sce_av_busy(), ("sce_av unload with live descriptors"));
	for (i = 0; i < SCE_AV_COUNT; i++) {
		if (sce_av_devs[i] != NULL) {
			destroy_dev(sce_av_devs[i]);
			sce_av_devs[i] = NULL;
		}
	}
}

int
sce_av_load(void)
{
	struct make_dev_args args;
	u_int i;
	int error;

	bzero(sce_av_logged, sizeof(sce_av_logged));
	for (i = 0; i < SCE_AV_COUNT; i++) {
		make_dev_args_init(&args);
		args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
		args.mda_devsw = &sce_av_cdevsw;
		args.mda_uid = UID_ROOT;
		args.mda_gid = GID_WHEEL;
		args.mda_mode = 0600;
		args.mda_unit = i;
		error = make_dev_s(&args, &sce_av_devs[i], "%s", sce_av_names[i]);
		if (error != 0) {
			sce_av_unload();
			return (error);
		}
	}
	return (0);
}
/* End of the handlers. */
