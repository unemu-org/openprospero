/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Headless ICC: MEASURED retail replies; ASSUMED: fresh console history.
 * READ 11.00
 * libkernel_sys layouts. No hardware operations. docs/research/t2-icc.md.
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
#include <compat/sce/sce_icc.h>

/* Start of the handlers (host tests compile production code below). */
enum sce_icc_kind { ICC_POWER, ICC_CONFIGURATION, ICC_DEVICE_POWER,
    ICC_INDICATOR, ICC_NVS4, ICC_COUNT };
static const char *const sce_icc_names[] = { "icc_power", "icc_configuration",
    "icc_device_power", "icc_indicator", "iccnvs4" };
static struct cdev *sce_icc_devs[ICC_COUNT];
static u_int sce_icc_refs;
static struct mtx sce_icc_lock;
/* Full command identity, bounded for the entire module lifetime. */
#define SCE_ICC_LOG_COMMANDS 16
struct sce_icc_diagnostics {
	u_long commands[SCE_ICC_LOG_COMMANDS];
	u_int count;
	bool saturated;
};
static struct sce_icc_diagnostics sce_icc_logged[ICC_COUNT];
static bool
sce_icc_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

bool
sce_icc_busy(void)
{
	return (atomic_load_acq_int(&sce_icc_refs) != 0);
}

static void
sce_icc_file_free(void *data __unused)
{
	atomic_subtract_rel_int(&sce_icc_refs, 1);
}

static int
sce_icc_open(struct cdev *dev, int flags __unused, int fmt __unused,
    struct thread *td)
{
	int error;

	if (!sce_icc_orbis(td))
		return (EPERM);
	/* Descriptors retained across native exec also hold the destructor text. */
	atomic_add_acq_int(&sce_icc_refs, 1);
	error = devfs_set_cdevpriv(dev, sce_icc_file_free);
	if (error != 0)
		sce_icc_file_free(dev);
	return (error);
}

/* Full command identity, at most 16 lines and one saturation line per node.
 * Insert only after the shared rate limiter accepts a line. */
static void
sce_icc_log(struct thread *td, struct cdev *dev, u_long cmd)
{
	struct sce_icc_diagnostics *diag = &sce_icc_logged[dev->si_drv0];
	const char *name = sce_icc_names[dev->si_drv0];
	u_int i;

	mtx_lock(&sce_icc_lock);
	for (i = 0; i < diag->count; i++) {
		if (diag->commands[i] == cmd)
			goto out;
	}
	if (diag->count == SCE_ICC_LOG_COMMANDS) {
		if (!diag->saturated)
			diag->saturated = sce_unsupported(td, name,
			    "further refusals not individually logged");
		goto out;
	}
	/* Zero is reserved here for stream write refusals. */
	if (sce_unsupported(td, name, "ioctl/write %#lx size %lu: "
	    "unsupported hardware operation, ENOTTY", cmd,
	    (u_long)IOCPARM_LEN(cmd)))
		diag->commands[diag->count++] = cmd;
out:
	mtx_unlock(&sce_icc_lock);
}

