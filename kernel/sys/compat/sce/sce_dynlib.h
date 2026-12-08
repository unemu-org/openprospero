/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * In-kernel dynamic linking for Sony executables and modules (chapter 04,
 * ADR-004). S04 PROTOTYPE: the structure of the real thing (a table of
 * loaded objects per address space, symbol lookup by NID, a relocation loop),
 * with only what the S04 test needs implemented.
 */
#ifndef _COMPAT_SCE_SCE_DYNLIB_H_
#define	_COMPAT_SCE_SCE_DYNLIB_H_

/* Sony dynamic tags (chapter 04; orbsdk doc-18/doc-22, orbatlas sce.rs). */
#define	DT_SCE_FINGERPRINT	0x61000007
#define	DT_SCE_ORIGINAL_FILENAME 0x61000009
#define	DT_SCE_MODULE_INFO	0x6100000d
#define	DT_SCE_NEEDED_MODULE	0x6100000f
#define	DT_SCE_MODULE_ATTR	0x61000011
#define	DT_SCE_EXPORT_LIB	0x61000013
#define	DT_SCE_IMPORT_LIB	0x61000015
#define	DT_SCE_EXPORT_LIB_ATTR	0x61000017
#define	DT_SCE_IMPORT_LIB_ATTR	0x61000019
#define	DT_SCE_HASH		0x61000025
#define	DT_SCE_PLTGOT		0x61000027
#define	DT_SCE_JMPREL		0x61000029
#define	DT_SCE_PLTREL		0x6100002b	/* holds DT_PLTREL's value */
#define	DT_SCE_PLTRELSZ		0x6100002d	/* holds DT_PLTRELSZ's value */
#define	DT_SCE_RELA		0x6100002f
#define	DT_SCE_RELASZ		0x61000031
#define	DT_SCE_RELAENT		0x61000033
#define	DT_SCE_STRTAB		0x61000035
#define	DT_SCE_STRSZ		0x61000037
#define	DT_SCE_SYMTAB		0x61000039
#define	DT_SCE_SYMENT		0x6100003b
#define	DT_SCE_HASHSZ		0x6100003d
#define	DT_SCE_SYMTABSZ		0x6100003f

/* READ/11.00: all 544 ELF images, including system_ex applications.
 * Twice each census maximum, rounded up to a power of two. Shared LIBS
 * covers filenames, module identities and both library tables (max 103).
 * Object count is a dependency-closure estimate, not a runtime measurement.
 * See docs/research/t2-dynlib-limits.md for maxima and memory accounting.
 */
#define	SCE_DYNLIB_MAX_OBJS	256
#define	SCE_DYNLIB_MAX_LIBS	256
#define	SCE_DYNLIB_MAX_DYNDATA	(16 * 1024 * 1024)
#define	SCE_DYNLIB_MAX_DYNAMIC	16384
#define	SCE_DYNLIB_NAME_MAX	128
#define	SCE_DYNLIB_MAX_WSEGS	4
#define	SCE_DYNLIB_MAX_TLS	32768
#define	SCE_DYNLIB_MAX_TLS_ALIGN 32
#define	SCE_DYNLIB_MAX_SYMS	(128 * 1024)
#define	SCE_DYNLIB_MAX_RELA	(512 * 1024)
#define	SCE_DYNLIB_MAX_JMPREL	8192

/* Historical retail M2 marker (MEASURED): low word is the JMPREL index.
 * Our resolver uses validated PLT continuations/owned RX thunks instead. */
#define	SCE_UNRESOLVED_JUMP_BASE	UINT64_C(0xeffffffe00000000)

/* Handle of the executable (console: dlsym handle 0 is the executable). */
#define	SCE_DYNLIB_HANDLE_EXEC	0
#define	SCE_DYNLIB_HANDLE_LIBKERNEL 8193
#define	SCE_LIBKERNEL_PATH	"/system/common/lib/libkernel.sprx"
#define	SCE_LIBKERNEL_SYS_PATH	"/system/common/lib/libkernel_sys.sprx"

enum sce_exec_role {
	SCE_ROLE_MODULE,
	SCE_ROLE_EXEC,
	SCE_ROLE_LIBKERNEL
};

