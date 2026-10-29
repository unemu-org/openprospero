/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * SysCore's exact-jail discovery stream, backed by the HID domain. READ
 * transport / ASSUMED virtual identity and queue policy: s27-mbus.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/event.h>
#include <sys/fcntl.h>
#include <sys/filio.h>
#include <sys/ioccom.h>
#include <sys/jail.h>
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
#include <compat/sce/sce_hid.h>
#include <compat/sce/sce_mbus.h>

static MALLOC_DEFINE(M_SCEMBUS, "sce_mbus", "Orbis Mbus descriptors");

/* Start of the handlers (host tests execute production code below). */
#define SCE_MBUS_QUEUE 64
/* ASSUMED local identity; not a user, PID or libScePad registration handle. */
#define SCE_MBUS_PAD_KEY 1
static struct cdev *sce_mbus_dev;
static u_int sce_mbus_refs;
static struct mtx sce_mbus_log_lock;
static u_long sce_mbus_logged[16];
static u_int sce_mbus_nlogged;
static bool sce_mbus_saturated;

struct sce_mbus_file {
	struct prison *prison;
	uint64_t client;
	struct mtx lock;
	struct selinfo sel;
	struct sce_mbus_event queue[SCE_MBUS_QUEUE];
	u_int head, count;
	bool attached, copying, overflow;
};

static int
sce_mbus_authorize(struct thread *td, struct sce_mbus_file *file)
{
	if (sce_exec_sysvec == NULL || td->td_proc->p_sysent != sce_exec_sysvec)
		return (EPERM);
	return (file == NULL || file->prison == td->td_ucred->cr_prison ?
	    0 : EXDEV);
}

static int
sce_mbus_get(struct thread *td, struct sce_mbus_file **file)
{
	int error;

	error = sce_mbus_authorize(td, NULL);
	if (error == 0)
		error = devfs_get_cdevpriv((void **)file);
	if (error == 0)
		error = sce_mbus_authorize(td, *file);
	return (error);
}

bool
sce_mbus_busy(void)
{
	return (atomic_load_acq_int(&sce_mbus_refs) != 0);
}

static void
sce_mbus_wake(struct sce_mbus_file *file)
{
	wakeup(file);
	selwakeup(&file->sel);
	/* Nonzero hint means producer context: curthread need not be Sony. */
	KNOTE_LOCKED(&file->sel.si_note, 1);
}

static void
sce_mbus_notify(void *arg, const struct sce_hid_pad_sample *sample)
{
	struct sce_mbus_file *file = arg;
	struct sce_mbus_event *event;

	/* HID domain -> file is the sole nested lock order. No HID calls or
	 * user copies under file->lock, including readiness callbacks. */
	mtx_lock(&file->lock);
	if (file->attached == sample->attached) {
		mtx_unlock(&file->lock);
		return;
	}
	file->attached = sample->attached;
	if (file->count > SCE_MBUS_QUEUE - 2) {
		/* ASSUMED explicit loss: report EOVERFLOW, then current topology.
		 * A concurrent copy owns its stack record; completion must not
		 * consume this replacement. No PS/button events are promised. */
		file->overflow = true;
		file->head = file->count = 0;
	}
	event = &file->queue[(file->head + file->count++) % SCE_MBUS_QUEUE];
	memset(event, 0, sizeof(*event));
	event->bus = 1;
	event->status = sample->attached ? 1 : 0;
	event->device = SCE_MBUS_PAD_KEY;
	event->usage = 1;
	/* READ SysCore class0/usage0 +0x721c3 classifies a standard DS4 from
	 * HID metadata, then pairs with the USB parent. Usage4 is dedicated.
	 * Queue the complete pair under one lock, including after overflow.
	 * Button changes never enter this callback. */
	event = &file->queue[(file->head + file->count++) % SCE_MBUS_QUEUE];
	memset(event, 0, sizeof(*event));
	event->status = sample->attached ? 1 : 0;
	event->device = SCE_HID_PAD_KEY;
	event->usage = 0;
	sce_mbus_wake(file);
	mtx_unlock(&file->lock);
}

static void
sce_mbus_file_free(void *arg)
{
	struct sce_mbus_file *file = arg;

	/* Close waits out any callback before freeing its argument. */
	(void)sce_hid_pad_client_close(file->prison, file->client);
	knlist_destroy(&file->sel.si_note);
	seldrain(&file->sel);
	mtx_destroy(&file->lock);
	prison_free(file->prison);
	free(file, M_SCEMBUS);
	atomic_subtract_rel_int(&sce_mbus_refs, 1);
}

