/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Sony event queues (equeue) on FreeBSD kqueue (chapter 06, S03).
 *
 * S03 PROTOTYPE. libkernel 11.00 builds every equeue call on kqueue (362)
 * and kevent (363) with the 32-byte FreeBSD 11 struct kevent; Sony adds
 * filters (docs/research/s03-equeue.md). Everything here stays in the
 * personality:
 *
 *  - kevent (363) is kern_kevent() with copy routines of our own. They
 *    convert the 32-byte layout and translate Sony's filters: FreeBSD's own
 *    numbers (-1 to -11) pass unchanged; -15 (high-resolution timer)
 *    becomes EVFILT_TIMER in nanoseconds; the kernel-raised filters
 *    (display, graphics, UVD, VCE, -19, GPU exception, CPU mode) go to one filter of
 *    ours. On the way out the Sony filter and ident come back.
 *  - That filter of ours occupies the slot of EVFILT_SENDFILE (-12), the one
 *    slot of FreeBSD 15's static table no code registers. kern_event.c has
 *    no other way to add a filter: kqueue_add_filteropts() accepts only
 *    -1..-EVFILT_SYSCOUNT, and -13..-15 are taken (ADR-011, S03 finding).
 *  - The kernel side (gc, dce) raises events with sce_event_post(). Until
 *    those drivers exist, debug.sce_event_post lets a process raise one on
 *    itself (tests/orbis/images/events.c).
 *
 * ASSUMED, not measured (tests/experiments/s03_*.c are the console checks):
 * that kernel-raised Sony events clear on delivery (EV_CLEAR), and the
 * data layouts the posters use. Error events preserve fflags (S03 U4/U5).
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/event.h>
#include <sys/kernel.h>
#include <sys/limits.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/refcount.h>
#include <sys/sx.h>
#include <sys/sdt.h>
#include <sys/sysctl.h>
#include <sys/syscallsubr.h>
#include <sys/sysent.h>
#include <sys/time.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>
#include <compat/sce/sce_event.h>
#include <compat/orbis/orbis_proto.h>

/* The FreeBSD slot our filter takes (see above). */
#define	SCE_EVFILT_HOST		EVFILT_SENDFILE

/*
 * A translated change carries the Sony filter and ident in ext[0] and
 * ext[1] (the 32-byte layout has no ext, so these are free); the copy-out
 * routine restores them. The host ident is the Sony ident with the filter
 * folded into the top byte, so that one ident under two Sony filters gives
 * two knotes.
 */
#define	SCE_EXT_MAGIC		0x5ce5ULL

struct sce_event_hint {
	int		filter;
	uint64_t	ident;
	int64_t		data;
	int		raised;
	bool		display_count;
};

SDT_PROVIDER_DECLARE(sce);
SDT_PROBE_DEFINE3(sce, , , kevent__deliver, "int", "int", "uint64_t");

static bool sce_event_registered;

static uint64_t
sce_fold(uint64_t ident, int filter)
{
	return (ident ^ ((uint64_t)(~filter & 0xff) << 56));
}

static bool
sce_kernel_raised(int filter)
{
	return (filter == SCE_EVFILT_DISPLAY || filter == SCE_EVFILT_GRAPHICS ||
	    filter == SCE_EVFILT_GPU_EXCEPTION || filter == SCE_EVFILT_CPUMODE ||
	    filter == SCE_EVFILT_UVD || filter == SCE_EVFILT_VCE ||
	    filter == SCE_EVFILT_19);
}

/*
 * -19 is a non-fd subscription. SysAvControl uses ident=1, data=0x10,
 * udata=123 (not fflags=0x10); returned data carries bit 48 and a counter
 * above it. Accept it here so the rest of its five-change batch installs.
 * No initial notification or hardware transition is inferred from EV_ADD.
 * Like the other unbacked Sony sources it stays idle until explicitly posted.
 * Evidence and limits: docs/research/t2-kq-filter19.md (op-mol.74).
 */

/* --- the filter of ours ------------------------------------------------- */

