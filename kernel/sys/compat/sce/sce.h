/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Shared by the Orbis and Prospero personalities: image
 * format constants, the image activator and the mdbg_service (601) logger.
 * docs/architecture/03-personality.md, 04-loader-dynlib.md, 06-processes-threads.md.
 */
#ifndef _COMPAT_SCE_SCE_H_
#define	_COMPAT_SCE_SCE_H_

/* e_type of Sony executables (chapter 03). */
#define	ET_SCE_EXEC		0xfe00
#define	ET_SCE_EXEC_ASLR	0xfe10
#define	ET_SCE_DYNAMIC		0xfe18

/* Sony program header types (chapter 04). */
#define	PT_SCE_DYNLIBDATA	0x61000000
#define	PT_SCE_PROCPARAM	0x61000001
#define	PT_SCE_MODULEPARAM	0x61000002
#define	PT_SCE_RELRO		0x61000010
#define	PT_SCE_COMMENT		0x6fffff00
#define	PT_SCE_LIBVERSION	0x6fffff01

/* The page size Sony processes see (S07); the kernel's PAGE_SIZE stays 4 KiB. */
#define	SCE_PAGE_SHIFT		14
#define	SCE_PAGE_SIZE		(1 << SCE_PAGE_SHIFT)
#define	SCE_PAGE_MASK		(SCE_PAGE_SIZE - 1)
/* The fixed main stack of a Sony process, as on the PS4 (imgact_sce.c). */
#define	SCE_MAIN_STACK_SIZE	(2 * 1024 * 1024)

/*
 * Guest x86-64 ABI values that FreeBSD names only in amd64 headers (S32 M7a-1):
 * the 2 MiB superpage (MAP_ALIGNED_SUPER, AT_PAGESIZES), the trap number a
 * lazy-binding fault reports, and the sysarch (165) operations. amd64 code
 * asserts each against FreeBSD's name.
 */
#define	SCE_SUPERPAGE_SHIFT	21
#define	SCE_SUPERPAGE_SIZE	(1 << SCE_SUPERPAGE_SHIFT)
#define	SCE_TRAP_PROTFLT	9
#define	SCE_SYSARCH_SET_IOPERM	4
#define	SCE_SYSARCH_GET_FSBASE	128
#define	SCE_SYSARCH_SET_FSBASE	129

/*
 * Host architecture (S32, ADR-018). Native amd64 x86 state comes from
 * trapframes/mcontexts/FPU areas. A1's arm64 path always uses XI for guest
 * state and the ARM frame only for host transport; native Sony exec is refused.
 * `grep -rn SCE_HOST_AMD64 kernel/sys` remains the port/review work list.
 * Test with defined() only: kernel builds use -Wundef.
 */
#if defined(__amd64__)
#define	SCE_HOST_AMD64		1
#elif defined(__aarch64__)
#define SCE_HOST_ARM64 1
#endif

/* mdbg_service (601) operation that prints text (ps4-abi-console-run ps4abi.c). */
#define	SCE_MDBG_OUT_TEXT	7
/* READ: libkernel.sprx 11.00, docs/research/s35-coredump-wait.md. */
#define	SCE_MDBG_COREDUMP_WAIT	8
#define	SCE_MDBG_COREDUMP_CANCEL	9
#define	SCE_MDBG_COREDUMP_REGISTER	12
/* OpenProspero-private resolver diagnostic; never claimed as a Sony opcode. */
#define	SCE_MDBG_LAZY_MISS	0x4f504c54
/* Longest line copied in from user space, terminating NUL included. */
#define	SCE_MDBG_LINE_MAX	1024

#ifdef _KERNEL
struct sysentvec;
struct thread;
struct sce_proc;

/* Orbis default and Prospero sysvecs, published by the personality module. */
extern struct sysentvec *sce_exec_sysvec;
extern struct sysentvec *sce_prospero_sysvec;