static int
sce_mbus_open(struct cdev *dev __unused, int flags __unused,
    int fmt __unused, struct thread *td)
{
	struct sce_mbus_file *file;
	int error;

	error = sce_mbus_authorize(td, NULL);
	if (error != 0)
		return (error);
	file = malloc(sizeof(*file), M_SCEMBUS, M_WAITOK | M_ZERO);
	file->prison = td->td_ucred->cr_prison;
	error = sce_hid_pad_client_open(file->prison, &file->client);
	if (error != 0) {
		free(file, M_SCEMBUS);
		return (error);
	}
	prison_hold(file->prison);
	atomic_add_acq_int(&sce_mbus_refs, 1);
	mtx_init(&file->lock, "sce mbus file", NULL, MTX_DEF);
	knlist_init_mtx(&file->sel.si_note, &file->lock);
	error = sce_hid_pad_subscribe(file->prison, file->client,
	    sce_mbus_notify, file);
	if (error == 0)
		error = devfs_set_cdevpriv(file, sce_mbus_file_free);
	if (error != 0)
		sce_mbus_file_free(file);
	return (error);
}

static void
sce_mbus_log(struct thread *td, u_long cmd)
{
	u_int i;

	mtx_lock(&sce_mbus_log_lock);
	for (i = 0; i < sce_mbus_nlogged; i++)
		if (sce_mbus_logged[i] == cmd)
			goto out;
	if (sce_mbus_nlogged == nitems(sce_mbus_logged)) {
		if (!sce_mbus_saturated)
			sce_mbus_saturated = sce_unsupported(td, "mbus",
			    "further unsupported commands not individually logged");
	} else if (sce_unsupported(td, "mbus", "%s request %#lx size %lu: "
	    "unsupported, ENOTTY", cmd == 0 ? "write" : "ioctl", cmd,
	    (u_long)IOCPARM_LEN(cmd)))
		sce_mbus_logged[sce_mbus_nlogged++] = cmd;
out:
	mtx_unlock(&sce_mbus_log_lock);
}

static int
sce_mbus_ioctl(struct cdev *dev __unused, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	struct sce_mbus_file *file;
	struct sce_mbus_info *info;
	struct sce_hid_pad_sample sample;
	int error;

	error = sce_mbus_get(td, &file);
	if (error != 0)
		return (error);
	if (cmd == FIONBIO || cmd == FIOASYNC)
		return (0);
	if (cmd == SCE_MBUS_INFO) {
		info = (void *)data;
		if (info->bus != 1 || info->selector != 0) {
			sce_mbus_log(td, cmd);
			return (ENOTTY);
		}
		if (info->device != SCE_MBUS_PAD_KEY)
			return (ENODEV);
		error = sce_hid_pad_read(file->prison, file->client, false, &sample);
		if (error != 0)
			return (error);
		if (!sample.attached)
			return (ENODEV);
		memset((char *)info + 16, 0, sizeof(*info) - 16);
		info->vendor = 0x054c;
		info->product = 0x05c4;
		/* ASSUMED nonzero pair; HID +23/+22 must equal these bytes. */
		info->detail28 = SCE_HID_PAD_PAIR;
		return (0);
	}
	sce_mbus_log(td, cmd);
	return (ENOTTY);
}

static int
sce_mbus_read(struct cdev *dev __unused, struct uio *uio, int flags)
{
	struct sce_mbus_file *file;
	struct sce_mbus_event event;
	int error;

	error = sce_mbus_get(uio->uio_td, &file);
	if (error != 0 || uio->uio_resid == 0)
		return (error);
	if (uio->uio_resid < sizeof(event))
		return (EINVAL);
	mtx_lock(&file->lock);
	while (file->copying || (file->count == 0 && !file->overflow)) {
		if ((flags & O_NONBLOCK) != 0) {
			mtx_unlock(&file->lock);
			return (EAGAIN);
		}
		error = msleep(file, &file->lock, PWAIT | PCATCH, "sce_mbus", 0);
		if (error != 0) {
			mtx_unlock(&file->lock);
			return (error);
		}
	}
	if (file->overflow) {
		file->overflow = false;
		mtx_unlock(&file->lock);
		return (EOVERFLOW);
	}
	event = file->queue[file->head];
	file->copying = true;
	mtx_unlock(&file->lock);
	error = uiomove(&event, sizeof(event), uio);
	mtx_lock(&file->lock);
	if (error == 0 && !file->overflow) {
		file->head = (file->head + 1) % SCE_MBUS_QUEUE;
		file->count--;
	}
	file->copying = false;
	sce_mbus_wake(file);
	mtx_unlock(&file->lock);
	return (error);
}