/*
 * dynlib_get_info_ex (608) result, as libkernel 11.00 reads it (READ from
 * its converter and sceKernelGetModuleInfoForUnwind; docs/research/s04-*.md).
 * The caller presets `size`. Fields marked (?) are not consumed by libkernel.
 */
struct sce_module_segment {
	uint64_t	addr;
	uint32_t	size;
	uint32_t	prot;
};

/*
 * dynlib_get_info (593), sceKernelGetModuleInfo: console 11.00 writes 0x160
 * bytes. Field layout and remaining assumptions: docs/research/m2-module-info.md.
 */
struct sce_module_info {
	uint64_t	size;			/* 0x000: input 0x160, output 0 (ASSUMED) */
	char		name[256];		/* 0x008 */
	struct sce_module_segment segments[4];	/* 0x108 */
	uint32_t	segment_count;		/* 0x148 */
	uint8_t		fingerprint[20];	/* 0x14c */
};

struct sce_module_info_ex {
	uint64_t	size;			/* 0x000: input 0x1a8, output 0 */
	char		name[256];		/* 0x008 */
	uint32_t	handle;			/* 0x108 */
	uint32_t	tls_index;		/* 0x10c: u16 index; bits 16,17 flags */
	uint64_t	tls_init_addr;		/* 0x110 */
	uint32_t	tls_init_size;		/* 0x118 */
	uint32_t	tls_size;		/* 0x11c */
	uint32_t	tls_offset;		/* 0x120 */
	uint32_t	tls_align;		/* 0x124 */
	uint64_t	init_proc;		/* 0x128 */
	uint64_t	fini_proc;		/* 0x130 */
	uint64_t	reserved_138[2];	/* 0x138 (?) */
	uint64_t	eh_frame_hdr_addr;	/* 0x148 */
	uint64_t	eh_frame_addr;		/* 0x150 */
	uint32_t	eh_frame_hdr_size;	/* 0x158 (?) */
	uint32_t	eh_frame_size;		/* 0x15c */
	struct sce_module_segment segments[4];	/* 0x160 */
	uint32_t	segment_count;		/* 0x1a0 */
	uint32_t	ref_count;		/* 0x1a4 */
};
/* The layout asserts are generated from contracts/orbis/types.toml (tools/contracts). */
#include <compat/sce/sce_dynlib_layout.h>

/* dynlib_get_obj_member (649) indexes libkernel uses. */
#define	SCE_OBJ_MEMBER_INIT	1
#define	SCE_OBJ_MEMBER_FINI	2
#define	SCE_OBJ_MEMBER_EH_HDR	3
#define	SCE_OBJ_MEMBER_EH_FRAME	4
#define	SCE_OBJ_MEMBER_TLS_INIT	7
#define	SCE_OBJ_MEMBER_MODPARAM	8
/* The title record measured indexes 0 to 9; higher ones are unmeasured. */
#define	SCE_OBJ_MEMBER_MEASURED_MAX	9

#ifdef _KERNEL
#include <sys/queue.h>
#include <sys/_sx.h>
#include <sys/event.h>
#include <sys/elf64.h>

struct image_params;
struct proc;
struct thread;
struct vnode;

/* A library or module name from DT_SCE_{EXPORT,IMPORT}_LIB / *_MODULE. */
struct sce_libref {
	uint16_t	id;
	uint16_t	version;
	const char	*name;		/* into the object's strtab copy */
};

/* One loaded executable or module. */
struct sce_obj {
	TAILQ_ENTRY(sce_obj) link;
	bool		prospero; /* per-image format, not the process ABI */
	uint64_t	dynlib_vaddr; /* PS5 metadata LOAD VA; PS4 offsets start at 0 */
	int		handle;
	int		refs;
	bool		relocated;
	bool		is_exec;
	bool		vmlib;		/* ADR-017 image substitution */
	bool		is_libkernel;
	bool		needed_done;
	bool		unloaded;	/* 595 dropped the last reference (see 595) */
	bool		pending;	/* loaded by the running 594/599, not settled */
	char		path[MAXPATHLEN];

