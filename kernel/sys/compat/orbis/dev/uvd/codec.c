/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Sony codec boot nodes: ownership, bounded diagnostics and scanin RAM.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/ioccom.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/proc.h>
#include <sys/sx.h>
#include <sys/sysent.h>
#include <vm/vm.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/dev/gc/graphics.h>
#include <compat/orbis/dev/uvd/codec.h>

static MALLOC_DEFINE(M_ORBIS_CODEC, "orbis codec", "inert codec files");
static struct sx codec_lock;
SX_SYSINIT(orbis_codec, &codec_lock, "orbis codec");
static struct cdev *codec_nodes[3];
static const char *const codec_names[] = {"uvd", "vce", "ajm"};
static u_int codec_refs;
#define CODEC_LOG_MAX 16
static u_long codec_unknown[3][CODEC_LOG_MAX];
static unsigned codec_nunknown[3], codec_saturated[3];
static bool codec_warned[3];

static bool
codec_sony(struct thread *td)
{
	return (sce_exec_sysvec != NULL && td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
orbis_codec_busy(void)
{
	return (atomic_load_acq_int(&codec_refs) != 0);
}

static void
codec_destroy(void *data)
{
	struct orbis_codec_file *file = data;

	sce_aspace_release(file->owner);
	free(file, M_ORBIS_CODEC);
	atomic_subtract_rel_int(&codec_refs, 1);
}

static int
codec_open(struct cdev *dev, int flags __unused, int fmt __unused,
    struct thread *td)
{
	struct orbis_codec_file *file;
	int error;

	if (!codec_sony(td))
		return (EPERM);
	atomic_add_acq_int(&codec_refs, 1);
	file = malloc(sizeof(*file), M_ORBIS_CODEC, M_WAITOK | M_ZERO);
	file->kind = dev2unit(dev);
	file->active = file->kind == 2; /* AJM context is the opening fd. */
	file->owner = sce_proc_get(td->td_proc)->aspace;
	sce_aspace_hold(file->owner);
	error = devfs_set_cdevpriv(file, codec_destroy);
	if (error != 0)
		codec_destroy(file);
	return (error);
}

static int
codec_file(struct thread *td, struct orbis_codec_file **file)
{
	void *data;
	int error;

	if (!codec_sony(td))
		return (EPERM);
	error = devfs_get_cdevpriv(&data);
	if (error != 0)
		return (error);
	*file = data;
	return ((*file)->owner == sce_proc_get(td->td_proc)->aspace ? 0 : EPERM);
}

static void
codec_diagnostic(struct thread *td, unsigned kind, u_long command)
{
	unsigned i;

	for (i = 0; i < codec_nunknown[kind]; i++)
		if (codec_unknown[kind][i] == command)
			return;
	if (i == CODEC_LOG_MAX) {
		if (codec_saturated[kind] != UINT_MAX)
			codec_saturated[kind]++;
		if (!codec_warned[kind])
			codec_warned[kind] = sce_unsupported(td, codec_names[kind],
			    "further unsupported requests not individually logged");
	} else if (sce_unsupported(td, codec_names[kind],
	    "ioctl %#lx size %lu: ENOTTY", command, (u_long)IOCPARM_LEN(command)))
		codec_unknown[kind][codec_nunknown[kind]++] = command;
}

static int
codec_ioctl(struct cdev *dev __unused, u_long command, caddr_t data,
    int flags __unused, struct thread *td)
{
	struct orbis_codec_file *file;
	int error;

	error = codec_file(td, &file);
	if (error != 0)
		return (error);
	/* Lock order: codec sx -> aspace sx -> VM map. Interruptible for
	 * fork1 SINGLE_BOUNDARY, as in the graphics boot devices. */
	error = sx_xlock_sig(&codec_lock);
	if (error != 0)
		return (error);
	switch (file->kind) {
	case 0:
		error = orbis_uvd_ioctl(file, command, data);
		break;
	case 1:
		error = orbis_vce_ioctl(file, command, data, td);
		break;
	default:
		error = orbis_ajm_ioctl(file, command, data);
		break;
	}
	if (error == ENOTTY)
		codec_diagnostic(td, file->kind, command);
	sx_xunlock(&codec_lock);
	return (error);
}

static int
codec_mmap(struct cdev *dev __unused, vm_ooffset_t *offset __unused,
    vm_size_t size __unused, vm_object_t *object __unused, int prot __unused)
{
	struct orbis_codec_file *file;
	int error;

	error = codec_file(curthread, &file);
	return (error != 0 ? error : EINVAL);
}

/* DCE caller closes its fd BEFORE mapping. Domain ownership, rather than
 * cdevpriv, keeps this inert page available across close/reopen. */
int
orbis_codec_scanin(struct thread *td, struct orbis_codec_scanin *reply)
{
	struct sce_aspace *space = sce_proc_get(td->td_proc)->aspace;
	struct sce_dmem_pool *pool = &space->dmem[space->mem->unit];
	struct sce_dmem_allocation *allocation;
	uint64_t offset;
	int error;

	error = orbis_graphics_aspace_xlock(space);
	if (error != 0)
		return (error);
	TAILQ_FOREACH(allocation, &pool->allocations, link)
		if (allocation->boot_scanin)
			break;
	if (allocation == NULL) {
		error = sce_dmem_carve(pool, 0, pool->capacity, 0x4000, 0x4000,
		    0, false, &offset);
		if (error != 0) {
			sx_xunlock(&space->lock);
			return (error);
		}
		TAILQ_FOREACH(allocation, &pool->allocations, link)
			if (allocation->start == offset)
				break;
		KASSERT(allocation != NULL, ("missing codec scanin allocation"));
		allocation->boot_scanin = true;
	}
	bzero(reply, sizeof(*reply));
	reply->token = allocation->start;
	reply->size = 0x4000; /* ASSUMED one empty scanin page. */
	sx_xunlock(&space->lock);
	return (0);
}

static struct cdevsw codec_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_codec",
	.d_open = codec_open,
	.d_ioctl = codec_ioctl,
	.d_mmap_single = codec_mmap,
};

void
orbis_codec_unload(void)
{
	unsigned i;

	KASSERT(!orbis_codec_busy(), ("codec files still live"));
	for (i = 0; i < nitems(codec_nodes); i++) {
		if (codec_nodes[i] != NULL)
			destroy_dev(codec_nodes[i]);
		codec_nodes[i] = NULL;
	}
}

int
orbis_codec_load(void)
{
	struct make_dev_args args;
	unsigned i;
	int error;

	bzero(codec_nunknown, sizeof(codec_nunknown));
	bzero(codec_saturated, sizeof(codec_saturated));
	bzero(codec_warned, sizeof(codec_warned));
	for (i = 0; i < nitems(codec_nodes); i++) {
		make_dev_args_init(&args);
		args.mda_devsw = &codec_cdevsw;
		args.mda_unit = i;
		args.mda_uid = UID_ROOT;
		args.mda_gid = GID_WHEEL;
		args.mda_mode = i == 2 ? 0644 : 0600; /* MEASURED retail. */
		args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
		error = make_dev_s(&args, &codec_nodes[i], "%s", codec_names[i]);
		if (error != 0) {
			orbis_codec_unload();
			return (error);
		}
	}
	return (0);
}
