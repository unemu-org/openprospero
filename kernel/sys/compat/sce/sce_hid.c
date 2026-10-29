/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Exact-jail HID control and authored one-pad state. READ transports and
 * ASSUMED policy: docs/research/s27-hid-state.md. No userspace input feed.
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
#include <sys/sx.h>
#include <sys/sysent.h>
#include <sys/uio.h>
#include <vm/vm.h>
#include <vm/vm_object.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_hid.h>
#include <compat/sce/sce_dynlib.h>

static MALLOC_DEFINE(M_SCEHID, "sce_hid", "Sony HID jail state");

/* Start of the handlers (host tests compile production code below). */
static struct cdev *sce_hid_dev;
static u_int sce_hid_refs;
static struct mtx sce_hid_lock;
struct sce_hid_file {
	struct prison *prison;
	struct sce_proc *owner; /* borrowed; live entries detach before release */
	uint64_t handle;
	uint8_t privilege[4];
};
static uint64_t sce_hid_next_handle;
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
	struct sce_hid_pad_sample current, history[SCE_HID_PAD_HISTORY];
	struct {
		uint64_t handle, cursor;
		sce_hid_pad_notify_t *notify;
		void *arg;
	} clients[SCE_HID_PAD_CLIENTS];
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
sce_hid_domain(struct prison *pr)
{
	struct sce_hid_domain *domain, *fresh;
	void **reserved;

	mtx_lock(&pr->pr_mtx);
	domain = osd_jail_get(pr, sce_hid_slot);
	mtx_unlock(&pr->pr_mtx);
	if (domain != NULL)
		return (domain);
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
	/* The caller holds this exact prison alive. */
	return (domain);
}

static uint64_t
sce_hid_time_us(void)
{
	struct timeval tv;

	getmicrouptime(&tv);
	return ((uint64_t)tv.tv_sec * 1000000 + tv.tv_usec);
}

int
sce_hid_pad_set(struct prison *pr, bool attached, uint32_t buttons)
{
	struct sce_hid_domain *domain;
	struct sce_hid_pad_sample *sample;
	bool topology;
	u_int i;

	if ((buttons & ~SCE_HID_PAD_BUTTONS) != 0 || (!attached && buttons != 0))
		return (EINVAL);
	domain = sce_hid_domain(pr);
	mtx_lock(&domain->lock);
	sample = &domain->current;
	if (sample->attached == attached && sample->buttons == buttons) {
		mtx_unlock(&domain->lock);
		return (0);
	}
	if (sample->sequence == UINT64_MAX ||
	    (attached && !sample->attached && sample->generation == UINT64_MAX)) {
		mtx_unlock(&domain->lock);
		return (EOVERFLOW);
	}
	if (attached && !sample->attached)
		sample->generation++;
	topology = sample->attached != attached;
	sample->sequence++;
	sample->time_us = sce_hid_time_us();
	sample->attached = attached;
	sample->buttons = buttons; /* detach always releases every button */
	domain->history[sample->sequence % SCE_HID_PAD_HISTORY] = *sample;
	if (topology) {
		for (i = 0; i < SCE_HID_PAD_CLIENTS; i++)
			if (domain->clients[i].notify != NULL)
				domain->clients[i].notify(domain->clients[i].arg,
				    sample);
	}
	mtx_unlock(&domain->lock);
	return (0);
}

int
sce_hid_pad_client_open(struct prison *pr, uint64_t *handle)
{
	struct sce_hid_domain *domain = sce_hid_domain(pr);
	u_int i;
	int error = EMFILE;

	/* Global -> domain is the only nested lock order. Never copy userspace
	 * memory under either lock. No handle reuse across close or jail death. */
	mtx_lock(&sce_hid_lock);
	mtx_lock(&domain->lock);
	for (i = 0; i < SCE_HID_PAD_CLIENTS; i++) {
		if (domain->clients[i].handle != 0)
			continue;
		if (sce_hid_next_handle == UINT64_MAX) {
			error = EOVERFLOW;
			break;
		}
		*handle = domain->clients[i].handle = ++sce_hid_next_handle;
		/* A late client can observe the current state without draining
		 * another client. This is internal history, not scePadRead ABI. */
		domain->clients[i].cursor = domain->current.sequence == 0 ? 0 :
		    domain->current.sequence - 1;
		atomic_add_acq_int(&sce_hid_refs, 1);
		error = 0;
		break;
	}
	mtx_unlock(&domain->lock);
	mtx_unlock(&sce_hid_lock);
	return (error);
}

