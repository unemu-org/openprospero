/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Sony-only boot graphics devices: lifetime, RAM, admission and diagnostics.
 * No callbacks from their VM objects; optional runtime completion is in gc/dce_exec.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/file.h>
#include <sys/ioccom.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mman.h>
#include <sys/proc.h>
#include <sys/rwlock.h>
#include <sys/sdt.h>
#include <sys/sx.h>
#include <sys/sysent.h>
#include <sys/vnode.h>
#include <vm/vm.h>
#include <vm/pmap.h>
#include <vm/vm_map.h>
#include <vm/vm_object.h>
#include <vm/vm_page.h>
#include <vm/vm_pager.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/orbis/dev/gc/graphics.h>

static MALLOC_DEFINE(M_ORBIS_GRAPHICS, "orbis graphics", "boot graphics files");
static struct sx graphics_lock;
SX_SYSINIT(orbis_graphics, &graphics_lock, "orbis graphics");

void orbis_graphics_enter(void) { sx_xlock(&graphics_lock); }
void orbis_graphics_leave(void) { sx_xunlock(&graphics_lock); }
void orbis_graphics_wait(void *chan) { (void)sx_sleep(chan, &graphics_lock, 0, "gpuctrl", 0); }
static struct cdev *graphics_nodes[3];
static const char *const graphics_names[] = {"gc", "gbase", "dce"};
static u_int graphics_refs;
#define GRAPHICS_LOG_MAX 16
static u_long graphics_unknown[3][GRAPHICS_LOG_MAX];
static unsigned graphics_nunknown[3], graphics_saturated[3];
static bool graphics_warned[3];

SDT_PROVIDER_DECLARE(sce);
SDT_PROBE_DEFINE4(sce, , , gpu__op, "char *", "char *", "uint64_t", "uint64_t *");
void
orbis_graphics_trace(enum orbis_graphics_kind kind, const char *phase,
    uint64_t command, uint64_t *words)
{
	SDT_PROBE4(sce, , , gpu__op, graphics_names[kind], phase, command, words);
}