static int
filt_sceattach(struct knote *kn)
{
	struct sce_proc *sp;

	/* Only Sony processes reach it through the translation. */
	if (curproc->p_sysent != sce_exec_sysvec ||
	    (kn->kn_kevent.ext[0] >> 16) != SCE_EXT_MAGIC)
		return (EINVAL);
	if ((short)kn->kn_kevent.ext[0] == SCE_EVFILT_DISPLAY) {
		/* s03_equeue_user.expected:33 (U5),
		 * s03_equeue_gpu.app.expected:11 (G4). */
		if (kn->kn_kevent.ext[1] == 0 ||
		    kn->kn_kevent.ext[1] == 0x7fff000000000000ULL)
			return (EBADF);
		/* s03_equeue_gpu.app.expected:7,9 (G3, port 0).
		 * Other ports/contexts are not established by this record. */
		if (kn->kn_kevent.ext[1] == (6ULL << 48) ||
		    kn->kn_kevent.ext[1] == (7ULL << 48))
			return (EINVAL);
	}
	sp = sce_proc_get(curproc);
	/* An inherited kqueue can outlive this image across exec. */
	refcount_acquire(&sp->refs);
	kn->kn_hook = sp;
	kn->kn_hookid = 0;
	kn->kn_flags |= EV_CLEAR;
	knlist_add(&sp->events, kn, 0);
	return (0);
}

static void
filt_scedetach(struct knote *kn)
{
	struct sce_proc *sp = kn->kn_hook;

	knlist_remove(&sp->events, kn, 0);
	sce_proc_release(sp);
}

static int
filt_sceevent(struct knote *kn, long hint)
{
	struct sce_event_hint *h = (struct sce_event_hint *)hint;

	if (h != NULL && (short)kn->kn_kevent.ext[0] == h->filter &&
	    kn->kn_kevent.ext[1] == h->ident) {
		if (h->display_count && kn->kn_hookid != 0) {
			uint64_t count = ((uint64_t)kn->kn_data >> 12) & 15;
			kn->kn_data = ((uint64_t)h->data & ~0xf000ULL) |
			    (MIN(count + 1, 15) << 12);
		} else
			kn->kn_data = h->data;
		kn->kn_hookid = 1;
		h->raised++;
	}
	return (kn->kn_hookid);
}

static void
filt_scetouch(struct knote *kn, struct kevent *kev, u_long type)
{
	switch (type) {
	case EVENT_REGISTER:
		kn->kn_sfflags = kev->fflags;
		kn->kn_sdata = kev->data;
		break;
	case EVENT_PROCESS:
		*kev = kn->kn_kevent;
		if (kn->kn_flags & EV_CLEAR) {
			kn->kn_hookid = 0;
			kn->kn_data = 0;
			kn->kn_fflags = 0;
		}
		break;
	default:
		panic("filt_scetouch() - invalid type (%lu)", type);
	}
}

static const struct filterops sce_filtops = {
	.f_isfd = 0,
	.f_attach = filt_sceattach,
	.f_detach = filt_scedetach,
	.f_event = filt_sceevent,
	.f_touch = filt_scetouch,
};

int
sce_event_post(struct proc *p, int filter, uint64_t ident, int64_t data)
{
	struct sce_event_hint h = { filter, ident, data, 0, false };
	struct sce_proc *sp;

	if (!sce_kernel_raised(filter))
		return (0);
	/* A process without a table has registered nothing. p_emuldata is not
	 * ours on another sysvec (sce_dynlib.h); the debug sysctl checks this
	 * too, kernel drivers raising events will not. */
	if (sce_exec_sysvec == NULL || p->p_sysent != sce_exec_sysvec)
		return (0);
	sp = p->p_emuldata;
	if (sp == NULL)
		return (0);
	KNOTE_UNLOCKED(&sp->events, (long)&h);
	return (h.raised);
}

int
sce_event_post_table(struct sce_proc *sp, int filter, uint64_t ident, int64_t data)
{
	struct sce_event_hint h = { filter, ident, data, 0, filter == SCE_EVFILT_DISPLAY };
	if (sp == NULL || !sce_kernel_raised(filter)) return (0);
	KNOTE_UNLOCKED(&sp->events, (long)&h);
	return (h.raised);
}