	/* Where it lives in the process. */
	vm_offset_t	base;		/* load bias: vaddr 0 of the image */
	vm_size_t	size;		/* reserved span */
	vm_offset_t	map_start, map_end;	/* the reservation: base + lo, base + hi */
	vm_offset_t	entry;		/* base + e_entry */
	vm_offset_t	init;		/* base + DT_INIT, 0 if none */
	vm_offset_t	fini;		/* base + DT_FINI, 0 if none */
	vm_offset_t	procparam;	/* PT_SCE_PROCPARAM / MODULEPARAM */
	size_t		procparam_size;
	uint32_t	compiled_sdk_version; /* exec ProcParam snapshot; copied at fork */
	vm_offset_t	eh_frame_hdr;	/* PT_GNU_EH_FRAME */
	vm_offset_t	eh_frame;	/* decoded, bounded .eh_frame address */
	size_t		eh_frame_hdr_size;
	struct sce_module_segment segs[4];
	int		nsegs;
	uint8_t		fingerprint[20]; /* DT_SCE_FINGERPRINT; zero if absent */
	vm_offset_t	text_start, text_end;	/* first executable PT_LOAD */
	vm_offset_t	data_start, data_end;	/* first writable PT_LOAD */
	struct {
		vm_offset_t	start, end;
	}		wsegs[SCE_DYNLIB_MAX_WSEGS];	/* relocation targets */
	int		nwsegs;

	/* TLS (PT_TLS). */
	int		tls_index;	/* module id for DTPMOD64; 0 = none */
	vm_offset_t	tls_init;	/* base + p_vaddr of the init image */
	size_t		tls_init_size;
	size_t		tls_size;
	size_t		tls_align;
	ssize_t		tls_offset;	/* static TLS: tp - tls_offset; 0 = dynamic */

	/* Kernel copy of PT_SCE_DYNLIBDATA and the tables in it. */
	char		*dynlib;
	size_t		dynlib_size;
	const char	*strtab;
	size_t		strsz;
	const Elf64_Sym	*symtab;
	size_t		nsyms;
	const Elf64_Rela *rela;
	size_t		nrela;
	const Elf64_Rela *jmprel;
	size_t		njmprel;
	/* Bounded, allocated to actual slot count; deep-copied at fork.
	 * Private PLT ordinals append RELA function slots after native JMPREL. */
	uint32_t	*plt_rela;
	size_t		nplt_rela, nplt_slots;
	vm_offset_t	pltgot;
	bool		plt_ready;
	vm_offset_t	*plt_cont;
	bool		*plt_compact;
	vm_offset_t	plt_thunks, plt_thunks_end;

	/* Names. */
	struct sce_libref module;	/* DT_SCE_MODULE_INFO */
	struct sce_libref needed[SCE_DYNLIB_MAX_LIBS];
	int		nneeded;
	/* DT_NEEDED filenames, in tag order; not indexed by needed module id. */
	const char	*needed_files[SCE_DYNLIB_MAX_LIBS];
	int		nneeded_files;
	/* Indexed by needed[]; scalars copied with the object at fork. */
	bool		needed_skipped[SCE_DYNLIB_MAX_LIBS];
	bool		provider_logged[SCE_DYNLIB_MAX_LIBS];
	/* Once per import, shared with the aspace and copied at copying fork. */
	uint64_t	*lazy_miss_logged;
	struct sce_libref exports[SCE_DYNLIB_MAX_LIBS];
	int		nexports;
	struct sce_libref imports[SCE_DYNLIB_MAX_LIBS];
	int		nimports;
};

#include <compat/sce/sce_sysctl.h>
#include <compat/sce/sce_namedobj.h>
#include <compat/sce/sce_dmem.h>
#include <compat/sce/sce_authinfo.h>
#include <compat/sce/sce_xi.h>

/* Sony-only attributes of live ranges (477/588), for future query/MAP exports.
 * CPU protection and backing always come from the live VM map, not this list. */
