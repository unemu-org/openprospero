/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Inert headless scan-in: registered backing, no producer, DMA or frame events.
 * READ ABI and explicit ASSUMED policy: docs/research/t2-av-devices.md.
 * Lock order: scanin sx -> aspace sx -> VM map -> object. No user copy under sx.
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
#include <sys/poll.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/sysent.h>
#include <sys/uio.h>
#include <vm/vm.h>
#include <vm/vm_object.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_scanin.h>

static MALLOC_DEFINE(M_SCESCANIN, "sce_scanin", "Orbis scan-in descriptors");

/* Start of the handlers (host tests compile production code below). */
struct sce_scanin_file {
	TAILQ_ENTRY(sce_scanin_file) link;
	struct sce_proc *owner; /* borrowed; sce_proc_free detaches before release */
	struct sce_dmem_registration *registration;
	bool initialized;
};
static TAILQ_HEAD(, sce_scanin_file) sce_scanin_files =
    TAILQ_HEAD_INITIALIZER(sce_scanin_files);
static struct sx sce_scanin_lock;
SX_SYSINIT(sce_scanin, &sce_scanin_lock, "sce scanin");
static struct cdev *sce_scanin_dev;
static u_int sce_scanin_refs;
static u_int sce_scanin_logged[65536 / 32];

static bool
sce_scanin_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
sce_scanin_busy(void)
{
	return (atomic_load_acq_int(&sce_scanin_refs) != 0);
}

static void
sce_scanin_reset(struct sce_scanin_file *file)
{
	sx_assert(&sce_scanin_lock, SA_XLOCKED);
	sce_dmem_unregister(file->registration);
	file->registration = NULL;
	file->initialized = false;
}

void
sce_scanin_detach(struct sce_proc *owner)
{
	struct sce_scanin_file *file;

	/* Handles inherited/passed descriptors as well as close-on-exec files.
	 * No reference cycle: an owner exit clears the borrowed pointer and hold. */
	sx_xlock(&sce_scanin_lock);
	TAILQ_FOREACH(file, &sce_scanin_files, link) {
		if (file->owner == owner) {
			sce_scanin_reset(file);
			file->owner = NULL;
		}
	}
	sx_xunlock(&sce_scanin_lock);
}

static void
sce_scanin_file_free(void *data)
{
	struct sce_scanin_file *file = data;

	sx_xlock(&sce_scanin_lock);
	sce_scanin_reset(file);
	TAILQ_REMOVE(&sce_scanin_files, file, link);
	sx_xunlock(&sce_scanin_lock);
	free(file, M_SCESCANIN);
	atomic_subtract_rel_int(&sce_scanin_refs, 1);
}

static int
sce_scanin_open(struct cdev *dev __unused, int flags, int fmt __unused,
    struct thread *td)
{
	struct sce_scanin_file *file;
	int error;

	if (!sce_scanin_orbis(td))
		return (EPERM);
	if ((flags & (FREAD | FWRITE)) != (FREAD | FWRITE))
		return (EACCES);
	file = malloc(sizeof(*file), M_SCESCANIN, M_WAITOK | M_ZERO);
	file->owner = sce_proc_get(td->td_proc);
	sx_xlock(&sce_scanin_lock);
	TAILQ_INSERT_TAIL(&sce_scanin_files, file, link);
	atomic_add_acq_int(&sce_scanin_refs, 1);
	sx_xunlock(&sce_scanin_lock);
	error = devfs_set_cdevpriv(file, sce_scanin_file_free);
	if (error != 0)
		sce_scanin_file_free(file);
	return (error);
}

/* Returns with the device sx held on success. */
static int
sce_scanin_get(struct thread *td, struct sce_scanin_file **out)
{
	struct sce_scanin_file *file;
	void *data;
	int error;

	if (!sce_scanin_orbis(td))
		return (EPERM);
	error = devfs_get_cdevpriv(&data);
	if (error != 0)
		return (error);
	file = data;
	sx_xlock(&sce_scanin_lock);
	if (file->owner != sce_proc_get(td->td_proc)) {
		sx_xunlock(&sce_scanin_lock);
		return (EPERM);
	}
	*out = file;
	return (0);
}

static int
sce_scanin_validate(const struct sce_scanin_buffers *arg)
{
	const uint8_t *bytes = (const void *)arg;
	uint64_t stride, secondary_stride, base, next;
	uint32_t checksum = 0x811c9dc5U;
	u_int i, count;
	bool planar;

	for (i = 0; i < sizeof(*arg); i++)
		checksum = (checksum * 0x01000193U) ^
		    (i < __offsetof(struct sce_scanin_buffers, checksum) ? bytes[i] : 0);
	if (checksum != arg->checksum || arg->align != 0x200000 ||
	    (arg->token & (arg->align - 1)) != 0 || arg->zero != 0 ||
	    arg->width_duplicate != arg->width)
		return (EINVAL);
	/* Accept only the complete geometries actually constructed by 11.00.
	 * In particular, width_duplicate is not an invented slot count. */
	planar = true;
	if (arg->len == 0x600000 && arg->width == 1280 &&
	    arg->height == 720 && arg->pitch == 1280)
		count = 4;
	else if (arg->len == 0x1800000 && arg->width == 1920 &&
	    arg->height == 1080 && arg->pitch == 1920)
		count = 8;
	else if (arg->len == 0x2000000 && arg->width == 1920 &&
	    arg->height == 1080 && arg->pitch == 7680) {
		count = 4;
		planar = false;
	} else
		return (EINVAL);
	base = arg->primary[0];
	if (base == 0 || (base & (arg->align - 1)) != 0 ||
	    base > UINTPTR_MAX - arg->len)
		return (EINVAL);
	stride = (uint64_t)arg->height * arg->pitch;
	secondary_stride = (uint64_t)arg->width * arg->height / 2;
	for (i = 0; i < 8; i++) {
		if (i >= count) {
			if (arg->primary[i] != 0 || arg->secondary[i] != 0)
				return (EINVAL);
			continue;
		}
		next = planar ? base + count * stride + i * secondary_stride :
		    base + i * stride + (uint64_t)arg->width * arg->height;
		if (arg->primary[i] != base + i * stride ||
		    arg->secondary[i] != next || next >= base + arg->len ||
		    (i + 1) * stride > arg->len)
			return (EINVAL);
	}
	return (0);
}