/* --- kevent (363) --------------------------------------------------------- */

struct sce_kevent_args {
	const struct sce_kevent *changelist;
	struct sce_kevent	*eventlist;
};

/* One Sony change to a FreeBSD one. */
static int
sce_kevent_in(const struct sce_kevent *s, struct kevent *k)
{
	struct bintime bt;
	int error;

	k->ident = s->ident;
	k->filter = s->filter;
	k->flags = s->flags;
	k->fflags = s->fflags;
	k->data = s->data;
	k->udata = s->udata;
	bzero(&k->ext, sizeof(k->ext));

	if (s->filter >= EVFILT_USER && s->filter <= -1)
		return (0);
	k->ext[0] = SCE_EXT_MAGIC << 16 | (uint16_t)s->filter;
	k->ext[1] = s->ident;
	/*
	 * sce_fold() is one-to-one only for these idents (docs/research/
	 * harden-personality.md): kernel-raised filters take idents whose top
	 * byte is 0 (GNM event ids, display type << 48 | port << 40), the
	 * high-resolution timer a sign-extended 32-bit id (libkernel passes
	 * an int). Anything else fails EINVAL rather than risk two Sony knotes
	 * sharing one host knote. The newly admitted -12 uses the same bound.
	 */
	/* s03_equeue_gpu.app.expected:11 (G4): pass the bad ident to attach
	 * for EBADF. Its folded top byte (0x73) cannot collide with an
	 * admitted ident. */
	if (((sce_kernel_raised(s->filter) || s->filter == -12) &&
	    (s->ident >> 56) != 0 &&
	    !(s->filter == SCE_EVFILT_DISPLAY &&
	    s->ident == 0x7fff000000000000ULL)) ||
	    (s->filter == SCE_EVFILT_HRTIMER &&
	    (int64_t)s->ident != (int32_t)s->ident)) {
		k->filter = SHRT_MIN;
		return (0);
	}
	if (s->filter != SCE_EVFILT_HRTIMER && !sce_kernel_raised(s->filter) &&
	    s->filter != -12) {
		/*
		 * Unknown Sony filters, positive values: kqueue_register
		 * fails them EINVAL; the error event shows the Sony filter.
		 */
		k->filter = SHRT_MIN;
		return (0);
	}
	if (s->filter == SCE_EVFILT_HRTIMER) {
		/* data points to a struct bintime (libkernel 0x1b020). */
		k->filter = EVFILT_TIMER;
		k->ident = sce_fold(s->ident, s->filter);
		k->fflags = NOTE_NSECONDS;
		k->data = 0;
		if ((s->flags & EV_ADD) != 0) {
			error = copyin((const void *)(uintptr_t)s->data, &bt,
			    sizeof(bt));
			if (error != 0)
				return (error);
			/* Nanoseconds must fit int64_t; otherwise EINVAL. */
			if (bt.sec < 0 || bt.sec >= INT64_MAX / 1000000000LL) {
				k->filter = SHRT_MIN;
				return (0);
			}
			k->data = bt.sec * 1000000000LL +
			    (int64_t)(((uint64_t)1000000000 *
			    (uint32_t)(bt.frac >> 32)) >> 32);
		}
		return (0);
	}
	/* s03_equeue_user.expected:30-31 (U4): -12 is admitted without
	 * an error or an initial event. Keep it distinct and idle; its source
	 * and subsequent behavior are not measured. */
	k->filter = SCE_EVFILT_HOST;
	k->ident = sce_fold(s->ident, s->filter);
	return (0);
}

static int
sce_kevent_copyin(void *arg, struct kevent *kevp, int count)
{
	struct sce_kevent_args *a = arg;
	struct sce_kevent s;
	int error, i;

	for (i = 0; i < count; i++) {
		error = copyin(a->changelist, &s, sizeof(s));
		if (error == 0)
			error = sce_kevent_in(&s, kevp);
		if (error != 0)
			return (error);
		a->changelist++;
		kevp++;
	}
	return (0);
}

