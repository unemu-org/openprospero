/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Disconnected HMD boot devices. Retail record: t2_hmd_readonly.expected.
 * Immutable shared status/menu settings; no headset, sensors or distortion.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/file.h>
#include <sys/ioccom.h>
#include <sys/lock.h>
#include <sys/mman.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/rwlock.h>
#include <sys/sysent.h>
#include <sys/uio.h>
#include <sys/vnode.h>
#include <vm/vm.h>
#include <vm/pmap.h>
#include <vm/vm_object.h>
#include <vm/vm_page.h>
#include <vm/vm_pager.h>
#include <machine/atomic.h>
#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_hmd.h>

/* Start of the handlers (host tests execute production code below). */
static struct cdev *sce_hmd_nodes[4];
static const char *const sce_hmd_names[] = {
	"hmd_cmd", "hmd_snsr", "hmd_3da", "hmd_dist"
};
static vm_object_t sce_hmd_status;
static u_int sce_hmd_refs;
static struct mtx sce_hmd_lock;
#define SCE_HMD_LOG_MAX 16
static u_long sce_hmd_logged[4][SCE_HMD_LOG_MAX];
static u_int sce_hmd_nlogged[4];
static bool sce_hmd_saturated[4];
#define SCE_HMD_GET_MENU_SETTING 0x8008a018UL
/* MEASURED t2_hmd_ioctl_readonly.expected: the owner's current menu settings.
 * ASSUMED boot default, not a measured factory default. One immutable
 * kernel-held record for all openers; setters await an owner decision. */
static const uint8_t sce_hmd_menu_setting[16] = {
	0x40, 0x24, 0x19, 0x14, 0, 0, 0, 0, 0, 0, 0x20, 0, 0, 0, 0, 0
};

static bool
sce_hmd_orbis(struct thread *td)
{

	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
sce_hmd_busy(void)
{

	return (atomic_load_acq_int(&sce_hmd_refs) != 0);
}

static void
sce_hmd_file_free(void *data __unused)
{

	atomic_subtract_rel_int(&sce_hmd_refs, 1);
}

static int
sce_hmd_open(struct cdev *dev, int flags __unused, int fmt __unused,
    struct thread *td)
{
	int error;

	if (!sce_hmd_orbis(td))
		return (EPERM);
	/* Non-exclusive. Descriptors pin module text after passing/native exec. */
	atomic_add_acq_int(&sce_hmd_refs, 1);
	error = devfs_set_cdevpriv(dev, sce_hmd_file_free);
	if (error != 0)
		sce_hmd_file_free(dev);
	return (error);
}

static int
sce_hmd_ioctl(struct cdev *dev, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	uint64_t address;
	u_int kind, i;

	if (!sce_hmd_orbis(td))
		return (EPERM);
	kind = dev2unit(dev);
	if (kind == 0 && cmd == SCE_HMD_GET_MENU_SETTING) {
		/* IOC_IN: sys_ioctl already copied in the eight-byte pointer slot.
		 * Only the nested caller buffer receives output; copyout supplies
		 * EFAULT for an inaccessible destination, as on other Sony nodes. */
		memcpy(&address, data, sizeof(address));
		return (copyout(sce_hmd_menu_setting, (void *)(uintptr_t)address,
		    sizeof(sce_hmd_menu_setting)));
	}
	mtx_lock(&sce_hmd_lock);
	for (i = 0; i < sce_hmd_nlogged[kind]; i++)
		if (sce_hmd_logged[kind][i] == cmd)
			goto out;
	if (i < SCE_HMD_LOG_MAX) {
		if (sce_unsupported(td, sce_hmd_names[kind],
		    "ioctl %#lx size %lu: ENOTTY", cmd, (u_long)IOCPARM_LEN(cmd)))
			sce_hmd_logged[kind][sce_hmd_nlogged[kind]++] = cmd;
	} else if (!sce_hmd_saturated[kind])
		sce_hmd_saturated[kind] = sce_unsupported(td, sce_hmd_names[kind],
		    "further unsupported commands not individually logged");
out:
	mtx_unlock(&sce_hmd_lock);
	return (ENOTTY);
}

static int
sce_hmd_stream(struct cdev *dev __unused, struct uio *uio,
    int flags __unused)
{

	return (sce_hmd_orbis(uio->uio_td) ? ENODEV : EPERM);
}

static int
sce_hmd_mmap(struct cdev *dev, vm_ooffset_t *offset, vm_size_t size,
    vm_object_t *object, int prot)
{
	struct sce_aspace *space;

	if (!sce_hmd_orbis(curthread))
		return (EPERM);
	space = sce_proc_get(curthread->td_proc)->aspace;
	/* 477 owns this context. Native inherited fds cannot map our page.
	 * sce_vm also sets/checks the maximum protection on the held file. */
	if ((prot & ~VM_PROT_READ) != 0)
		return (EACCES);
	if (dev2unit(dev) != 3 || space->dmem_mapper != curthread ||
	    (space->dmem_map_flags & (MAP_SHARED | MAP_PRIVATE)) != MAP_SHARED ||
	    space->dmem_map_offset != 0 || *offset != 0 ||
	    space->dmem_map_len != SCE_HMD_STATUS_SIZE || size != SCE_HMD_STATUS_SIZE)
		return (EINVAL);
	vm_object_reference(sce_hmd_status);
	*object = sce_hmd_status;
	return (0);
}

static struct cdevsw sce_hmd_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_hmd",
	.d_open = sce_hmd_open,
	.d_read = sce_hmd_stream,
	.d_write = sce_hmd_stream,
	.d_ioctl = sce_hmd_ioctl,
	.d_mmap_single = sce_hmd_mmap,
};

