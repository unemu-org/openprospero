/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * READ userspace and MEASURED native PCM: docs/research/s30-audio-pcm.md.
 * ASSUMED single-sink policy: only HDMI unit 0 maps to native sound(4).
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/eventhandler.h>
#include <sys/jail.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/queue.h>
#include <sys/sx.h>
#include <sys/event.h>
#include <sys/syslog.h>
#include <machine/atomic.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_audio.h>
#include <compat/sce/sce_dynlib.h>

/* Start of the handlers (host tests compile production code below). */
static eventhandler_tag sce_audio_cloner;

static bool
sce_audio_caller(struct thread *td, struct ucred *cred)
{

	return (sce_exec_sysvec != NULL &&
	    td->td_proc->p_sysent == sce_exec_sysvec &&
	    cred == td->td_ucred && jailed(cred) &&
	    strcmp(cred->cr_prison->pr_name, "sony") == 0);
}

static void
sce_audio_missing(struct thread *td)
{
	struct sce_proc *sp;

	sp = sce_proc_get(td->td_proc);
	if (atomic_testandset_int(&sp->audio_logged, 0))
		return;
	log(LOG_WARNING, "sce: pid %d (%s): aout0: native dsp unavailable; "
	    "devfs lookup returns ENOENT\n", td->td_proc->p_pid,
	    td->td_proc->p_comm);
}

static void
sce_audio_clone(void *arg __unused, struct ucred *cred, char *name,
    int namelen, struct cdev **dev)
{
	char sink[] = "dsp";
	struct thread *td;

	td = curthread;
	if (*dev != NULL || namelen != sizeof("aout0") - 1 ||
	    strcmp(name, "aout0") != 0 || !sce_audio_caller(td, cred))
		return;
	/* Native dsp is itself a dev_clone alias for the default pcm unit.
	 * Re-enter with its name; our handler ignores it. The returned cdev
	 * owns a reference, consumed by devfs_lookupx. No aout dirent/symlink
	 * is published: every lookup checks the caller, even after native exec.
	 * Devfs still enforces visibility and access on the target device.
	 * Native open owns all flags, Capsicum checks, cdevpriv and lifetime;
	 * dup/fork/exec and last close need no personality file operations. */
	EVENTHANDLER_INVOKE(dev_clone, cred, sink, sizeof(sink) - 1, dev);
	if (*dev == NULL)
		sce_audio_missing(td);
}

void
sce_audio_ioctl_result(struct thread *td, uint32_t cmd, int error)
{
	struct sce_proc *sp;
	u_int bit;

	/* Standard OSS requests go through sys_ioctl unchanged. The two READ
	 * Sony controls also reach native validation/copyin and are refused by
	 * the pinned sound driver (MEASURED EINVAL). Do not invent a reply or
	 * hide EBADF/EFAULT/Capsicum errors behind an unsupported diagnostic.
	 * No descriptor is looked up twice and no shared log budget is spent. */
	if ((error != EINVAL && error != ENOTTY) ||
	    !sce_audio_caller(td, td->td_ucred))
		return;
	if (cmd == SCE_AUDIO_UPDATE_TICK_PARAMS)
		bit = 1;
	else if (cmd == SCE_AUDIO_SETCONTROL)
		bit = 2;
	else
		return;
	sp = sce_proc_get(td->td_proc);
	if (atomic_testandset_int(&sp->audio_logged, bit))
		return;
	log(LOG_WARNING, "sce: pid %d (%s): unsupported audio ioctl %#x: "
	    "native error %d; Sony semantics unknown\n", td->td_proc->p_pid,
	    td->td_proc->p_comm, cmd, error);
}

int
sce_audio_load(void)
{

	sce_audio_cloner = EVENTHANDLER_REGISTER(dev_clone, sce_audio_clone,
	    NULL, 1000);
	return (sce_audio_cloner != NULL ? 0 : ENOMEM);
}

void
sce_audio_unload(void)
{

	if (sce_audio_cloner != NULL) {
		/* Drain callbacks before the module text disappears. Native dsp
		 * descriptors retain only sound(4) operations, including after exec. */
		EVENTHANDLER_DEREGISTER(dev_clone, sce_audio_cloner);
		sce_audio_cloner = NULL;
	}
}
/* End of the handlers. */