int
sce_hid_pad_subscribe(struct prison *pr, uint64_t handle,
    sce_hid_pad_notify_t *notify, void *arg)
{
	struct sce_hid_domain *domain = sce_hid_domain(pr);
	u_int i;
	int error = EBADF;

	if (notify == NULL)
		return (EINVAL);
	mtx_lock(&domain->lock);
	for (i = 0; handle != 0 && i < SCE_HID_PAD_CLIENTS; i++) {
		if (domain->clients[i].handle != handle)
			continue;
		if (domain->clients[i].notify != NULL) {
			error = EBUSY;
			break;
		}
		domain->clients[i].notify = notify;
		domain->clients[i].arg = arg;
		/* Snapshot and subscription have no lost-transition window. */
		notify(arg, &domain->current);
		error = 0;
		break;
	}
	mtx_unlock(&domain->lock);
	return (error);
}

int
sce_hid_pad_client_close(struct prison *pr, uint64_t handle)
{
	struct sce_hid_domain *domain = sce_hid_domain(pr);
	u_int i;
	int error = EBADF;

	mtx_lock(&domain->lock);
	for (i = 0; handle != 0 && i < SCE_HID_PAD_CLIENTS; i++) {
		if (domain->clients[i].handle != handle)
			continue;
		memset(&domain->clients[i], 0, sizeof(domain->clients[i]));
		atomic_subtract_rel_int(&sce_hid_refs, 1);
		error = 0;
		break;
	}
	mtx_unlock(&domain->lock);
	return (error);
}

int
sce_hid_pad_read(struct prison *pr, uint64_t handle, bool history,
    struct sce_hid_pad_sample *out)
{
	struct sce_hid_domain *domain = sce_hid_domain(pr);
	uint64_t sequence, *cursor;
	u_int i;
	int error = EBADF;

	mtx_lock(&domain->lock);
	for (i = 0; handle != 0 && i < SCE_HID_PAD_CLIENTS; i++) {
		if (domain->clients[i].handle != handle)
			continue;
		if (!history) {
			*out = domain->current;
			error = 0;
			break;
		}
		cursor = &domain->clients[i].cursor;
		sequence = domain->current.sequence;
		if (*cursor == sequence) {
			error = EAGAIN;
			break;
		}
		if (sequence - *cursor > SCE_HID_PAD_HISTORY) {
			*cursor = sequence - 1;
			error = EOVERFLOW;
			break;
		}
		*out = domain->history[(++*cursor) % SCE_HID_PAD_HISTORY];
		error = 0;
		break;
	}
	mtx_unlock(&domain->lock);
	return (error);
}

/* Iteration takes sce_hid_lock -> cdevpriv_mtx -> prison/domain locks.
 * Callbacks never allocate or copy userspace memory: every file's domain
 * already exists. Devfs unlinks and drops cdevpriv_mtx before its destructor
 * takes sce_hid_lock; a closing file needs no further owner access. */
static int
sce_hid_file_detach(void *data, void *arg)
{
	struct sce_hid_file *file = data;

	if (file->owner == arg) {
		/* A live handle implies the domain exists: no allocation here. */
		if (file->handle != 0)
			(void)sce_hid_pad_client_close(file->prison, file->handle);
		file->handle = 0;
		file->owner = NULL;
		memset(file->privilege, 0, sizeof(file->privilege));
	}
	return (0);
}

void
sce_hid_detach(struct sce_proc *owner)
{
	if (sce_hid_dev == NULL)
		return;
	mtx_lock(&sce_hid_lock);
	(void)devfs_foreach_cdevpriv(sce_hid_dev, sce_hid_file_detach, owner);
	mtx_unlock(&sce_hid_lock);
}

static void
sce_hid_file_free(void *data)
{
	struct sce_hid_file *file = data;

	mtx_lock(&sce_hid_lock);
	if (file->handle != 0)
		(void)sce_hid_pad_client_close(file->prison, file->handle);
	mtx_unlock(&sce_hid_lock);
	prison_free(file->prison);
	free(file, M_SCEHID);
	atomic_subtract_rel_int(&sce_hid_refs, 1);
}

static int
sce_hid_file_inherit(void *data, void *arg)
{
	struct sce_hid_file *other = data, *file = arg;

	if (other != file && other->owner == file->owner &&
	    other->prison == file->prison) {
		memcpy(file->privilege, other->privilege, sizeof(file->privilege));
		return (1);
	}
	return (0);
}

static int
sce_hid_open(struct cdev *dev __unused, int flags __unused, int fmt __unused,
    struct thread *td)
{
	struct prison *pr = td->td_ucred->cr_prison;
	struct sce_hid_file *file;
	struct sce_proc *owner;
	int error;