/* p_emuldata belongs to either Sony personality; never inspect a foreign ABI. */
static inline bool
sce_is_sony_sysvec(const struct sysentvec *sv)
{
	return (sv != NULL && (sv == sce_exec_sysvec || sv == sce_prospero_sysvec));
}


struct rtprio;
struct thr_param;
void	sce_thread_exit(struct thread *td); /* PROC_LOCK; idempotent */
bool	sce_thread_xi_last(struct thread *td); /* PROC_LOCK */
int	sce_xi_thr_adopt(struct thread *, struct rtprio *, struct thr_param *,
	    void (*)(struct thread *, void *, uint64_t), void *);
void	sce_xi_thr_cancel(struct thread *);
int	sce_xi_thr_exit(struct thread *, void *);
void	sce_thread_schedtail(struct thread *td);
void	sce_thread_exec(struct thread *td);
void	sce_thread_start(struct thread *td);
void	sce_thread_fork(struct thread *td, struct thread *child);
bool	sce_thread_has_record_locked(struct thread *td); /* PROC_LOCK */
bool	sce_thread_has_record(struct thread *td);
/* Coredump thread state, all under PROC_LOCK. */
bool sce_thread_mdbg_cancelled_locked(struct thread *);
void sce_thread_mdbg_enter_locked(struct thread *);
void sce_thread_mdbg_register_locked(struct proc *);
bool sce_thread_mdbg_cancel_locked(struct proc *);
uint64_t sce_thread_xi_ctx(struct thread *td);
int	sce_thread_xi_set_ctx(struct thread *td, uint64_t ctx);
uint64_t sce_thread_xi_epoch_locked(struct thread *); /* live adopted owner */
bool sce_thread_xi_active_call_locked(struct thread *);
bool sce_thread_xi_checkpoint_locked(struct thread *, uint64_t *, uint64_t *);
bool sce_thread_xi_onstack_locked(struct thread *, uint64_t rsp);

/* XI v5 private kernel state. No native layout is part of the wire ABI. */
#if defined(SCE_HOST_AMD64) || defined(SCE_HOST_ARM64)
#include <sys/signalvar.h>
#include <compat/sce/sce_xi.h>

struct sce_xi_event {
	ksiginfo_t ksi;                 /* owned copy; no queue links */
	struct sigaction action;       /* native action at admission */
	sigset_t returnmask, effective_mask;
	uint64_t sequence;
	uint64_t err, fault_addr;       /* guest trap metadata, never host state */
	bool guest_trap;
};

/* PROC_LOCK protects publication/queue/token transitions. The current owner
 * may use its storage across copyin/out with no locks; only its own teardown
 * or the single-threaded process exit/exec paths may reclaim it. */
struct sce_xi_sigstate {
	struct sce_xi_sigstate *next;   /* sce_proc list, PROC_LOCK */
	struct thread *owner;
	struct xi_registration reg;
	uint64_t start_out;            /* reserved with context/slot/stack */
	struct sce_xi_event events[XI_ADMISSION_LIMIT];
	void *host;                    /* preallocated native adapter storage */
	uint64_t generation, sequence, host_sequence, notified_sequence;
	uint64_t token, host_context;
	/* PROC_LOCK; request identity is independent of guest/host sequences.
	 * Coverage survives CTL5 so an outstanding stop cannot starve the
	 * interrupted compiler/helper of normal host progress. */
	uint64_t suspend_notified_generation;
	uint64_t trap_err, trap_addr;   /* published guest trap at RAISE_TRAP */
	uint32_t host_reason, head, count;
	bool ready, raising, dispatcher, admission_pending;
	bool guest_signals;            /* process mode, immutable while reserved */
};

struct sce_xi_sigstate *sce_thread_xi_signal_locked(struct thread *);
int sce_thread_xi_signal_set_locked(struct thread *, struct sce_xi_sigstate *);
int sce_xi_signal_reserve(struct thread *, uint64_t descriptor,
    uint64_t start_out, struct sce_xi_sigstate **);