struct sce_mmap_attr {
	TAILQ_ENTRY(sce_mmap_attr) link;
	uintptr_t start, end;
	enum { SCE_MMAP_OTHER, SCE_MMAP_DIRECT, SCE_MMAP_FLEXIBLE,
	    SCE_MMAP_RESERVATION, SCE_MMAP_POOL } kind;
	struct vm_object *direct_object; /* weak: validated against live VM entry */
	int direct_type;
	int gpu_prot;                /* Sony 0x10 GPU read, 0x20 GPU write */
	int mtype;                   /* 379/628/654 memory type, SCE_MTYPE_NONE */
	bool committed;              /* SCE_MMAP_POOL: blocks backed (654) */
	bool charged;                /* SCE_MMAP_FLEXIBLE: live title charge */
	bool system;                 /* op-gf6.7: excluded from game budget */
	char name[32];               /* ASSUMED capacity incl. NUL; m3-mname.md */
};

struct sce_ipmi_owner;
struct sce_evf_owner;
struct sce_sema_owner;

/*
 * Sony state lifetime and lock order (ADR-013).
 *
 * Ownership of p_emuldata follows the process's current sysvec, as in
 * FreeBSD's Linux ABI: the pointer is a Sony sce_proc only while p_sysent is
 * recognized by sce_is_sony_sysvec(). FreeBSD never initialises the field
 * (proc_init does not,
 * fork1's zero and copy ranges exclude it, proc_zone items are reused), so a
 * process with another sysvec may hold a stale pointer or another ABI's
 * state there; Sony code never reads, frees or adopts it. Enforced at:
 * exec, where sce_proc_exec() decides by the previous sysvec and installs
 * fresh state (imgact_sce refuses non-FreeBSD ABIs, which keep their state
 * in the field across exec); fork, where sce_process_fork() sets the child's
 * field only for a Sony parent; sce_proc_hold(), which returns NULL for any
 * other sysvec; sce_proc_get(), which asserts the Sony sysvec. Other direct
 * readers check the sysvec first (sce_event_post).
 *
 * p_emuldata owns sce_proc; sce_proc owns one reference to its sce_aspace.
 * sp->aspace is set before publication and immutable until sp is freed.
 * The current process may borrow it through sce_proc_get(); other readers must
 * use sce_proc_hold() under PROC_LOCK, then drop PROC_LOCK before taking either
 * sx. A live sce_proc reference pins sp->aspace. To outlive that reference,
 * acquire sce_aspace_hold(sp->aspace) before sce_proc_release().
 *
 * sp->lock protects identity and handle tables (events use knlist locking,
 * clock_logged and clock_failure_logged use atomics); sa->lock protects all
 * address-space state below.
 * If both are needed, take sp->lock BEFORE sa->lock; never acquire sp->lock
 * while holding sa->lock. Both precede vnode/VM/object locks on paths using
 * them. Final release requires neither object's sx to be held and exclusive
 * ownership (the last reference); it destroys state without locking.
 * A copying fork closes fork_copies without holding either sx across fork1.
 * Mutators use sce_aspace_xlock(), including the entire associated VM change.
 * Its interruptible gate wait returns EINTR/ERESTART without owning the lock.
 * After a dropped-lock GPU revoke, mutators repeat revoke/wait until revoke
 * returns with fork_copies == 0; no gate sleep may separate that revoke from
 * the mutation. Multi-object/range revokes must also repeat their whole sweep
 * until gpu_revoke_drops is unchanged across a pass. GPU submit rechecks both
 * gates after any admission sleep.
 */
