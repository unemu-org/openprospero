/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * /dev/metadbg (op-mol.20). Retail SysCore holds this device open; its
 * SceMdbg:Event thread reads a header and optional payload (READ). No event
 * producer or ioctl ABI is established. An empty queue sleeps, never emits
 * EOF or an invented event. See docs/research/t2-metadbg.md.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/fcntl.h>
#include <sys/filio.h>
#include <sys/ioccom.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/poll.h>
#include <sys/proc.h>
#include <sys/sysent.h>
#include <sys/uio.h>
#include <machine/atomic.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_metadbg.h>

/* Start of the handlers (tests/orbis/test_metadbg.py compiles from here). */

/* No records/producers yet: just the empty device queue's wait channel and
 * shutdown predicate. Multiple opens share the wait, not fabricated data.
 * No per-open allocation, destructor or process pointer can outlive close. */
static struct mtx sce_metadbg_lock;
static bool sce_metadbg_dying;
static struct cdev *sce_metadbg_dev;

/* Bounded, once per group/number (size/direction variants share a slot). */
static u_int sce_metadbg_logged[65536 / 32];

static bool
sce_metadbg_orbis(struct thread *td)
{

	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec);
}

/* As for dipsw: current Orbis sysvec required, independent of comm/uid/jail.
 * A distinct future Prospero sysvec is also rejected (T7).
 * Devfs additionally enforces 0600 root:wheel. Exclusivity is unmeasured,
 * so do not invent it: multiple O_RDONLY/O_RDWR/O_WRONLY opens are allowed. */
static int
sce_metadbg_open(struct cdev *dev __unused, int flags __unused,
    int fmt __unused, struct thread *td)
{
	int error;

	if (!sce_metadbg_orbis(td))
		return (EPERM);
	mtx_lock(&sce_metadbg_lock);
	error = sce_metadbg_dying ? ENXIO : 0;
	mtx_unlock(&sce_metadbg_lock);
	return (error);
}

static int
sce_metadbg_read(struct cdev *dev __unused, struct uio *uio, int flags)
{
	int error;

	if (!sce_metadbg_orbis(uio->uio_td))
		return (EPERM);
	mtx_lock(&sce_metadbg_lock);
	error = 0;
	while (!sce_metadbg_dying && uio->uio_resid != 0) {
		if ((flags & O_NONBLOCK) != 0) {
			error = EAGAIN;
			break;
		}
		/* msleep atomically drops/reacquires this sleep mutex. Recheck
		 * after spurious wakes; propagate EINTR/ERESTART unchanged. */
		error = msleep(&sce_metadbg_dying, &sce_metadbg_lock,
		    PWAIT | PCATCH, "metadbg", 0);
		if (error != 0)
			break;
	}
	if (sce_metadbg_dying)
		error = ENXIO;
	mtx_unlock(&sce_metadbg_lock);
	return (error);
}

static int
sce_metadbg_ioctl(struct cdev *dev __unused, u_long cmd,
    caddr_t data __unused, int flags __unused, struct thread *td)
{
	u_int slot;

	if (!sce_metadbg_orbis(td))
		return (EPERM);
	/* fcntl(F_SETFL) sends these to character devices. The file layer
	 * owns the flags; there is no producer or async notification yet. */
	if (cmd == FIONBIO || cmd == FIOASYNC)
		return (0);
	slot = cmd & 0xffff;
	if (!atomic_testandset_int(&sce_metadbg_logged[slot / 32], slot % 32))
		sce_unsupported(td, "metadbg", "ioctl %#lx size %lu: "
		    "not implemented, ENOTTY", cmd, (u_long)IOCPARM_LEN(cmd));
	return (ENOTTY);
}

/* FreeBSD's default no_poll reports read/write readiness. This empty queue
 * has no events. No selrecord is needed until there is an event producer. */
static int
sce_metadbg_poll(struct cdev *dev __unused, int events __unused,
    struct thread *td __unused)
{

	return (0);
}

static struct cdevsw sce_metadbg_cdevsw = {
	.d_version = D_VERSION,
	.d_name = "orbis_metadbg",
	.d_open = sce_metadbg_open,
	.d_read = sce_metadbg_read,
	.d_ioctl = sce_metadbg_ioctl,
	.d_poll = sce_metadbg_poll,
	/* write/kqfilter default to ENODEV. mmap_single's ENODEV falls back
	 * to the device pager; its default d_mmap probe makes mmap EINVAL. */
};

void
sce_metadbg_unload(void)
{

	if (sce_metadbg_dev == NULL)
		return;
	mtx_lock(&sce_metadbg_lock);
	sce_metadbg_dying = true;
	wakeup(&sce_metadbg_dying);
	mtx_unlock(&sce_metadbg_lock);
	/* Defensive wake-before-drain: MOD_UNLOAD's sce_inuse() guard prevents
	 * reaching this with live Orbis readers. No mutex held during drain. */
	destroy_dev(sce_metadbg_dev);
	sce_metadbg_dev = NULL;
	mtx_destroy(&sce_metadbg_lock);
}

int
sce_metadbg_load(void)
{
	struct make_dev_args args;
	int error;

	mtx_init(&sce_metadbg_lock, "sce metadbg", NULL, MTX_DEF);
	sce_metadbg_dying = false;
	/* The bitmap needs atomic accesses once published, not volatile. */
	bzero(sce_metadbg_logged, sizeof(sce_metadbg_logged));
	make_dev_args_init(&args);
	args.mda_flags = MAKEDEV_CHECKNAME | MAKEDEV_WAITOK;
	args.mda_devsw = &sce_metadbg_cdevsw;
	args.mda_uid = UID_ROOT;
	args.mda_gid = GID_WHEEL;
	args.mda_mode = 0600;
	error = make_dev_s(&args, &sce_metadbg_dev, "metadbg");
	if (error != 0)
		mtx_destroy(&sce_metadbg_lock);
	return (error);
}

/* End of the handlers. */
