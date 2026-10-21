/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Orbis-only /dev/dipsw (op-gf6.12, docs/research/t1-dipsw.md). A title's
 * start path opens it many times (libkernel, libSceDipsw, private copies in
 * Sysmodule, VideoOut and others) only to read switches. The device answers
 * those reads as a retail console: every switch off, development mode 0.
 * The values are ASSUMED (no console measurement yet); the commands and
 * payloads are READ from the 11.00 callers.
 *
 * The commands only SysCore issues (initialize, set, unset, read and write
 * data) are not implemented: like any other command they fail ENOTTY and log
 * once per command.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/kernel.h>
#include <sys/proc.h>
#include <sys/sysent.h>
#include <machine/atomic.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dipsw.h>

/* Start of the handlers (tests/orbis/test_dipsw.py compiles from here). */

/* A retail console's switches: all off (ASSUMED, t1-dipsw.md). */
static const uint8_t sce_dipsw_retail[SCE_DIPSW_BYTES];

/* One log line per command number of group 0x88, plus one for any other group. */
static volatile u_int sce_dipsw_logged[(256 + 1 + 31) / 32];

static void
sce_dipsw_log_once(struct thread *td, u_long cmd)
{
	u_int slot;

	slot = ((cmd >> 8) & 0xff) == 0x88 ? (cmd & 0xff) : 256;
	if (atomic_testandset_int(&sce_dipsw_logged[slot / 32], slot % 32))
		return;
	sce_unsupported(td, "dipsw", "ioctl %#lx: not implemented, ENOTTY",
	    cmd);
}

static int
sce_dipsw_command(struct thread *td, u_long cmd, caddr_t data)
{
	struct sce_dipsw_check_args *check;
	struct sce_dipsw_value_args *value;
	struct sce_dipsw_switches_args *sw;

	switch (cmd) {
	case SCE_DIPSW_CHECK:
		check = (void *)data;
		if (check->index >= SCE_DIPSW_COUNT)
			return (EINVAL);
		check->value = (sce_dipsw_retail[check->index / 8] >>
		    (check->index % 8)) & 1;
		return (0);
	case SCE_DIPSW_DEVMODE:
	case SCE_DIPSW_VALUE7:
		*(int32_t *)data = 0;
		return (0);
	case SCE_DIPSW_VALUE8:
	case SCE_DIPSW_VALUE9:
		value = (void *)data;
		value->first = 0;
		value->value = 0;
		return (0);
	case SCE_DIPSW_SWITCHES:
		sw = (void *)data;
		/* The only caller passes the bitmap's size; anything else is
		 * refused rather than guessed (ASSUMED). */
		if (sw->size != SCE_DIPSW_BYTES)
			return (EINVAL);
		return (copyout(sce_dipsw_retail, (void *)(uintptr_t)sw->buf,
		    SCE_DIPSW_BYTES));
	default:
		sce_dipsw_log_once(td, cmd);
		return (ENOTTY);
	}
}

/* End of the handlers. */

static bool
sce_dipsw_orbis(struct thread *td)
{
	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

/* Callers open it O_RDONLY (libkernel, the private copies) and O_RDWR
 * (libSceDipsw); both are accepted. Only Sony processes may use it. */
static int
sce_dipsw_open(struct cdev *dev __unused, int flags __unused,
    int fmt __unused, struct thread *td)
{
	return (sce_dipsw_orbis(td) ? 0 : EPERM);
}

static int
sce_dipsw_ioctl(struct cdev *dev __unused, u_long cmd, caddr_t data,
    int flags __unused, struct thread *td)
{
	if (!sce_dipsw_orbis(td))
		return (EPERM);
	return (sce_dipsw_command(td, cmd, data));
}

static struct cdevsw sce_dipsw_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_dipsw",
	.d_open = sce_dipsw_open,
	.d_ioctl = sce_dipsw_ioctl,
};
static struct cdev *sce_dipsw_dev;

void
sce_dipsw_unload(void)
{
	if (sce_dipsw_dev != NULL) {
		destroy_dev(sce_dipsw_dev);
		sce_dipsw_dev = NULL;
	}
}

int
sce_dipsw_load(void)
{
	struct make_dev_args args;

	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
	args.mda_devsw = &sce_dipsw_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	args.mda_mode = 0666; /* the personality check is the isolation boundary */
	return (make_dev_s(&args, &sce_dipsw_dev, "dipsw"));
}
