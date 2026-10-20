/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Layout contracts for the native structures passed by Orbis startup calls.
 * These assertions compile against FreeBSD's actual types, in the Orbis
 * module only. See docs/research/m3-start-syscalls.md, review corrections.
 *
 * Native definitions: FreeBSD 03d26200a599, sys/sys/{thr.h,signal.h,
 * _sigset.h,uio.h,rtprio.h,_umtx.h}. Numbers are for amd64.
 * Sony evidence (no claim that a stub proves a structure layout):
 * - orbsdk@aab618d81923:abi/orbis_abi.h#ORBIS_ABI_SIGACTION_{SIZE,FLAGS,MASK},
 *   ORBIS_ABI_SIGSET_SIZE, ORBIS_ABI_IOVEC_{SIZE,LEN}.
 * - orbdata@f35563c2bf5f:measured/ps4/libkernel/structures.json
 *   #structures.libkernel:VkTAsrZDcJ0:arg0 (sigfillset: write 0/16),
 *   #structures.libkernel:aPcyptbOiZs:arg1 (sigprocmask: reads 0/8, 8/8).
 *   These are lower bounds, not measured sizeof/alignment/word boundaries.
 * - The same file's KiJEPEWRyUY:arg1 and UDCI-WazohQ:arg1 (sigaction)
 *   have caller writes at 0/8 and 8/4, but no callee access extent. They
 *   corroborate the handler/flags positions, not the complete layout.
 * No structure access record establishes thr_param, iovec, rtprio or the
 * old COMPAT10 umtx layout at this lock. Their unmeasured fields/alignment
 * retain S06's FreeBSD-layout assumption; these checks freeze that boundary
 * and do not promote the partial syscall contracts to implemented.
 */
#ifndef _COMPAT_ORBIS_ORBIS_START_LAYOUT_H_
#define _COMPAT_ORBIS_ORBIS_START_LAYOUT_H_

#include <sys/param.h>
#include <sys/_umtx.h>
#include <sys/rtprio.h>
#include <sys/signal.h>
#include <sys/thr.h>
#include <sys/uio.h>

#define ORBIS_START_TYPE(t, s, a) \
	_Static_assert(sizeof(t) == (s), #t ": Orbis startup size"); \
	_Static_assert(_Alignof(t) == (a), #t ": Orbis startup alignment")
#define ORBIS_START_FIELD(t, f, o, s) \
	_Static_assert(__offsetof(t, f) == (o), #t "." #f ": Orbis startup offset"); \
	_Static_assert(sizeof(((t *)0)->f) == (s), #t "." #f ": Orbis startup field size")

ORBIS_START_TYPE(struct thr_param, 104, 8);
ORBIS_START_FIELD(struct thr_param, start_func, 0, 8);
ORBIS_START_FIELD(struct thr_param, arg, 8, 8);
ORBIS_START_FIELD(struct thr_param, stack_base, 16, 8);
ORBIS_START_FIELD(struct thr_param, stack_size, 24, 8);
ORBIS_START_FIELD(struct thr_param, tls_base, 32, 8);
ORBIS_START_FIELD(struct thr_param, tls_size, 40, 8);
ORBIS_START_FIELD(struct thr_param, child_tid, 48, 8);
ORBIS_START_FIELD(struct thr_param, parent_tid, 56, 8);
ORBIS_START_FIELD(struct thr_param, flags, 64, 4);
ORBIS_START_FIELD(struct thr_param, rtp, 72, 8);
ORBIS_START_FIELD(struct thr_param, spare, 80, 24);

ORBIS_START_TYPE(struct sigaction, 32, 8);
ORBIS_START_FIELD(struct sigaction, sa_handler, 0, 8);
ORBIS_START_FIELD(struct sigaction, sa_flags, 8, 4);
ORBIS_START_FIELD(struct sigaction, sa_mask, 12, 16);
ORBIS_START_TYPE(sigset_t, 16, 4);
ORBIS_START_FIELD(sigset_t, __bits, 0, 16);
ORBIS_START_FIELD(sigset_t, __bits[0], 0, 4);
ORBIS_START_FIELD(sigset_t, __bits[1], 4, 4);
ORBIS_START_FIELD(sigset_t, __bits[2], 8, 4);
ORBIS_START_FIELD(sigset_t, __bits[3], 12, 4);

ORBIS_START_TYPE(struct iovec, 16, 8);
ORBIS_START_FIELD(struct iovec, iov_base, 0, 8);
ORBIS_START_FIELD(struct iovec, iov_len, 8, 8);
ORBIS_START_TYPE(struct rtprio, 4, 2);
ORBIS_START_FIELD(struct rtprio, type, 0, 2);
ORBIS_START_FIELD(struct rtprio, prio, 2, 2);
/* Only the legacy owner word used by 434/435; no 454 object is enabled. */
ORBIS_START_TYPE(struct umtx, 8, 8);
ORBIS_START_FIELD(struct umtx, u_owner, 0, 8);

#undef ORBIS_START_FIELD
#undef ORBIS_START_TYPE
#endif /* _COMPAT_ORBIS_ORBIS_START_LAYOUT_H_ */