bool
sce_hmd_device(struct file *fp)
{
	struct cdevsw *dsw;
	struct cdev *dev;
	bool hmd;
	int ref;

	if (fp->f_type != DTYPE_VNODE || fp->f_vnode == NULL ||
	    fp->f_vnode->v_type != VCHR)
		return (false);
	dsw = devvn_refthread(fp->f_vnode, &dev, &ref);
	if (dsw == NULL)
		return (false);
	hmd = dsw == &sce_hmd_cdevsw;
	dev_relthread(dev, ref);
	return (hmd);
}

void
sce_hmd_unload(void)
{

	KASSERT(!sce_hmd_busy(), ("hmd unload with live descriptors"));
	for (u_int i = 0; i < nitems(sce_hmd_nodes); i++) {
		if (sce_hmd_nodes[i] != NULL) {
			destroy_dev(sce_hmd_nodes[i]);
			sce_hmd_nodes[i] = NULL;
		}
	}
	if (sce_hmd_status != NULL) {
		/* VM mappings retain their own refs, with no module callbacks. */
		vm_object_deallocate(sce_hmd_status);
		sce_hmd_status = NULL;
	}
	mtx_destroy(&sce_hmd_lock);
}

int
sce_hmd_load(void)
{
	struct make_dev_args args;
	vm_page_t page;
	vm_offset_t va;
	int error;

	mtx_init(&sce_hmd_lock, "sce hmd", NULL, MTX_DEF);
	bzero(sce_hmd_nlogged, sizeof(sce_hmd_nlogged));
	bzero(sce_hmd_saturated, sizeof(sce_hmd_saturated));
	/* One kernel-owned 16 KiB object for every opener. Demand-zero physical
	 * pages stay resident; mappings can outlive all descriptors and the module. */
	sce_hmd_status = vm_pager_allocate(OBJT_PHYS, NULL, SCE_HMD_STATUS_SIZE,
	    VM_PROT_READ, 0, curthread->td_ucred);
	if (sce_hmd_status == NULL) {
		sce_hmd_unload();
		return (ENOMEM);
	}
	VM_OBJECT_WLOCK(sce_hmd_status);
	for (u_int i = 0; i < SCE_HMD_STATUS_SIZE / PAGE_SIZE; i++) {
		page = vm_page_grab(sce_hmd_status, i, VM_ALLOC_NORMAL | VM_ALLOC_ZERO);
		va = pmap_quick_enter_page(page);
		bzero((void *)va, PAGE_SIZE);
		if (i == 0) {
			/* MEASURED disconnected. Four redacted retail words at
			 * 198/1a4/1a8/1ac remain zero (ASSUMED, owner decision). */
			*(uint32_t *)(va + 0x17c) = 1;
			*(uint32_t *)(va + 0x19c) = 0xffff;
		}
		pmap_quick_remove_page(va);
		vm_page_valid(page);
		vm_page_xunbusy(page);
	}
	VM_OBJECT_WUNLOCK(sce_hmd_status);
	for (u_int i = 0; i < nitems(sce_hmd_nodes); i++) {
		make_dev_args_init(&args);
		args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
		args.mda_devsw = &sce_hmd_cdevsw;
		args.mda_unit = i;
		args.mda_uid = UID_ROOT;
		args.mda_gid = GID_WHEEL;
		args.mda_mode = 0666; /* MEASURED t2_dev_list.expected. */
		error = make_dev_s(&args, &sce_hmd_nodes[i], "%s", sce_hmd_names[i]);
		if (error != 0) {
			sce_hmd_unload();
			return (error);
		}
	}
	return (0);
}
/* End of the handlers. */