struct sce_aspace {
	struct sx	lock;
	struct gc_export *gpu_exports, *gpu_revoking; /* confirmed per-context exports; lock */
	uint64_t gpu_revoke_drops; /* lock drops in gc_revoke; sa->lock */
	u_int gpu_busy; /* preparing + queued + running ownership; aspace sx */
	bool gpu_failed;
	bool gc_status_mapped; /* 811b process-lifetime native mapping; sa->lock */
	struct thread *gpu_changing; /* excludes admission across revoke RTT */
	u_int		fork_copies;	/* copying forks; lock protects gate */
	u_int		refs;		/* refcount(9), owning sce_procs + holds */
	TAILQ_HEAD(sce_obj_list, sce_obj) objs;
	struct sce_obj *static_exec;	/* mapping/params only; not a dynlib handle */
	int		next_handle;
	int		startup_error;	/* persistent 599 failure: no retry */
	bool		startup_done;
	uintptr_t	resolver_stub;
	int		next_tls_index;
	size_t		static_tls_size;	/* bytes below tp, all static blocks */
	size_t		static_tls_align;
	TAILQ_HEAD(, sce_mmap_attr) mmap_attrs; /* sa->lock; sorted, disjoint */
	const struct sce_mem_profile *mem; /* immutable after exec */
	uint64_t flex_charged;      /* sa->lock; sum of charged record lengths */
	struct sce_dmem_pool dmem[SCE_DMEM_UNITS]; /* sa->lock; process domain */
	/* Synchronous 477/628 admission context, valid only while sa->lock is held. */
	struct thread *dmem_mapper;
	uint64_t dmem_map_len, dmem_map_offset;
	int dmem_map_flags, dmem_map_prot;
	struct vm_object *dmem_map_object;
	int dmem_map_type;
	bool dmem_map_direct;
	bool dmem_map_pool;		/* 477 reached the blockpool's fo_mmap */
	struct sce_bpool bpool;		/* 653 memory pool; sa->lock */
};

#define SCE_SANDBOX_WORD_LEN 10

/* Per-process identity and kernel-object handles, in p_emuldata. */
/* Internal 648/675 record, not a userspace ABI. sp->lock; fresh on fork/exec.
 * Zero reservation bound: no physical pages, handles or budget references.
 * Last state plus four independent start/end pairs; see s28-launch.md.
 */
struct sce_launch_record {
	uint32_t last_state; /* 0 before notification, otherwise 1..8 */
	uint32_t active;     /* paired notification bits 0..3 */
	uint32_t zero_mode;  /* last successful 675(0, mode), mode 0..3 */
	bool zero_seen;
};

struct xi_child_pending;
struct xi_prepared;
struct sce_xi_sigstate;
struct sce_xi_lifecycle;