static int
sce_scanin_ioctl(struct cdev *dev __unused, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	const struct sce_scanin_buffers *buffers;
	const struct sce_scanin_control *control;
	struct sce_scanin_file *file;
	u_int i, slot;
	int error;

	error = sce_scanin_get(td, &file);
	if (error != 0)
		return (error);
	switch (cmd) {
	case FIONBIO:
	case FIOASYNC:
		error = 0;
		break;
	case SCE_SCANIN_REGISTER:
		buffers = (const void *)data;
		if (file->registration != NULL) {
			error = EBUSY;
			break;
		}
		error = sce_scanin_validate(buffers);
		if (error == 0)
			error = sce_dmem_register(td, file->owner->aspace->mem->unit,
			    buffers->token, buffers->len,
			    buffers->primary[0], 3, &file->registration);
		break;
	case SCE_SCANIN_UNREGISTER:
		if (*(const uint32_t *)data != 0) {
			error = EINVAL;
			break;
		}
		sce_scanin_reset(file);
		break;
	case SCE_SCANIN_INITIALIZE:
		control = (const void *)data;
		if (file->registration == NULL) {
			error = EINVAL;
			break;
		}
		for (i = 0; i < 8; i++)
			if (control->word[i] != 0)
				break;
		if (i != 8) {
			error = EINVAL;
			break;
		}
		/* ASSUMED: accept the caller's zero initializer after registration,
		 * leave zero output, arm no engine and generate no frames/events. */
		file->initialized = true;
		break;
	case SCE_SCANIN_CONTROL:
		control = (const void *)data;
		if (control->word[0] == 0 || control->word[0] == 4 ||
		    control->word[0] == 7) {
			/* READ caller handles ENODEV. ASSUMED no headless producer. */
			error = ENODEV;
			break;
		}
		/* Known stop forms succeed because this engine is always idle. */
		if (control->word[0] == 1 || control->word[0] == 5 ||
		    control->word[0] == 8) {
			if (control->word[1] > (control->word[0] == 1 ? 0U : 1U)) {
				error = EINVAL;
				break;
			}
			for (i = 2; i < 8; i++)
				if (control->word[i] != 0)
					break;
			error = i == 8 ? 0 : EINVAL;
			break;
		}
		/* FALLTHROUGH */
	default:
		slot = cmd & 0xffff;
		if (!atomic_testandset_int(&sce_scanin_logged[slot / 32], slot % 32))
			sce_unsupported(td, "scanin", "ioctl %#lx size %lu: "
			    "not implemented, ENOTTY", cmd, (u_long)IOCPARM_LEN(cmd));
		error = ENOTTY;
		break;
	}
	sx_xunlock(&sce_scanin_lock);
	return (error);
}

static int
sce_scanin_stream(struct cdev *dev __unused, struct uio *uio,
    int flags __unused)
{
	struct sce_scanin_file *file;
	int error;

	error = sce_scanin_get(uio->uio_td, &file);
	if (error != 0)
		return (error);
	sx_xunlock(&sce_scanin_lock);
	return (ENODEV);
}

static int
sce_scanin_poll(struct cdev *dev __unused, int events __unused,
    struct thread *td)
{
	struct sce_scanin_file *file;

	if (sce_scanin_get(td, &file) != 0)
		return (POLLERR);
	sx_xunlock(&sce_scanin_lock);
	return (0);
}

static int
sce_scanin_kqfilter(struct cdev *dev __unused, struct knote *kn __unused)
{
	struct sce_scanin_file *file;
	int error;

	error = sce_scanin_get(curthread, &file);
	if (error != 0)
		return (error);
	sx_xunlock(&sce_scanin_lock);
	return (ENODEV);
}

static int
sce_scanin_mmap(struct cdev *dev __unused, vm_ooffset_t *offset __unused,
    vm_size_t size __unused, vm_object_t *object __unused, int prot __unused)
{
	struct sce_scanin_file *file;
	int error;

	error = sce_scanin_get(curthread, &file);
	if (error != 0)
		return (error);
	sx_xunlock(&sce_scanin_lock);
	return (EINVAL);
}

static struct cdevsw sce_scanin_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_scanin",
	.d_open = sce_scanin_open,
	.d_read = sce_scanin_stream,
	.d_write = sce_scanin_stream,
	.d_ioctl = sce_scanin_ioctl,
	.d_poll = sce_scanin_poll,
	.d_kqfilter = sce_scanin_kqfilter,
	.d_mmap_single = sce_scanin_mmap,
};

int
sce_scanin_load(void)
{
	struct make_dev_args args;

	bzero(sce_scanin_logged, sizeof(sce_scanin_logged));
	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
	args.mda_devsw = &sce_scanin_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	args.mda_mode = 0600;
	return (make_dev_s(&args, &sce_scanin_dev, "scanin"));
}

void
sce_scanin_unload(void)
{
	KASSERT(!sce_scanin_busy(), ("scanin unload with live descriptors"));
	if (sce_scanin_dev != NULL) {
		destroy_dev(sce_scanin_dev);
		sce_scanin_dev = NULL;
	}
}
/* End of the handlers. */