static bool
graphics_sony(struct thread *td)
{
	return (sce_exec_sysvec != NULL && td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
orbis_graphics_busy(void)
{
	return (atomic_load_acq_int(&graphics_refs) != 0 || orbis_gc_pinned());
}

static void
graphics_destroy(void *data)
{
	struct orbis_graphics_file *file = data;

	sx_xlock(&graphics_lock);
	orbis_gc_queue_destroy(file);
	orbis_dce_destroy(file);
	sx_xunlock(&graphics_lock);
	vm_object_deallocate(file->ram);
	sce_aspace_release(file->owner);
	free(file, M_ORBIS_GRAPHICS);
	atomic_subtract_rel_int(&graphics_refs, 1);
}

static int
graphics_open(struct cdev *dev, int flags __unused, int fmt __unused,
    struct thread *td)
{
	struct orbis_graphics_file *file;
	int error;

	if (!graphics_sony(td))
		return (EPERM);
	atomic_add_acq_int(&graphics_refs, 1);
	file = malloc(sizeof(*file), M_ORBIS_GRAPHICS, M_WAITOK | M_ZERO);
	file->kind = dev2unit(dev);
	file->owner = sce_proc_get(td->td_proc)->aspace;
	sce_aspace_hold(file->owner);
	/* ASSUMED per-open RAM layout. OBJT_PHYS is demand-zero shared RAM,
	 * not MMIO. VM references preserve aliases after the last close. */
	file->ram = vm_pager_allocate(OBJT_PHYS, NULL,
	    ORBIS_GPU_PAGE * (file->kind == ORBIS_DCE ? 8 : 1),
	    VM_PROT_DEFAULT, 0, td->td_ucred);
	if (file->ram == NULL) {
		sce_aspace_release(file->owner);
		free(file, M_ORBIS_GRAPHICS);
		atomic_subtract_rel_int(&graphics_refs, 1);
		return (ENOMEM);
	}
	error = devfs_set_cdevpriv(file, graphics_destroy);
	if (error != 0)
		graphics_destroy(file);
	return (error);
}

static int
graphics_file(struct thread *td, struct orbis_graphics_file **file)
{
	void *data;
	int error;

	if (!graphics_sony(td))
		return (EPERM);
	error = devfs_get_cdevpriv(&data);
	if (error != 0)
		return (error);
	*file = data;
	/* Hold owner until last close, preventing identity reuse. Copying fork
	 * and either exec cannot use an inherited file in a different aspace.
	 * RFMEM retains the shared aspace and may use it until exec. */
	return ((*file)->owner == sce_proc_get(td->td_proc)->aspace ? 0 : EPERM);
}

static void
graphics_diagnostic(struct thread *td, unsigned kind, u_long command)
{
	unsigned i;

	for (i = 0; i < graphics_nunknown[kind]; i++)
		if (graphics_unknown[kind][i] == command)
			return;
	if (i == GRAPHICS_LOG_MAX) {
		if (graphics_saturated[kind] != UINT_MAX)
			graphics_saturated[kind]++;
		if (!graphics_warned[kind])
			graphics_warned[kind] = sce_unsupported(td, graphics_names[kind],
			    "further unsupported requests not individually logged");
	} else if (sce_unsupported(td, graphics_names[kind],
	    "ioctl %#lx size %lu: ENOTTY", command, (u_long)IOCPARM_LEN(command)))
		graphics_unknown[kind][graphics_nunknown[kind]++] = command;
}

static int
graphics_ioctl(struct cdev *dev __unused, u_long command, caddr_t data,
    int flags __unused, struct thread *td)
{
	struct orbis_graphics_file *file;
	uint64_t words[8] = {IOCPARM_LEN(command), command & IOC_DIRMASK};
	int error, restart;

	error = graphics_file(td, &file);
	if (error != 0)
		return (error);
	if (command & IOC_IN)
		memcpy(words + 4, data, MIN(IOCPARM_LEN(command), 32));
	/* Interruptible, so fork1's SINGLE_BOUNDARY can always suspend a caller
	 * here. Nothing below sleeps on the copying-fork gate while holding
	 * graphics sx or a reservation (orbis_graphics_aspace_xlock), so later
	 * reacquisitions and control waits need not be interruptible. */
	error = sx_xlock_sig(&graphics_lock);
	if (error != 0)
		return (error);
	switch (file->kind) {
	case ORBIS_GC:
		error = orbis_gc_ioctl(file, command, data, td);
		break;
	case ORBIS_GBASE:
		error = orbis_gbase_ioctl(command, data);
		break;
	case ORBIS_DCE:
		error = orbis_dce_ioctl(file, command, data, td);
		break;
	default:
		error = ENOTTY;
	}
	if (error == ENOTTY)
		graphics_diagnostic(td, file->kind, command);
	words[2] = error;
	orbis_graphics_trace(file->kind, "ioctl", command, words);
	sx_xunlock(&graphics_lock);
	/* A closed copying-fork gate unwound the request. Await the gate here,
	 * owning nothing, so the restart does not spin until the fork is done.
	 * An interruption of this wait replaces ERESTART (SA_RESTART rules). */
	if (error == ERESTART) {
		restart = sce_aspace_xlock(file->owner);
		if (restart == 0)
			sx_xunlock(&file->owner->lock);
		else
			error = restart;
	}
	return (error);
}

static int
graphics_mmap(struct cdev *dev __unused, vm_ooffset_t *offset, vm_size_t size,
    vm_object_t *object, int prot)
{
	struct orbis_graphics_file *file;
	int error;

	error = graphics_file(curthread, &file);
	if (error != 0)
		return (error);
	/* 477 holds aspace sx: never acquire graphics sx here. All fields read
	 * below are immutable, and the fd operation holds cdevpriv alive. */
	if (file->owner->dmem_mapper != curthread ||
	    (file->owner->dmem_map_flags & (MAP_SHARED | MAP_PRIVATE)) != MAP_SHARED ||
	    size != ORBIS_GPU_PAGE || (*offset % ORBIS_GPU_PAGE) != 0 ||
	    *offset >= ORBIS_GPU_PAGE * (file->kind == ORBIS_DCE ? 8 : 1) ||
	    (prot & VM_PROT_EXECUTE) != 0)
		return (EINVAL);
	vm_object_reference(file->ram);
	*object = file->ram;
	return (0);
}

/* Exclusive aspace sx for graphics code, with or without graphics sx held.
 * Below graphics_ioctl() nothing sleeps on the copying-fork gate. fork1()
 * single-threads the forking process at SINGLE_BOUNDARY when a process-group
 * signal races it (kern_fork.c), which aborts only interruptible sleeps. A
 * sibling waiting uninterruptibly for something a gate sleeper holds (graphics
 * sx, an image control in orbis_gpu_control_begin(), possibly from another
 * process's last close) would never reach the boundary: fork1, the gate and
 * that reservation would wait on each other forever. With graphics sx held a
 * closed gate therefore returns ERESTART at once: callers unwind every
 * reservation, as for any interruption, and graphics_ioctl() awaits the gate
 * owning nothing before the request restarts. On success the caller owns sa,
 * gate open; on error it owns no aspace lock. */
int
orbis_graphics_aspace_xlock(struct sce_aspace *sa)
{
	int error;

	if (!sx_xlocked(&graphics_lock))
		return (sce_aspace_xlock(sa));
	error = sce_aspace_xlock_nowait(sa);
	return (error == EWOULDBLOCK ? ERESTART : error);
}

/* A snapshot validation, not a pin or a promise of future execution. Check
 * BOTH Sony GPU attributes and live VM coverage; CPU PROT_NONE is valid. */
int
orbis_graphics_range(struct thread *td, uint64_t address, uint64_t size,
    int gpu_prot, bool ib)
{
	struct sce_aspace *space = sce_proc_get(td->td_proc)->aspace;
	struct sce_mmap_attr *attr;
	vm_map_t map = &td->td_proc->p_vmspace->vm_map;
	vm_map_entry_t entry;
	uint64_t cursor, end;
	int error;

	if (address == 0 || size == 0 || size > UINT64_MAX - address ||
	    (ib && (address >= (1ULL << 40) || size > (1ULL << 40) - address)))
		return (EINVAL);
	end = address + size;
	error = orbis_graphics_aspace_xlock(space);
	if (error != 0)
		return (error);
	cursor = address;
	TAILQ_FOREACH(attr, &space->mmap_attrs, link) {
		if (attr->end <= cursor)
			continue;
		if (attr->start > cursor || (attr->gpu_prot & gpu_prot) != gpu_prot ||
		    attr->kind == SCE_MMAP_RESERVATION ||
		    (attr->kind == SCE_MMAP_POOL && !attr->committed))
			break;
		cursor = MIN(end, attr->end);
		if (cursor == end)
			break;
	}
	error = cursor == end ? 0 : EACCES;
	vm_map_lock_read(map);
	if (error == 0 && (!vm_map_range_valid(map, address, end) ||
	    !vm_map_lookup_entry(map, address, &entry)))
		error = EFAULT;
	cursor = address;
	while (error == 0 && cursor < end) {
		if (entry == &map->header || entry->start > cursor ||
		    (entry->eflags & (MAP_ENTRY_GUARD | MAP_ENTRY_IS_SUB_MAP)) != 0) {
			error = EFAULT;
			break;
		}
		cursor = MIN(end, entry->end);
		entry = vm_map_entry_succ(entry);
	}
	vm_map_unlock_read(map);
	sx_xunlock(&space->lock);
	return (error);
}

static struct cdevsw graphics_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_graphics",
	.d_open = graphics_open,
	.d_ioctl = graphics_ioctl,
	.d_mmap_single = graphics_mmap,
};

/* Classify a held file, never a pathname or a potentially reused fd. */
bool
orbis_graphics_device(struct file *fp)
{
	struct cdevsw *dsw;
	struct cdev *dev;
	bool graphics;
	int ref;

	if (fp->f_type != DTYPE_VNODE || fp->f_vnode == NULL ||
	    fp->f_vnode->v_type != VCHR)
		return (false);
	dsw = devvn_refthread(fp->f_vnode, &dev, &ref);
	if (dsw == NULL)
		return (false);
	graphics = dsw == &graphics_cdevsw;
	dev_relthread(dev, ref);
	return (graphics);
}

void
orbis_graphics_unload(void)
{
	unsigned i;

	KASSERT(!orbis_graphics_busy(), ("graphics files still live"));
	orbis_gc_service_unload();
	for (i = 0; i < nitems(graphics_nodes); i++) {
		if (graphics_nodes[i] != NULL)
			destroy_dev(graphics_nodes[i]);
		graphics_nodes[i] = NULL;
	}
}

int
orbis_graphics_load(void)
{
	struct make_dev_args args;
	unsigned i;
	int error;

	bzero(graphics_nunknown, sizeof(graphics_nunknown));
	bzero(graphics_saturated, sizeof(graphics_saturated));
	bzero(graphics_warned, sizeof(graphics_warned));
	orbis_gbase_reset();
	error = orbis_gc_service_load();
	if (error != 0) return (error);
	for (i = 0; i < nitems(graphics_nodes); i++) {
		make_dev_args_init(&args);
		args.mda_devsw = &graphics_cdevsw;
		args.mda_unit = i;
		args.mda_uid = UID_ROOT;
		args.mda_gid = GID_WHEEL;
		args.mda_mode = 0600;
		args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
		error = make_dev_s(&args, &graphics_nodes[i], "%s", graphics_names[i]);
		if (error != 0) {
			orbis_graphics_unload();
			return (error);
		}
	}
	return (0);
}
