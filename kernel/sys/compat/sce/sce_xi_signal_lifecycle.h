/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * XI v5 notification integration. Kernel-private, not a wire layout.
 */
#ifndef _COMPAT_SCE_XI_SIGNAL_LIFECYCLE_H_
#define _COMPAT_SCE_XI_SIGNAL_LIFECYCLE_H_

/* Stored in preallocated native transport storage. All fields are PROC-owned.
 * The lifecycle gate and notification coverage have independent lifetimes.
 * Coverage is an exit hint, never a saved-continuation acknowledgment. */
struct sce_xi_signal_lifecycle {
	uint64_t epoch, notified_epoch, serviced_epoch;
	bool building, frozen;
};

struct sce_xi_sigstate;
struct proc;
struct thread;
struct ksiginfo;
struct sce_xi_signal_lifecycle *sce_xi_host_lifecycle(struct sce_xi_sigstate *);

/* K calls BEGIN under PROC in the same admission critical section. EAGAIN
 * means caller admissions must drain through SIGNAL_RETRY, with no mutation.
 * K closes adoption first and undoes this gate if BEGIN output fails.
 * All releases, including ABORT_REQUEST, wait until usable parent bindings:
 * only FINISH/ROLLBACK (or failed BEGIN) calls release. */
int sce_xi_signal_lifecycle_begin_locked(struct thread *, uint64_t);
int sce_xi_signal_lifecycle_ack_locked(struct thread *, uint64_t);
int sce_xi_signal_lifecycle_freeze_locked(struct proc *, uint64_t);
int sce_xi_signal_lifecycle_release_locked(struct proc *, uint64_t);
uint64_t sce_xi_signal_lifecycle_service_locked(struct thread *);
bool sce_xi_signal_lifecycle_blocked_locked(struct proc *);
int sce_xi_sigadmit(struct thread *, int);

/* Suspend service wakes a held CHECKPOINT without 633 or snapshot mutation.
 * It does not interrupt an unrelated active guest syscall. */
void sce_thread_context_lifecycle_kick_locked(struct thread *);

/* K snapshots caller mode before copy; child FINISH reserves fresh resources
 * with that mode rather than rereading the global sysctl. K owns explicit
 * caller altstack/mask copying and translated bootstrap before userret. */
int sce_xi_signal_reserve_child(struct thread *, uint64_t, uint64_t, bool,
    struct sce_xi_sigstate **);
/* CTL3 uses this checked entry. The legacy internal wrapper is fail-terminal
 * on a lifecycle race; it cannot silently lose a generated guest trap. */
int sce_xi_guest_trapsignal_checked(struct thread *, struct ksiginfo *,
    uint64_t, uint64_t);
#endif