	if (!sce_hid_orbis(td))
		return (EPERM);
	file = malloc(sizeof(*file), M_SCEHID, M_WAITOK | M_ZERO);
	error = sce_hid_pad_client_open(pr, &file->handle);
	if (error != 0) {
		free(file, M_SCEHID);
		return (error);
	}
	file->prison = pr;
	owner = sce_proc_get(td->td_proc);
	prison_hold(pr);
	atomic_add_acq_int(&sce_hid_refs, 1);
	error = devfs_set_cdevpriv(file, sce_hid_file_free);
	if (error != 0) {
		sce_hid_file_free(file);
		return (error);
	}
	/* Registration can sleep. A NULL owner hides this file from sibling
	 * inheritance/updates until owner and privileges are ready together.
	 * Exec/exit serialize against the image's in-flight open syscall. */
	mtx_lock(&sce_hid_lock);
	file->owner = owner;
	(void)devfs_foreach_cdevpriv(sce_hid_dev, sce_hid_file_inherit, file);
	mtx_unlock(&sce_hid_lock);
	return (0);
}

static int
sce_hid_file_share(void *data, void *arg)
{
	struct sce_hid_file *other = data, *file = arg;

	if (other != file && other->owner == file->owner &&
	    other->prison == file->prison)
		memcpy(other->privilege, file->privilege, sizeof(file->privilege));
	return (0);
}

static int
sce_hid_access(struct thread *td)
{
	struct sce_hid_file *file;
	struct sce_proc *owner;
	int error;

	if (!sce_hid_orbis(td))
		return (EPERM);
	error = devfs_get_cdevpriv((void **)&file);
	if (error != 0)
		return (error);
	/* A passed descriptor must not carry state across a jail attach. */
	if (file->prison != td->td_ucred->cr_prison)
		return (EXDEV);
	owner = sce_proc_get(td->td_proc);
	mtx_lock(&sce_hid_lock);
	error = file->owner == owner ? 0 : EBADF;
	mtx_unlock(&sce_hid_lock);
	return (error);
}

static bool
sce_hid_system(struct thread *td)
{
	struct sce_proc *sp = sce_proc_get(td->td_proc);
	bool system;

	sx_slock(&sp->lock);
	system = !sp->title;
	sx_sunlock(&sp->lock);
	return (system);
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
	struct sce_hid_file *file;
	struct sce_hid_pad_sample sample;
	const struct sce_hid_idle_request *idle;
	const struct sce_hid_privilege_request *privilege;
	const struct sce_hid_device_request *query;
	uint64_t elapsed, now;
	int error, i;

	error = sce_hid_access(td);
	if (error != 0)
		return (error);
	if (cmd == FIONBIO || cmd == FIOASYNC)
		return (0);
	(void)devfs_get_cdevpriv((void **)&file); /* access checked above */
	if (cmd == SCE_HID_IDLE) {
		idle = (const void *)data;
		/* Only Pad selector 3 is sourced for this command. The trailing
		 * word is uninitialized wrapper padding. Units are ASSUMED us. */
		if (idle->selector != 3)
			return (EINVAL);
		error = sce_hid_pad_read(file->prison, file->handle, false, &sample);
		if (error != 0)
			return (error);
		if (!sample.attached)
			return (ENODEV);
		now = sce_hid_time_us();
		elapsed = now >= sample.time_us ? now - sample.time_us : 0;
		return (copyout(&elapsed, (void *)(uintptr_t)idle->address,
		    sizeof(elapsed)));
	}
	if (cmd == SCE_HID_PRIVILEGE) {
		privilege = (const void *)data;
		/* READ Pad=3, Keyboard=1. Other selectors/levels are unadmitted.
		 * ASSUMED boolean interception policy, system profiles only.
		 * This never changes credentials or grants system authority. */
		if ((privilege->selector != 1 && privilege->selector != 3) ||
		    privilege->level > 1)
			return (EINVAL);
		if (!sce_hid_system(td))
			return (EPERM);
		mtx_lock(&sce_hid_lock);
		file->privilege[privilege->selector] = privilege->level;
		(void)devfs_foreach_cdevpriv(sce_hid_dev, sce_hid_file_share, file);
		mtx_unlock(&sce_hid_lock);
		return (0);
	}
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
		/* ASSUMED: focus routing belongs to the existing system profiles,
		 * not to a title that can open the device. */
		if (!sce_hid_system(td))
			return (EPERM);
		domain = sce_hid_domain(file->prison);
		mtx_lock(&domain->lock);
		domain->focus[request->application][request->selector] = focus;
		mtx_unlock(&domain->lock);
		return (0);
	}
	/* MEASURED installed title, key 0/subtype 1: EPERM. This establishes
	 * only that query's refusal; valid device keys/layouts remain OPEN. */
	if (cmd == SCE_HID_BATTERY) {
		query = (const void *)data;
		if (query->device_id == 0 && query->subtype == 1 &&
		    !sce_hid_system(td))
			return (EPERM);
	}
	/* READ device-id getters, not focus queries. No raw physical-device
	 * key/layout is admitted yet, even when internal state is attached.
	 * ASSUMED ENODEV, no nested output touched. */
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
	sce_hid_next_handle = 0;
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