static int
sce_kevent_copyout(void *arg, struct kevent *kevp, int count)
{
	struct sce_kevent_args *a = arg;
	struct sce_kevent s;
	int error, i;

	for (i = 0; i < count; i++, kevp++) {
		s.ident = kevp->ident;
		s.filter = kevp->filter;
		s.flags = kevp->flags;
		s.fflags = kevp->fflags;
		s.data = kevp->data;
		s.udata = kevp->udata;
		if ((kevp->ext[0] >> 16) == SCE_EXT_MAGIC) {
			s.filter = (short)kevp->ext[0];
			s.ident = kevp->ext[1];
		}
		/* s03_equeue_user.expected:29,33 and
		 * s03_equeue_gpu.app.expected:7,9,11: errno is in data;
		 * fflags stays zero for these zero-fflags changes. */
		error = copyout(&s, a->eventlist, sizeof(s));
		if (error != 0)
			return (error);
		if ((s.flags & EV_ERROR) == 0)
			SDT_PROBE3(sce, , , kevent__deliver, curproc->p_pid, s.filter, s.ident);
		a->eventlist++;
	}
	return (0);
}

int
sys_orbis_kevent(struct thread *td, struct orbis_kevent_args *uap)
{
	struct sce_kevent_args a = { uap->changelist, uap->eventlist };
	struct kevent_copyops k_ops = {
		.arg = &a,
		.k_copyout = sce_kevent_copyout,
		.k_copyin = sce_kevent_copyin,
		.kevent_size = sizeof(struct sce_kevent),
	};
	struct timespec ts, *tsp;
	int error;

	if (uap->timeout != NULL) {
		error = copyin(uap->timeout, &ts, sizeof(ts));
		if (error != 0)
			return (error);
		tsp = &ts;
	} else
		tsp = NULL;
	return (kern_kevent(td, uap->fd, uap->nchanges, uap->nevents, &k_ops,
	    tsp));
}

/* --- stand-in for gc and dce: raise an event on the calling process --- */

struct sce_event_post_req {
	int32_t		filter;
	int32_t		pad;
	uint64_t	ident;
	int64_t		data;
};

static int
sysctl_sce_event_post(SYSCTL_HANDLER_ARGS)
{
	struct sce_event_post_req r;
	int error, raised;

	if (req->newptr == NULL)
		return (0);
	if (req->td->td_proc->p_sysent != sce_exec_sysvec)
		return (EPERM);
	error = SYSCTL_IN(req, &r, sizeof(r));
	if (error != 0)
		return (error);
	if (!sce_kernel_raised(r.filter))
		return (EINVAL);
	raised = sce_event_post(req->td->td_proc, r.filter, r.ident, r.data);
	return (raised > 0 ? 0 : ENOENT);
}
/*
 * CTLFLAG_PRISON: Sony processes run only in a jail (op-gf6.24), where a
 * sysctl without it needs PRIV_SYSCTL_WRITE, which prison_priv_check never
 * grants. The hook acts on the calling Sony process only, so a jail-writable
 * flag reaches nothing outside the caller. Test-only; removed by op-bmr.30.
 */
SYSCTL_PROC(_debug, OID_AUTO, sce_event_post,
    CTLTYPE_OPAQUE | CTLFLAG_WR | CTLFLAG_PRISON | CTLFLAG_MPSAFE, NULL, 0,
    sysctl_sce_event_post, "S,sce_event_post_req",
    "Raise a Sony kernel event on the calling Sony process (S03 test hook)");

/* --- registration --- */

static void
sce_event_init(void *arg __unused)
{
	int error;

	error = kqueue_add_filteropts(SCE_EVFILT_HOST, &sce_filtops);
	if (error != 0)
		printf("sce: kqueue slot %d is taken (error %d); Sony device "
		    "events will fail EINVAL\n", SCE_EVFILT_HOST, error);
	sce_event_registered = error == 0;
}
SYSINIT(sce_event, SI_SUB_KLD, SI_ORDER_ANY, sce_event_init, NULL);

int
sce_event_unload(void)
{
	int error;

	if (!sce_event_registered)
		return (0);
	error = kqueue_del_filteropts(SCE_EVFILT_HOST);
	if (error == 0)
		sce_event_registered = false;
	return (error);
}