/* Immutable registration ranges; callers retain both records' lifetimes. */
bool sce_xi_signal_resources_overlap(const struct sce_xi_sigstate *,
    const struct sce_xi_sigstate *);
void sce_xi_signal_release_locked(struct sce_xi_sigstate *);
void sce_xi_signal_revoke_locked(struct thread *);
void sce_xi_signal_proc_exit(struct proc *);
void sce_xi_signal_enter(struct thread *, bool dispatcher);
void sce_xi_signal_return(struct thread *);
/* Nonparking MOD3 adapter, implemented by notification integration (N).
 * Called without locks; revalidate pending request/epoch before delivery. */
void sce_xi_suspend_notify(struct thread *);
int sce_xi_trapsignal(struct thread *, struct ksiginfo *);
void sce_xi_guest_trapsignal(struct thread *, struct ksiginfo *, uint64_t,
    uint64_t);
void sce_xi_sigpost(struct thread *); /* PROC + sigacts locks held on return */
int sce_xi_host_sigreturn(struct thread *, void *);
/* S owns construction/417. Peek copies without consuming; commit after copyout. */
int sce_xi_signal_peek(struct thread *, uint64_t, struct sce_xi_event *);
int sce_xi_signal_commit(struct thread *, uint64_t);
int sce_xi_signal_snapshot(struct thread *, struct xi_ctx *, uint32_t kind);
int sce_xi_host_alloc(struct sce_xi_sigstate *);
void sce_xi_host_free(struct sce_xi_sigstate *);
int sce_xi_host_build(struct thread *, struct sce_xi_sigstate *, uint32_t,
    const struct ksiginfo *); /* no locks held */
int sce_xi_host_restore(struct thread *, struct sce_xi_sigstate *, uint64_t);
bool sce_xi_host_code(struct thread *, uint64_t);
void sce_xi_signal_fatal(struct thread *, const char *) __dead2;

/* K/N integration. K installs N's immutable adapters before lifecycle admission
 * is enabled. All callbacks run under PROC_LOCK, cannot sleep or copy userspace.
 * admit checks admissions/raising/token state and freezes caught admission;
 * ack follows validated member save; freeze checks N's serviced epochs.
 * drained includes host frame construction, not just token == 0. release
 * restores notification eligibility/signotify, never guest632 ownership.
 * No installed table means BEGIN fails closed (ENOSYS). */
struct sce_xi_lifecycle_ops {
	int (*admit)(struct thread *, uint64_t);
	int (*ack)(struct thread *, uint64_t);
	bool (*drained)(struct proc *);
	int (*freeze)(struct proc *, uint64_t);
	int (*release)(struct proc *, uint64_t);
};
extern const struct sce_xi_lifecycle_ops *sce_xi_lifecycle_ops;
bool sce_xi_lifecycle_gated_locked(struct proc *);
bool sce_xi_lifecycle_bootstrap_locked(struct proc *);
bool sce_xi_lifecycle_transport_frozen_locked(struct proc *);
void sce_xi_lifecycle_progress_locked(struct proc *); /* N: token/build drain */
void sce_xi_lifecycle_detach_locked(struct thread *);
void sce_xi_lifecycle_proc_exit(struct proc *);
void sce_xi_lifecycle_fork(struct thread *, struct proc *, struct sce_proc *);
int sce_xi_fork_copy(struct thread *, int);
int sce_xi_fork_shared(struct thread *, int);
bool sce_xi_shared_fork(struct thread *, struct proc *, struct sce_proc *);
#endif

/* PFS create policy follows the personality's admitted load/unload path. */
int	sce_pfs_create_load(void);
void	sce_pfs_create_unload(void);

/* One rate-limited line; true only when emitted (chapter 10). */
void	sce_rdup_log_failure(struct thread *td, int pid, int fd, int error);
bool	sce_unsupported(struct thread *td, const char *what, const char *fmt, ...)
	    __printflike(3, 4);
#endif

#endif /* !_COMPAT_SCE_SCE_H_ */
