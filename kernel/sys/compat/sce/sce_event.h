/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Sony event queues (equeue) on FreeBSD kqueue (chapter 06, S03).
 * docs/research/s03-equeue.md has the filter list and where each value
 * was read.
 */
#ifndef _COMPAT_SCE_SCE_EVENT_H_
#define	_COMPAT_SCE_SCE_EVENT_H_

/*
 * Filters a Sony process passes to kevent (363). -1 to -11 are FreeBSD's
 * own numbers with FreeBSD's meaning (EVFILT_USER is -11 on both). The
 * others are Sony's; -13 to -15 collide with FreeBSD 12+'s EVFILT_EMPTY,
 * EVFILT_JAIL and EVFILT_JAILDESC, so the personality translates them.
 */
#define	SCE_EVFILT_DISPLAY	(-13)	/* libSceVideoOut: flip, vblank, ... */
#define	SCE_EVFILT_GRAPHICS	(-14)	/* libSceGnmDriver: sceGnmAddEqEvent */
#define	SCE_EVFILT_HRTIMER	(-15)	/* sceKernelAddHRTimerEvent */
#define SCE_EVFILT_UVD		(-16) /* SceVdecProxy idle completion */
#define SCE_EVFILT_VCE		(-17) /* SceVencProxy idle completion */
#define	SCE_EVFILT_19		(-19) /* SysAvControl subscription; see t2-kq-filter19.md */
#define	SCE_EVFILT_GPU_EXCEPTION (-20) /* sceKernelAddGpuExceptionEvent */
#define	SCE_EVFILT_CPUMODE	(-23)	/* sceKernelAddCpumodeEvent */

/*
 * The 32-byte struct kevent of FreeBSD 11 and of the console (363 copies it
 * in and out). The layout asserts are generated from
 * contracts/orbis/types.toml (tools/contracts).
 */
struct sce_kevent {
	uint64_t	ident;
	short		filter;
	unsigned short	flags;
	unsigned int	fflags;
	int64_t		data;
	void		*udata;
};
#include <compat/sce/sce_event_layout.h>

#ifdef _KERNEL
struct proc;
struct sce_proc;

/*
 * Raise every knote of process `p` registered with Sony filter `filter`
 * (one of the kernel-raised ones above) and `ident`; the event reports
 * `data`. What gc (EOP) and dce (flip, vblank) call. Returns the number of
 * knotes raised.
 */
/*
 * A caller raising events on another process must keep its table alive
 * across the call (sce_proc_hold()/sce_proc_release(), sce_dynlib.h);
 * today only the calling process posts on itself.
 */
int	sce_event_post(struct proc *p, int filter, uint64_t ident,
	    int64_t data);
/* Retained image table: asynchronous producers must stop before image detach.
 * Display events coalesce with a saturated four-bit count at bits 15:12.
 * Delivers only to this table, never a replacement image at the same PID. */
int sce_event_post_table(struct sce_proc *, int, uint64_t, int64_t);
/* Module unload: give the kqueue slot back; EBUSY while knotes use it. */
int	sce_event_unload(void);
#endif

#endif /* !_COMPAT_SCE_SCE_EVENT_H_ */