static int
sce_mbus_poll(struct cdev *dev __unused, int events, struct thread *td)
{
	struct sce_mbus_file *file;
	int ready;

	if (sce_mbus_get(td, &file) != 0)
		return (POLLERR);
	mtx_lock(&file->lock);
	ready = !file->copying && (file->count != 0 || file->overflow) ?
	    events & (POLLIN | POLLRDNORM) : 0;
	if (ready == 0 && (events & (POLLIN | POLLRDNORM)) != 0)
		selrecord(td, &file->sel);
	mtx_unlock(&file->lock);
	return (ready);
}

static void
sce_mbus_detach(struct knote *kn)
{
	struct sce_mbus_file *file = kn->kn_hook;

	knlist_remove(&file->sel.si_note, kn, 0);
}

static int
sce_mbus_ready(struct knote *kn, long hint)
{
	struct sce_mbus_file *file = kn->kn_hook;
	int error;

	mtx_assert(&file->lock, MA_OWNED);
	/* Producer callbacks are allowed from native transport/test threads.
	 * Recheck access when a consumer scans a possibly transferred kqueue. */
	error = hint == 0 ? sce_mbus_authorize(curthread, file) : 0;
	kn->kn_flags &= ~EV_ERROR;
	kn->kn_data = 0;
	if (error != 0) {
		kn->kn_flags |= EV_ERROR;
		kn->kn_data = error;
		return (1);
	}
	if (!file->copying && (file->count != 0 || file->overflow))
		kn->kn_data = sizeof(struct sce_mbus_event);
	return (kn->kn_data != 0);
}

static struct filterops sce_mbus_filter = {
	.f_isfd = 1,
	.f_detach = sce_mbus_detach,
	.f_event = sce_mbus_ready,
};

static int
sce_mbus_kqfilter(struct cdev *dev __unused, struct knote *kn)
{
	struct sce_mbus_file *file;
	int error;

	error = sce_mbus_get(curthread, &file);
	if (error != 0)
		return (error);
	if (kn->kn_filter != EVFILT_READ)
		return (ENODEV);
	kn->kn_hook = file;
	kn->kn_fop = &sce_mbus_filter;
	knlist_add(&file->sel.si_note, kn, 0);
	return (0);
}

static int
sce_mbus_write(struct cdev *dev __unused, struct uio *uio,
    int flags __unused)
{
	struct sce_mbus_file *file;
	int error = sce_mbus_get(uio->uio_td, &file);

	if (error != 0)
		return (error);
	sce_mbus_log(uio->uio_td, 0);
	return (ENOTTY);
}

static int
sce_mbus_mmap(struct cdev *dev __unused, vm_ooffset_t *offset __unused,
    vm_size_t size __unused, vm_object_t *object __unused, int prot __unused)
{
	struct sce_mbus_file *file;
	int error = sce_mbus_get(curthread, &file);

	return (error != 0 ? error : EINVAL);
}

static struct cdevsw sce_mbus_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_mbus",
	.d_open = sce_mbus_open,
	.d_read = sce_mbus_read,
	.d_write = sce_mbus_write,
	.d_ioctl = sce_mbus_ioctl,
	.d_poll = sce_mbus_poll,
	.d_kqfilter = sce_mbus_kqfilter,
	.d_mmap_single = sce_mbus_mmap,
};

int
sce_mbus_load(void)
{
	struct make_dev_args args;
	int error;

	sce_mbus_nlogged = 0;
	sce_mbus_saturated = false;
	mtx_init(&sce_mbus_log_lock, "sce mbus diagnostics", NULL, MTX_DEF);
	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
	args.mda_devsw = &sce_mbus_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	args.mda_mode = 0600;
	error = make_dev_s(&args, &sce_mbus_dev, "mbus");
	if (error != 0)
		mtx_destroy(&sce_mbus_log_lock);
	return (error);
}

void
sce_mbus_unload(void)
{
	KASSERT(!sce_mbus_busy(), ("mbus unload with live descriptors"));
	if (sce_mbus_dev == NULL)
		return;
	destroy_dev(sce_mbus_dev);
	sce_mbus_dev = NULL;
	mtx_destroy(&sce_mbus_log_lock);
}
/* End of the handlers. */
