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
#define	SCE_EVFILT_HRTIMER	(-15)	/* libkernel: sceKernelAddHRTimerEvent */
#define	SCE_EVFILT_GPU_EXCEPTION (-20)	/* libkernel: sceKernelAddGpuExceptionEvent */
#define	SCE_EVFILT_CPUMODE	(-23)	/* libkernel: sceKernelAddCpumodeEvent */

#ifdef _KERNEL
struct proc;

/*
 * Raise every knote of process `p` registered with Sony filter `filter`
 * (one of the kernel-raised ones above) and `ident`; the event reports
 * `data`. What gc (EOP) and dce (flip, vblank) call. Returns the number of
 * knotes raised.
 */
int	sce_event_post(struct proc *p, int filter, uint64_t ident, int64_t data);
#endif

#endif /* !_COMPAT_SCE_SCE_EVENT_H_ */
