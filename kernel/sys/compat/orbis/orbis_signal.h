/*-
 * SPDX-License-Identifier: BSD-2-Clause
 */
#ifndef _COMPAT_ORBIS_SIGNAL_H_
#define _COMPAT_ORBIS_SIGNAL_H_
void orbis_sendsig_abi(sig_t, ksiginfo_t *, sigset_t *);

/* M3t-1 K/S boundary. K owns admission, action/mask snapshots, sequence
 * matching and dequeue. S consumes a COPY without changing the live mask.
 * Call in ordinary owner-thread context, without PROC/sigacts locks. */
struct xi_ctx;
struct sce_xi_signal_event {
	ksiginfo_t ksi;
	sig_t catcher;
	sigset_t returnmask;
	int action_flags;
	bool guest_trap;
	uint64_t err, fault_addr;
	uint64_t sequence;
};
int orbis_xi_sendsig(struct thread *, struct xi_ctx *,
    const struct sce_xi_signal_event *, const stack_t *);
int sce_xi_signal_frame(struct thread *, struct xi_ctx *,
    const struct sce_xi_signal_event *);
int sce_xi_sigreturn(struct thread *, void *);
int sce_xi_sigaltstack(struct thread *, void *);
int sce_xi_sig_deliver(struct thread *, void *);

/* S's per-thread guest image and stack are independent of K's host resource
 * record. Accessors copy under PROC_LOCK; no OSD pointer escapes the lock.
 * enter/peek/stage/leave are owner-thread only. stage follows XI copyout. */
int sce_thread_xi_enter(struct thread *, const struct xi_ctx *);
int sce_thread_xi_peek(struct thread *, struct xi_ctx *);
int sce_thread_xi_stage(struct thread *, const struct xi_ctx *, bool);
bool sce_thread_xi_leave(struct thread *, struct xi_ctx *, bool *);
int sce_thread_xi_altstack(struct thread *, const stack_t *, stack_t *);
bool sce_thread_xi_tlsbase(struct thread *, uint64_t *);

int sce_xi_snapshot(struct thread *, struct xi_ctx *, uint32_t);
int sce_xi_publish(struct thread *, const struct xi_ctx *, uint32_t);
/* Sony siginfo fields (S28, docs/research/s28-signal-frame.md); here so that
 * every architecture's build checks them (orbis_sysvec.c includes this file). */
_Static_assert(__offsetof(siginfo_t, si_code) == 8, "Sony siginfo code");
_Static_assert(__offsetof(siginfo_t, si_addr) == 0x18, "Sony siginfo address");
#endif