/* The last slot suppresses arbitrary out-of-table numbers with bounded storage. */
#define SCE_PROSPERO_NOSYS_SLOTS 1025
struct sce_proc {
	/* Fresh at exec; copying XI fork installs a gated child bootstrap. */
	struct sce_xi_proc xi;
	/* PROC_LOCK; independent of dmem identity, PID and registration epoch. */
	uint64_t xi_image_epoch;
	struct sce_xi_lifecycle *xi_lifecycle;
	/* Stack-owned THR_PREPARE waiters; sp->lock, fresh on fork/exec. */
	struct xi_prepared *xi_prepared;
	struct xi_child_pending *xi_child_pending; /* PROC; stack-owned CREATE */
	/* Registered and PREPARE-reserved host resources; PROC_LOCK. */
	struct sce_xi_sigstate *xi_signals;
	/* Optional runtime context, fresh on fork/exec; graphics/aspace locks. */
	uint32_t gpu_context;
	bool gpu_faulted; /* graphics sx; deferred fatal adapter failure */
	u_int gpu_retired; /* atomic; detach excludes new admission/events */
	unsigned gpu_flips; /* accepted DCE nodes, including unclaimed tokens; graphics sx */
	unsigned gpu_controls; /* graphics sx; synchronous authority barrier */
	struct gc_queue *gpu_queue; /* graphics sx; drained before image release */
	uint64_t gpu_epoch, gpu_submit;
	uint64_t	dmem_identity; /* unique process-image epoch, even for RFMEM */
	bool		dmem_live; /* registry lock; process owner, independent of refs */
	u_int		av_fail_cmd; /* atomic, self-only debug.sce_av_fail; fresh at exec */
	struct sx	lock;
	struct sce_aspace *aspace;	/* immutable; owns one reference */
	struct knlist	events;		/* Sony kernel-raised events (sce_event.c) */
	/* PROC_LOCK; fresh at exec/fork, independent of the shared aspace. */
	uint64_t	prospero_nosys[(SCE_PROSPERO_NOSYS_SLOTS + 63) / 64];
	/* PROC_LOCK; image-local, never inherited by fork. */
	uint32_t mdbg_logged; /* ops 0..20 and one shared other-ops bit */
	struct thread *mdbg_waiter; /* active op 8; released on cancel */
	bool mdbg_busy_logged, mdbg_cancel_pending, mdbg_dead;
	u_int		clock_logged[2]; /* refused clock ids logged: gettime, getres (sce_clock.c) */
	/* Immutable per-image projection from a local correlation, sp->lock;
	 * never inherited. Exec replaces sce_proc and reprojects p_start.
	 * clock_error_ns bounds sampling only, not frequency estimation drift. */
	uint64_t clock_ptc, clock_freq, clock_error_ns;
	int clock_error, clock_cpu;
	bool clock_initialized;
	u_int clock_failure_logged; /* atomic, one failure line per image */
	u_int		audio_logged; /* atomic missing sink and Sony ioctl diagnostics */
	u_int		flex_logged;	/* atomic once-per-process admission diagnostic */
	u_int		umtx_logged[2];	/* atomic one-shot ABI diagnostics */
	uint8_t		appinfo[SCE_APPINFO_SIZE]; /* opaque launch identity; Sony exec copy; sp->lock */
	u_int		appinfo_logged[2]; /* atomic bounded read/write diagnostics */
	struct sce_authinfo authinfo;	/* from the policy at exec; sp->lock */
	int		ptype;		/* 610 effective budget/policy type; sp->lock */
	struct sce_budget *budget; /* owns domain reference; sp->lock */
	bool		budget_set;	/* explicit 571: preserve across exec */
	u_int		budget_logged; /* atomic one-shot diagnostics */
	struct sce_launch_record launch; /* 648/675, image lifetime; sp->lock */
	u_int		launch_logged; /* atomic bounded refusal diagnostics */
	uint32_t	proc_type_flags; /* 612 flag word, policy; sp->lock */
	bool		title;		/* default (title) profile; sp->lock */
	char sandbox_word[SCE_SANDBOX_WORD_LEN + 1]; /* 602 launch identity; fork/ Sony exec copy; sp->lock */
	char sandbox_path[MAXPATHLEN]; /* 600 source name; copied on fork, fresh at exec; sp->lock */
	/* Process lifecycle, PROC_LOCK (not the aspace/identity sx).
	 * Fresh on fork/exec; no retained controller or native thread pointer. */
	bool		suspended;	/* owns a native signal stop */
	bool		suspend_busy;	/* synchronous stop in progress */
	struct sce_evf_owner *evf; /* event flags, image lifetime */
	struct sce_sema_owner *sema; /* semaphore handles, image lifetime */
	struct sce_ipmi_owner *ipmi; /* independent image owner; detach before release */
	struct sce_namedobj_table namedobjs; /* process-local; sp->lock */
	uint8_t net_p2p_seed[16]; /* 54 P2P init, provisional; image lifetime, sp->lock */
	bool net_p2p_seed_set;
	u_int		refs;		/* process owner, sce_proc_hold(), Sony knotes */
};

/* Allocation transfers the supplied owning aspace reference to the new proc.
 * The fork handler alone may pass NULL, then set the pointer before publication. */
struct sce_aspace *sce_aspace_alloc(void);
struct sce_proc *sce_proc_alloc(struct sce_aspace *sa);
void sce_mdbg_detach(struct proc *, struct sce_proc *); /* PROC_LOCK */
void sce_clock_proc_init(struct proc *, struct sce_proc *);
int sce_clock_snapshot(struct thread *, uint64_t *, uint64_t *);
int	sce_aspace_xlock(struct sce_aspace *sa);
/* EWOULDBLOCK, owning no lock, instead of waiting for a copying fork. */
int	sce_aspace_xlock_nowait(struct sce_aspace *sa);
/* May sleep; returns xlocked, including on error. Repeat revoke after success. */
int	sce_aspace_fork_wait(struct sce_aspace *sa);
int	sce_fork_load(void);
void	sce_fork_unload(void);
/* Called with aspace xlocked; returns xlocked, including on error. */
int sce_gpu_revoke(struct sce_aspace *, uint64_t, uint64_t);
int sce_gpu_revoke_object(struct sce_aspace *, struct vm_object *, uint64_t, uint64_t);
/* The current Sony process's state; asserts the Sony sysvec. */
struct sce_proc	*sce_proc_get(struct proc *p);
/* imgact_sce only: fresh state for a Sony exec, by the previous sysvec. */
struct sce_proc	*sce_proc_exec(struct proc *p);
/* Capture launch identity before exec_new_vmspace frees the old Sony state. */
void	sce_sandbox_exec_word(struct proc *p, char *word);
void	sce_appinfo_exec_copy(struct proc *p, uint8_t *info);
void	sce_proc_free(struct proc *p);
void	sce_dynlib_obj_free(struct sce_obj *);
/* With the proc lock held: process state with a reference, or NULL (also
 * for every process that does not run the Sony sysvec). */