static int
sce_icc_ioctl(struct cdev *dev, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	u_int size = 0;
	uint8_t selector = 0;

	if (!sce_icc_orbis(td))
		return (EPERM);
	/* Match the entire command AND device, never just group/ordinal. All
	 * arguments are inline bytes; native ioctl performs copyin/copyout. */
	if (dev->si_drv0 == ICC_POWER) {
		switch (cmd) {
		case SCE_ICC_POWER_CAUSE:
			size = 9;
			break;
		case SCE_ICC_POWER_BOOT_MESSAGE:
			size = 256;
			break;
		case SCE_ICC_POWER_BOOT_COUNTS:
			size = 12;
			selector = (uint8_t)data[0];
			break;
		case SCE_ICC_POWER_OPERATING_TIME:
			size = 16;
			selector = (uint8_t)data[0];
			break;
		case SCE_ICC_POWER_SHUTDOWN_CAUSE:
			size = 1;
			break;
		}
	} else if (dev->si_drv0 == ICC_CONFIGURATION &&
	    cmd == SCE_ICC_CONFIGURATION_CPU_INFO) {
		/* MEASURED supervisor retail probe: selectors 0/1 only.
		 * READ byte 1 selects the bit; only byte 0 is output. */
		if ((uint8_t)data[1] <= 1) {
			data[0] = data[1] == 0 ? 1 : 0;
			return (0);
		}
	} else if (dev->si_drv0 == ICC_DEVICE_POWER &&
	    cmd == SCE_ICC_DEVICE_USB_STATE) {
		size = 1; /* MEASURED retail USB power state. */
	}
	if (size != 0) {
		bzero(data, size);
		/* MEASURED supervisor retail probe: exact power/USB bytes.
		 * Counts/time remain ASSUMED: fresh console, selector echo only. */
		if (cmd == SCE_ICC_POWER_CAUSE) {
			data[2] = 2;
			data[6] = 1;
		} else if (cmd == SCE_ICC_POWER_BOOT_MESSAGE)
			data[1] = 1;
		else if (cmd == SCE_ICC_DEVICE_USB_STATE)
			data[0] = 1;
		else if (cmd == SCE_ICC_POWER_BOOT_COUNTS ||
		    cmd == SCE_ICC_POWER_OPERATING_TIME)
			data[0] = selector;
		return (0);
	}
	/* Includes setters even when their encoding says IOC_INOUT/IOC_VOID. */
	sce_icc_log(td, dev, cmd);
	return (ENOTTY);
}

static int
sce_icc_stream(struct cdev *dev, struct uio *uio,
    int flags __unused)
{
	if (!sce_icc_orbis(uio->uio_td))
		return (EPERM);
	if (dev->si_drv0 == ICC_NVS4) {
		/* READ mini +0x27e5: zero at 0x22 selects initialized UFS.
		 * Only this byte is established; do not invent diagnostic NVS. */
		uint8_t initialized = 0;

		if (uio->uio_offset == 0x23 || uio->uio_resid == 0)
			return (0);
		if (uio->uio_offset != 0x22)
			return (ENXIO);
		return (uiomove(&initialized, 1, uio));
	}
	return (ENODEV);
}

static int
sce_icc_write(struct cdev *dev, struct uio *uio, int flags __unused)
{
	if (!sce_icc_orbis(uio->uio_td))
		return (EPERM);
	sce_icc_log(uio->uio_td, dev, 0);
	return (ENOTTY);
}

static int
sce_icc_mmap(struct cdev *dev __unused, vm_ooffset_t *offset __unused,
    vm_size_t size __unused, vm_object_t *object __unused, int prot __unused)
{
	return (sce_icc_orbis(curthread) ? EINVAL : EPERM);
}

static struct cdevsw sce_icc_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_icc",
	.d_open = sce_icc_open,
	.d_read = sce_icc_stream,
	.d_write = sce_icc_write,
	.d_ioctl = sce_icc_ioctl,
	.d_mmap_single = sce_icc_mmap,
};

void
sce_icc_unload(void)
{
	u_int i;

	KASSERT(!sce_icc_busy(), ("icc unload with live descriptors"));
	for (i = 0; i < ICC_COUNT; i++) {
		if (sce_icc_devs[i] != NULL) {
			destroy_dev(sce_icc_devs[i]);
			sce_icc_devs[i] = NULL;
		}
	}
	mtx_destroy(&sce_icc_lock);
}

int
sce_icc_load(void)
{
	struct make_dev_args args;
	u_int i;
	int error;

	bzero(sce_icc_logged, sizeof(sce_icc_logged));
	mtx_init(&sce_icc_lock, "sce icc diagnostics", NULL, MTX_DEF);
	for (i = 0; i < ICC_COUNT; i++) {
		make_dev_args_init(&args);
		args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
		args.mda_devsw = &sce_icc_cdevsw;
		args.mda_uid = UID_ROOT;
		args.mda_gid = GID_WHEEL;
		args.mda_mode = 0600;
		args.mda_unit = i;
		error = make_dev_s(&args, &sce_icc_devs[i], "%s", sce_icc_names[i]);
		if (error != 0) {
			sce_icc_unload();
			return (error);
		}
	}
	return (0);
}
/* End of the handlers. */