struct sce_proc	*sce_proc_hold(struct proc *p);
void	sce_proc_release(struct sce_proc *sp);
/* Caller already owns a reference, directly or via a live sce_proc. */
void	sce_aspace_hold(struct sce_aspace *sa);
void	sce_aspace_release(struct sce_aspace *sa);

/* Dynlib operations require sp->aspace->lock (exclusive for mutations). */
int	sce_dynlib_load_system(struct thread *td, struct sce_proc *sp,
	    const char *word, const char *path, bool title, enum sce_exec_role role,
	    struct sce_obj **objp);
int	sce_dynlib_load(struct thread *td, struct sce_proc *sp, struct vnode *vp,
	    const char *path, enum sce_exec_role role, struct sce_obj **objp);
int	sce_dynlib_relocate(struct thread *td, struct sce_proc *sp,
	    struct sce_obj *obj);
int	sce_dynlib_relocate_pending(struct thread *td, struct sce_proc *sp);
int	sce_dynlib_binding(struct sce_proc *, struct sce_obj *, uint32_t,
	    struct sce_obj **, vm_offset_t *);
int	sce_dynlib_bind_pending(struct thread *, struct sce_proc *, struct sce_obj *);
int	sce_dynlib_data_need(struct sce_proc *, struct sce_obj *, const char **);
bool	sce_dynlib_function_reloc(struct sce_proc *, struct sce_obj *,
	    const Elf64_Rela *);
int	sce_dynlib_lazy_miss(struct thread *, uint64_t, uint64_t);
void	sce_dynlib_plt_record(struct thread *, struct sce_obj *, const Elf64_Rela *, size_t);
int	sce_dynlib_plt_setup(struct thread *, struct sce_proc *, struct sce_obj *);
int	sce_dynlib_import_name(struct sce_obj *, const char *, char[12], int *, int *);
void	sce_dynlib_escape(char *, size_t, const char *, size_t);
void	sce_dynlib_unload_after(struct thread *td, struct sce_proc *sp,
	    struct sce_obj *last);
void	sce_dynlib_settle(struct sce_proc *sp);
void	sce_dynlib_refused(struct thread *td, const char *path, const char *why);
void	sce_dynlib_missing(struct thread *td, const char *module, const char *file);
void	sce_dynlib_unresolved_provider(struct thread *td, const char *module,
	    const char *provider);
struct sce_obj *sce_dynlib_find_handle(struct sce_proc *sp, int handle);
int	sce_dynlib_dlsym(struct sce_obj *obj, const char *name, vm_offset_t *addrp);
void	sce_nid(const char *name, char out[12]);

/* sce_dbg.c: module map for debugging tools (S20). */
void	sce_dbg_mapped(struct proc *p, struct sce_obj *obj);

int	sce_dynlib_vnode_matches(struct thread *, struct vnode *, const char *);
int	sce_dynlib_load_path(struct thread *td, struct sce_proc *sp,
	    const char *path, bool title, enum sce_exec_role role, struct sce_obj **objp);
int	sce_dynlib_substitute_load(void);
void	sce_dynlib_substitute_unload(void);
#endif /* _KERNEL */

#endif /* !_COMPAT_SCE_SCE_DYNLIB_H_ */
