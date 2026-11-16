/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * XI, the kernel-translator interface (S32 spike, op-xe1.26.4;
 * docs/research/s32-arm64-x86jit.md 3.0-3.8; ADR-018 decision 4). Our own
 * protocol, not a Sony fact, so never in contracts/ (ADR-009). This header is
 * the single source of the layouts and numbers; runtime/orbis-xlate/xi-abi
 * mirrors it by hand and its test compiles a C probe against this file.
 * The specification is runtime/orbis-xlate/XI.md. Version 5 (M3t-3):
 * unchanged v4 layouts/behavior, explicit lifecycle ABI (execution in later packets).
 * Native host contexts and kernel-private records are not portable XI objects.
 * Kernel and translator accept exactly their own XI_VERSION. Everything outside _KERNEL must compile in
 * the host tests, which include compat/sce/sce_dynlib.h without _KERNEL.
 */
#ifndef _COMPAT_SCE_SCE_XI_H_
#define	_COMPAT_SCE_SCE_XI_H_

#ifdef _KERNEL
#include <sys/types.h>
#include <sys/signal.h>
#else
#include <stdint.h>
#endif

#define	XI_VERSION		5

/* S32's pinned public FreeBSD amd64 VDSO signal entry. This is an offset
 * within the guest shared page, not a host or firmware address. */
#define XI_X86_SIGCODE_OFFSET 0x2e0UL

/* Gate: bits 63..32 of the syscall number register (rax on amd64). */
#define	XI_TAG_SHIFT		32
#define	XI_TAG_NATIVE		0x00000000U	/* translator's own call: native policy, native table */
#define	XI_TAG_GUEST		0x58490001U	/* guest call: low 32 bits = guest eax */
#define	XI_TAG_CTL		0x58490002U	/* control op: low 32 bits = XI_CTL_* */

/* Control operations (low 32 bits under XI_TAG_CTL). */
#define	XI_CTL_REGISTER_PROCESS	1	/* (version, start_out, start_size, registration_ptr) */
#define	XI_CTL_REPORT		2	/* (kind, a, b, c) */
#define	XI_CTL_RAISE_TRAP	3	/* (XI_TRAP_* form, detail, address); RIP = xc_rip */
#define	XI_CTL_THR_PREPARE	4	/* (registration_ptr, start_out, start_size) */
#define	XI_CTL_HOST_SIGRETURN	5	/* (token, host_context): host-only restore */
#define	XI_CTL_SIG_DELIVER	6	/* (expected_next_sequence): one guest frame */
#define	XI_CTL_QUERY_FETCH	7	/* (guest 4 KiB page): XI_FETCH_*, valid-PTE P */
#define	XI_CTL_CHECKPOINT	8	/* (): owned FP execution/completion gate; no replacement */
#define XI_CTL_LIFECYCLE_BEGIN	9	/* (version, descriptor_ptr, descriptor_size) */
#define XI_CTL_LIFECYCLE_QUIESCE	10	/* (version, descriptor_ptr, descriptor_size) */
#define XI_CTL_LIFECYCLE_ARM	11	/* (version, descriptor_ptr, descriptor_size) */
#define XI_CTL_LIFECYCLE_FINISH	12	/* (version, descriptor_ptr, descriptor_size) */
#define XI_CTL_LIFECYCLE_ABORT	13	/* (version, descriptor_ptr, descriptor_size) */
#define XI_CTL_CHILD_CREATE 14 /* (version, xi_child pointer, size); real PID */
#define XI_CTL_CHILD_POLL 15 /* (PID): 1 only after exit or VM detach */
#define XI_CTL_CHILD_MAP 16 /* (cursor, uint64_t[3] out): next guest mapping */
#define XI_CTL_DYNLIB_RECORD 17 /* (version, out, size, sequence); RAX=0/RDX=current image; one-use */
#define	XI_CTL_COUNT		18	/* bound, never an operation */
#define XI_CHILD_MAP_TRAP 0x100U /* non-anonymous/non-file object: never transfer */
#define	XI_FETCH_ALLOW 0U
#define	XI_FETCH_PROTECTION 1U
#define	XI_FETCH_NOT_PRESENT 2U
#define	XI_SIGRETURN_COMMITTED	1ULL	/* xc_aux[1], successful guest417 only */

/* REPORT kinds and their codes. */
#define	XI_REPORT_EXIT		1	/* a = XI_EXIT_*, b = guest RIP, c = address or vector */
#define	XI_REPORT_INIT		2	/* a = XI_INIT_*, b = error value or address */
#define	XI_REPORT_PANIC		3	/* a = source line, b = c = 0 */
#define	XI_REPORT_LIFT		4	/* a = guest RIP, b = bytes 0-7, c = bytes 8-14 | length << 56 */
#define	XI_REPORT_CONFIG	5	/* a = span top, b = x86jit commit (first 16 hex digits), c = XI_CFG_* */
#define	XI_REPORT_SELFTEST	6	/* a = checks run, b = bitmap of passed checks */
#define	XI_REPORT_STATS		7	/* a = x86jit compile ns, b = guest calls, c = 0; before guest exit */
#define	XI_REPORT_JIT		8	/* C1: successful units, host bytes, thread instructions */
#define	XI_REPORT_C1_PHASE	9	/* diagnostic v1 header: version, phase (1..4), thread calls */
#define	XI_REPORT_C1_COMPILE	10	/* shared compile ns, successful blocks, regions */
#define	XI_REPORT_C1_LOCK	11	/* diagnostic lock snapshot v1, tagged payloads */
/* Test-only runtime witnesses, accepted only for XI_START_M3_WITNESS execs.
 * Pointer payloads are synchronously copied for SDT; never retained or logged. */
#define XI_REPORT_M3_RECOVERED 12 /* a=host PC, b=exact guest site or0, c=landing(0/1) */
#define XI_REPORT_M3_EXIT      13 /* a=start flags, b=XiCtx pointer, c=provenance below */
#define XI_M3_FAULT_TRAP       1
#define XI_M3_FAULT_HOST       3 /* HostAccess + raw host fault */
#define XI_M3_FETCH_ABSENT     5 /* installed fetch policy, absent, P=0 */
#define XI_M3_FETCH_PROTECTION 7 /* installed fetch policy, protection, P=0/1 */
#define XI_REPORT_M3_RESUME    14 /* a=XiCtx pointer, b=sizeof(XiCtx), c=0 */
#define XI_REPORT_M3_DELIVER   15 /* a=XiCtx pointer, b=sizeof(XiCtx), c=admission seq */
#define XI_REPORT_M3_EXEC_SITE 16 /* a=interrupted compiled PC, b=guest site, c=host token */
#define XI_REPORT_M3T2_BOUNDARY 17 /* a=XiCtx, b=sizeof(XiCtx), c=0 execution/1 completion */
/* PATH: a=kind | family<<8 | caller<<16, b=host PC, c=region entry/fetch byte.
 * SITE precedes PATH: a=instruction RIP, b=exact transfer RIP or0, c=width. */
#define XI_REPORT_M3_PATH 18
#define XI_REPORT_M3_PATH_SITE 19
#define XI_REPORT_M3_POLICY 20 /* a=Vm::precise_split_stores(), b=c=0 */
/* Owned Interrupted evidence: a=deferred(0/1), b=kinds bitset, c=section count.
 * Kinds: lift1, compile2, publish4, tier-up wait8, region build16. */
#define XI_REPORT_M3_INTERRUPTION 21
/* Interrupted path scalars precede REPORT21; boundary = chain, site RIP or0, 0. */
#define XI_REPORT_M3_INTERRUPTED_SITE 22
#define XI_REPORT_M3_INTERRUPTED_PATH 23
#define XI_REPORT_M3_INTERRUPTED_BOUNDARY 24
#define XI_REPORT_M3_COMPILED_UNIT 25 /* compiled entry, published host start, length */
/* Test-only scalar lifecycle sites; no guest pointers or state mutation. */
#define XI_REPORT_M3T3_BASE 26
#define XI_REPORT_M3T3_LAST 51
/* Private A1 fatal diagnostics, independent of witness flags. kind-BASE:
 * unsupported signal, unbound handle, outside codemap, no exact site,
 * no eligible recovery metadata, engine rejected exact recovery site.
 * a=original host PC, b=ESR, c=FAR. No guest state or fd output. */
#define XI_REPORT_A1_HOST_FAULT_BASE 52
#define XI_REPORT_A1_HOST_FAULT_LAST 57
/* Normal allocation and cache activity diagnostics for every translated process (no test flag).
 * a=xi_mem_field, b=value, c=(lifetime_token << 32) | sequence.
 * lifetime_token is a nonzero 32-bit process-image token, renewed in a copying
 * fork child after repair, before dispatch resumes. sequence is 32 bits, starts
 * at 1 per lifetime and never wraps (reporting stops on exhaustion). Every
 * field carries this identity; CONFIG/timestamps do not define lifetimes.
 * Every sample emits all fields. Unknown commitment is XI_MEM_UNKNOWN, not 0.
 * Independent concurrent snapshots; categories do not sum to RSS. No compiler
 * lock; provider/vCPU registries, background queue and code-map writer locks
 * are acquired.
 * Code-map sampling may reclaim obsolete metadata. Excludes
 * compiler contexts, cache tables/indices, link slots, ChildArena and allocator
 * overhead. Reserved code is provider capacity, including pending/failed
 * definitions; committed bytes are page-rounded extents, not residency. Field IDs are stable; append, do not renumber. */
#define XI_REPORT_MEM 59 /* 58 is XI_REPORT_CHILD_FAILURE below */
#define XI_MEM_UNKNOWN UINT64_MAX
enum xi_mem_field {
	XI_MEM_COMPILED_UNITS_LIVE = 1, /* finalized retained units; invalidation does not free */
	XI_MEM_COMPILED_UNITS_TOTAL = 2, /* lifetime finalized units, even rejected publications */
	XI_MEM_CODE_BYTES_EMITTED = 3, /* finalized lengths incl. pools, excluding padding */
	XI_MEM_CODE_BYTES_RESERVED = 4, /* logical code-region capacity, including unused tails */
	XI_MEM_CACHE_INTERPRETED_ENTRIES = 5,
	XI_MEM_CACHE_COMPILED_ENTRIES = 6, /* single-block publications */
	XI_MEM_CACHE_REGION_ENTRIES = 7, /* multi-span publications */
	XI_MEM_INTERPRETED_IR_BYTES = 8, /* estimate: block + Arc + ops capacity per key;
	    excludes queued/executing IR and nested allocations */
	XI_MEM_CODEMAP_BYTES = 9, /* process-wide live/deferred fault metadata; can decrease */
	XI_MEM_BACKGROUND_QUEUE_LEN = 10, /* waiting requests, excludes active batch */
	XI_MEM_BACKGROUND_IN_FLIGHT = 11, /* active batch requests until publication completes */
	XI_MEM_VCPU_COUNT = 12, /* live vCPUs; following bytes summed over them */
	XI_MEM_VCPU_STATE_BYTES = 13, /* inline state + return/fault/dispatch/accounting storage;
	    excludes config/override trees, evidence and embedder storage */
	XI_MEM_VCPU_FAST_RESOLVE_BYTES = 14, /* fixed fast-resolve arrays */
	XI_MEM_VCPU_SCRATCH_BYTES = 15, /* interpreter temporary capacity */
	XI_MEM_VCPU_REFILL_BYTES = 16, /* map capacity * key/value size; excludes hash overhead */
	XI_MEM_GUEST_RAM_RESERVED = 17, /* backing extent including spare embedder backing */
	XI_MEM_GUEST_RAM_COMMITTED = 18, /* owned allocation, not residency; UNKNOWN if external */
	XI_MEM_MEMORY_TRACKING_BYTES = 19, /* allocated code/watch/dirty bitmap capacities;
	    lazily resident; excludes sparse index and alias trees */
	/* Lifetime activity counts, independently sampled; not bytes. */
	XI_MEM_INVALIDATION_CALLS = 20, /* calls, including victim-free writes and explicit flushes */
	XI_MEM_INVALIDATION_BLOCKS_DROPPED = 21, /* cache entries removed; regions count once */
	XI_MEM_TIER_BG_SUBMITTED = 22, /* backend-accepted requests; excludes Busy/Unsupported */
	XI_MEM_TIER_BG_DUPLICATES_SKIPPED = 23, /* submission attempts skipped for an already-pending key */
	XI_MEM_TIER_BG_COMPLETED = 24, /* dispatcher-received completions, including failures */
	XI_MEM_TIER_BG_PUBLISHED = 25, /* completions installed in the cache */
	XI_MEM_TIER_BG_REJECTED = 26, /* discarded completions; sum of next three reasons */
	XI_MEM_TIER_BG_REJECTED_GENERATION = 27, /* source publication snapshot invalidated */
	XI_MEM_TIER_BG_REJECTED_COMPILE_FAILED = 28, /* backend compilation/publication failed; interpreted IR returned */
	XI_MEM_TIER_BG_SUPERSEDED = 29, /* request lost pending ownership or compiled entry superseded it */
	XI_MEM_LOCAL_FULL_INVALIDATIONS = 30, /* translator whole-cache mapping/loader fallbacks */
	XI_MEM_LOCAL_RANGE_INVALIDATIONS = 31, /* translator range calls, including victim-free ranges */
	XI_MEM_LOCAL_RANGE_BYTES_INVALIDATED = 32, /* sum of rounded range lengths; excludes full fallbacks */
	/* One primary reason per mapping full fallback; independently sampled. */
	XI_MEM_LOCAL_FULL_DYNLIB_LOAD = 33,
	XI_MEM_LOCAL_FULL_DYNLIB_UNLOAD = 34,
	XI_MEM_LOCAL_FULL_DYNLIB_RELOCATE = 35,
	XI_MEM_LOCAL_FULL_BATCH = 36,
	XI_MEM_LOCAL_FULL_TRUNCATE = 37,
	XI_MEM_LOCAL_FULL_FTRUNCATE = 38,
	XI_MEM_LOCAL_FULL_OPEN_TRUNC = 39,
	XI_MEM_LOCAL_FULL_DMEM_RELEASE = 40,
	XI_MEM_LOCAL_FULL_SHARED_MAPPING = 41,
	XI_MEM_LOCAL_FULL_UNKNOWN_MAPPING = 42,
	XI_MEM_LOCAL_FULL_FIXED_SHARED = 43,
	XI_MEM_LOCAL_FULL_FIXED_UNKNOWN = 44,
	XI_MEM_LOCAL_FULL_BAD_ARGS_OR_PARTIAL = 45,
	XI_MEM_LOCAL_FULL_STACK_LIMIT = 46,
	XI_MEM_DYNLIB_RECORDS_USED = 47, /* complete records, including empty */
	XI_MEM_RELEASE_FAILED = 48,
	XI_MEM_RELEASE_CONCURRENT = 49,
	XI_MEM_RELEASE_HISTORY_INCOMPLETE = 50,
	XI_MEM_RELEASE_MISSING_RANGE = 51,
	XI_MEM_RELEASE_BLOCKING_INTERVAL = 52,
	XI_MEM_DYNLIB_ERROR_WITHOUT_RECORD = 53,
	XI_MEM_DYNLIB_RESTART = 54,
	XI_MEM_DYNLIB_OVERFLOW = 55,
	XI_MEM_DYNLIB_MISMATCH = 56,
	XI_MEM_DYNLIB_MISSING_RECORD = 57,
	XI_MEM_DYNLIB_CONCURRENT = 58,
	XI_MEM_DYNLIB_BACKING = 59,
	/* Image-lifetime executable shared history and avoided full calls. */
	XI_MEM_SHARED_EXEC_EVER = 60,
	XI_MEM_AVOIDED_FULL_DYNLIB_LOAD = 61,
	XI_MEM_AVOIDED_FULL_DYNLIB_UNLOAD = 62,
	XI_MEM_AVOIDED_FULL_TRUNCATE = 63,
	XI_MEM_AVOIDED_FULL_FTRUNCATE = 64,
	XI_MEM_AVOIDED_FULL_OPEN_TRUNC = 65,
	XI_MEM_AVOIDED_FULL_SHARED_MAPPING = 66,
	XI_MEM_AVOIDED_FULL_UNKNOWN_MAPPING = 67,
	XI_MEM_AVOIDED_FULL_FIXED_SHARED = 68,
	XI_MEM_AVOIDED_FULL_FIXED_UNKNOWN = 69,
	/* Provider counters are not RSS; observer counts include
	 * foreground/background failures before cache publication or rejection. */
	XI_MEM_CODE_REGIONS = 70,
	XI_MEM_CODE_MAPPING_VIEWS = 71,
	XI_MEM_CODE_PROCESS_RESERVATION_BYTES = 72,
	XI_MEM_CODE_BYTES_COMMITTED = 73,
	XI_MEM_CODE_BYTES_USED = 74,
	XI_MEM_CODE_BYTES_FREE = 75,
	XI_MEM_CODE_LARGEST_FREE_EXTENT = 76,
	XI_MEM_CODE_ALLOCATION_FAILURES = 77,
	XI_MEM_CODE_ALLOCATION_METADATA_BYTES = 78,
	XI_MEM_TIER_BG_FAILED_DESCRIPTOR_LIMIT = 79,
	XI_MEM_TIER_BG_FAILED_CODE_SPACE = 80,
	XI_MEM_TIER_BG_FAILED_OTHER_BACKEND = 81,
	XI_MEM_TIER_BG_INTERPRETER_ONLY = 82,
	XI_MEM_TIER_BG_INTERPRETER_ONLY_SKIPPED = 83,
	XI_MEM_COMPILE_FAILED_DESCRIPTOR_LIMIT = 84,
	XI_MEM_COMPILE_FAILED_CODE_SPACE = 85,
	XI_MEM_COMPILE_FAILED_OTHER_BACKEND = 86,
	XI_MEM_COMPILE_FAILED_UNCLASSIFIED = 87,
	/* Automatic provider kind, derived at pin 00400e9: 0 unselected/unknown,
	 * 1 Unix aliases, 2 anonymous W^X, 3 system, 4 macOS MAP_JIT.
	 * Fallback count: aliases -> anonymous -> system (0..2), MAP_JIT ->
	 * system (0..1). Independently sampled; a selection in progress can
	 * report unknown. Failure ops are x86jit CodeMemoryFailureOp IDs
	 * (0 none, 1 object create); errno is sign-extended i32 (0 unavailable).
	 * Each op/errno pair uses one packed load; first and last
	 * pairs are sampled independently. */
	XI_MEM_CODE_PROVIDER_KIND = 88,
	XI_MEM_CODE_PROVIDER_FALLBACK = 89,
	XI_MEM_CODE_FIRST_FAILURE_OP = 90,
	XI_MEM_CODE_FIRST_FAILURE_ERRNO = 91,
	XI_MEM_CODE_LAST_FAILURE_OP = 92,
	XI_MEM_CODE_LAST_FAILURE_ERRNO = 93,
	/* Source barrier: 0 Process, 1 Degraded; errno is signed i32, 0 absent.
	 * Retirement counts are parent-only, once after native detach. */
	XI_MEM_SOURCE_BARRIER_MODE = 94,
	XI_MEM_SOURCE_BARRIER_FAILURES = 95,
	XI_MEM_SOURCE_BARRIER_LAST_ERRNO = 96,
	XI_MEM_SHARED_CHILD_RETIREMENTS = 97,
	XI_MEM_SHARED_CHILD_RETIRE_NOT_FOUND = 98,
};
/* Per-VM elapsed host time and dispatch counters, sampled with MEM and the same
 * c identity. Detailed timing requires XI_START_TIME_ACCOUNTING; default off.
 * Helpers/fetch are sampled overlapping subsets, never additive totals.
 * Exit outside_ns excludes the outstanding interval; running vCPU/worker totals
 * may lag. Standalone step_one and restricted child execution are excluded. */
#define XI_REPORT_TIME 60
enum xi_time_field {
	XI_TIME_INTERPRETER_NS = 1,
	XI_TIME_COMPILED_NS = 2,
	XI_TIME_FOREGROUND_COMPILE_NS = 3,
	XI_TIME_BACKGROUND_COMPILE_NS = 4,
	XI_TIME_HELPERS_CALLS = 5,
	XI_TIME_HELPERS_SAMPLES = 6,
	XI_TIME_HELPERS_SAMPLE_NS = 7,
	XI_TIME_FETCH_TRANSLATE_CALLS = 8,
	XI_TIME_FETCH_TRANSLATE_SAMPLES = 9,
	XI_TIME_FETCH_TRANSLATE_SAMPLE_NS = 10,
	XI_TIME_EXIT_SYSCALL_COUNT = 11,
	XI_TIME_EXIT_SYSCALL_OUTSIDE_NS = 12,
	XI_TIME_EXIT_FAULT_COUNT = 13,
	XI_TIME_EXIT_FAULT_OUTSIDE_NS = 14,
	XI_TIME_EXIT_INTERRUPTED_COUNT = 15,
	XI_TIME_EXIT_INTERRUPTED_OUTSIDE_NS = 16,
	XI_TIME_EXIT_PORT_IO_COUNT = 17,
	XI_TIME_EXIT_PORT_IO_OUTSIDE_NS = 18,
	XI_TIME_EXIT_MMIO_COUNT = 19,
	XI_TIME_EXIT_MMIO_OUTSIDE_NS = 20,
	XI_TIME_EXIT_HLT_COUNT = 21,
	XI_TIME_EXIT_HLT_OUTSIDE_NS = 22,
	XI_TIME_EXIT_BUDGET_COUNT = 23,
	XI_TIME_EXIT_BUDGET_OUTSIDE_NS = 24,
	XI_TIME_EXIT_OTHER_COUNT = 25,
	XI_TIME_EXIT_OTHER_OUTSIDE_NS = 26,
	XI_TIME_BLOCK_LOOKUPS = 27,
	XI_TIME_BLOCK_MISSES = 28,
	XI_TIME_INDIRECT_BRANCH_RESOLVES = 29,
	XI_TIME_CHAIN_HITS = 30,
	XI_TIME_TIER_UP_LATENCY_NS = 31,
	XI_TIME_TIER_UP_LATENCY_COUNT = 32,
	/* Fetch fields require detailed timing. Hit calls/misses are exact
	 * resolves, excluding private fast-cache hits/chains; hit duration is
	 * sampled 1-in-64. Approval/lift totals are exact elapsed ns and overlap
	 * hit samples; miss subsets plus other exclude foreground compilation.
	 * Approval is outermost callback time, excluding policy locks/waits.
	 * Miss other includes those waits, bookkeeping, publication and retries. */
	XI_TIME_FETCH_HITS_CALLS = 33,
	XI_TIME_FETCH_HITS_SAMPLES = 34,
	XI_TIME_FETCH_HITS_SAMPLE_NS = 35,
	XI_TIME_FETCH_MISSES = 36,
	XI_TIME_FETCH_APPROVAL_NS = 37,
	XI_TIME_FETCH_LIFT_NS = 38,
	XI_TIME_FETCH_MISS_APPROVAL_NS = 39,
	XI_TIME_FETCH_MISS_LIFT_NS = 40,
	XI_TIME_FETCH_MISS_OTHER_NS = 41,
};
#define	XI_C1_REPORT_VERSION	1
#define	XI_C1_UNMEASURED		UINT64_MAX /* unavailable counter, never a measured zero */
#define	XI_EXIT_HLT		1	/* v1 only; since v2 hlt raises XI_TRAP_PRIV */
#define	XI_EXIT_UNMAPPED	2	/* span limit: RAISE_TRAP PGFLT refused (ACCESSIBLE) */
#define	XI_EXIT_UNKNOWN_INSN	3	/* preceded by XI_REPORT_LIFT */
#define	XI_EXIT_EXCEPTION	4	/* a trap RAISE_TRAP refused */
#define	XI_EXIT_PORTIO		5
#define	XI_EXIT_INT80		6	/* Exit::Syscall from CD 80, not 0F 05 */
#define	XI_EXIT_OTHER		7
#define	XI_EXIT_TRAP_RETURNED	8	/* historical v2 code; v3 RAISE_TRAP may return 0 */
#define	XI_INIT_REGISTER	1
#define	XI_INIT_START		2	/* start block size or version wrong */
#define	XI_INIT_MAP		3	/* x86jit Vm construction or Vm::map failed */
#define	XI_INIT_BAND		4	/* the translator's heap or context block lies outside the band */
#define	XI_INIT_SPAN		5	/* b = xs_anon_base, at or above the span top (jexec ASLR on) */
#define XI_CFG_PRECISE_SPLIT_STORES 0x2U
#define	XI_CFG_FP_PUBLISH	0x1U	/* the translator publishes xc_fx/xc_ymmh */

/* RAISE_TRAP forms (a0); a1 = detail, a2 = address. The translator publishes the
 * context block first; the kernel takes the RIP from xc_rip. */
#define	XI_TRAP_EXC		1	/* a1 = vector; xc_rip = x86 saved RIP as x86jit reports it */
#define	XI_TRAP_INTN		2	/* int imm8 (CD ib): a1 = imm8; native RIP (at INT for a rejected gate) */
#define	XI_TRAP_PRIV		3	/* privileged instruction (hlt): xc_rip at the instruction */
#define	XI_TRAP_NONCANON	4	/* a2 = the non-canonical address; xc_rip at the instruction */
#define	XI_TRAP_PGFLT		5	/* a1 = XI_ACC_*, a2 = canonical address outside the span, or in the hole or band */
#define	XI_ACC_READ		1
#define	XI_ACC_WRITE		2
#define	XI_ACC_EXEC		4

/* Refusal reasons: fourth argument of sce:xi::refused (tag, code, error, reason). */
#define	XI_REFUSE_UNREGISTERED	1	/* EPROTO: guest call before REGISTER_PROCESS */
#define	XI_REFUSE_INDIRECT	2	/* ENOSYS: guest 0 or 198 */
#define	XI_REFUSE_ESCAPE	3	/* ENOSYS: guest call that would run guest code natively */
#define	XI_REFUSE_NARG		4	/* ENOSYS: more than six arguments */
#define	XI_REFUSE_CTL		5	/* EINVAL or ENOSYS: unknown, unimplemented or refused control op */
#define	XI_REFUSE_TAG		6	/* ENOSYS: unknown tag */
#define	XI_REFUSE_GUEST_VA	7	/* ENOMEM: Orbis call on the hole or the band */
#define	XI_REFUSE_NATIVE_VA	8	/* ENOMEM: native call on W outside the hole and the band */
#define	XI_REFUSE_NATIVE_FD	9	/* EPERM: native call that creates or destroys a descriptor */
#define	XI_REFUSE_NATIVE_SIG	10	/* ENOSYS: native sigfastblock, sigreturn, old sigaction, set/swapcontext */
#define	XI_REFUSE_NATIVE_PROC	11	/* ENOSYS: native fork family, execve; thr_new/thr_create in stage A */
#define	XI_REFUSE_BAND_FULL	12	/* ENOMEM: native mmap placed outside the band, undone */
#define	XI_REFUSE_NO_CTX	13	/* EPROTO: guest call or RAISE_TRAP from a thread without a block */
#define	XI_REFUSE_ACCESSIBLE	14	/* EINVAL: PGFLT on an address the native access reaches */

/* Translator placement on amd64 (oracle mode). The static image and its host
 * stack sit below 2 GiB (FreeBSD's static libc.a uses the small code model);
 * the kernel covers the rest of the hole with guard entries; everything the
 * translator maps at run time sits in the band. */
#define	XI_AMD64_HOLE_LO	0x70000000UL
#define	XI_AMD64_IMAGE_HI	0x7e000000UL	/* image must end at or below */
#define	XI_AMD64_STACK_TOP	0x7f800000UL
#define	XI_AMD64_STACK_SIZE	0x00800000UL
#define	XI_AMD64_HOLE_HI	0x80000000UL
#define	XI_AMD64_FRAME_OFF	256		/* native frame = STACK_TOP - this */
#define	XI_AMD64_BAND_LO	0x7e0000000000UL	/* 126 TiB */
#define	XI_AMD64_BAND_HI	0x7f0000000000UL	/* 127 TiB, exclusive */

/* A1: host-only mappings above the 47-bit guest window on arm64. */
/* The runtime identity view uses this same lower bound. */
#define XI_GUEST_MINUSER 0x10000UL
#define XI_GUEST_MAXUSER (1UL << 47)
#if defined(__aarch64__) && defined(__FreeBSD__) && !defined(SCE_HOST_AMD64)
#define XI_HOST_HOLE_LO 0x800000000000UL
#define XI_HOST_IMAGE_HI 0x80000e000000UL
#define XI_HOST_STACK_TOP 0x80000f800000UL
#define XI_HOST_MAIN_STACK_SIZE 0x00800000UL
#define XI_HOST_HOLE_HI 0x800010000000UL
#define XI_HOST_FRAME_OFF 256
#define XI_HOST_BAND_LO 0x810000000000UL
#define XI_HOST_BAND_HI 0x820000000000UL
#define XI_HOST_ELF_MACHINE EM_AARCH64
#define XI_GUEST_LIMIT(sv) ((sv)->sv_maxuser < XI_GUEST_MAXUSER ? (sv)->sv_maxuser : XI_GUEST_MAXUSER)
#else
#define XI_HOST_HOLE_LO XI_AMD64_HOLE_LO
#define XI_HOST_IMAGE_HI XI_AMD64_IMAGE_HI
#define XI_HOST_STACK_TOP XI_AMD64_STACK_TOP
#define XI_HOST_MAIN_STACK_SIZE XI_AMD64_STACK_SIZE
#define XI_HOST_HOLE_HI XI_AMD64_HOLE_HI
#define XI_HOST_FRAME_OFF XI_AMD64_FRAME_OFF
#define XI_HOST_BAND_LO XI_AMD64_BAND_LO
#define XI_HOST_BAND_HI XI_AMD64_BAND_HI
#define XI_HOST_ELF_MACHINE EM_X86_64
#define XI_GUEST_LIMIT(sv) ((sv)->sv_maxuser)
#endif

/* xs_flags. */
#define	XI_START_RET_IRET	0x1U	/* guest calls return as the full-iret path: RCX = R10 and
					 * R11 = RFLAGS at the call, R8-R10 kept (finding F1) */
#define	XI_START_SELFTEST	0x2U	/* run the native-policy self-test */
#define	XI_START_PUBLISH_FP	0x4U	/* informational since v3: FP publication is mandatory */
#define	XI_START_C1		0x8U	/* explicit test-only measurement mode */
#define	XI_START_C1_SPEED	0x10U
#define	XI_START_C1_TIER	0x20U	/* foreground threshold 50; requires SPEED */
#define	XI_START_C1_REGION	0x40U	/* background regions; requires SPEED and TIER */
#define	XI_START_C1_COUNT	0x80U
#define	XI_START_C1_OBSERVER	0x100U
#define	XI_START_C1_DIAGNOSTIC	0x200U /* absent: primary, counters off, FP on */
#define	XI_START_C1_MASK		0x3f8U /* CONFIG c preserves these test bits verbatim */
/* Packet W: explicit test backend, never a production tiering heuristic. */
#define XI_START_M3_WITNESS 0x400U
#define XI_START_M3_INTERPRETER 0x800U
#define XI_START_M3_REGION 0x1000U
#define XI_START_M3_COMPILE_HOLD 0x2000U /* bounded upstream test support only */
#define XI_START_M3_PREATTACHED 0x4000U /* H is READY before native owner release */
#define XI_START_M3_BACKGROUND 0x8000U
#define XI_START_M3_MASK 0xfc00U
#define XI_START_SERVICE_WORD 0x10000U /* K publishes registered slot service word */
/* Production interpreter-first blocks; N = 1 << k. Exclusive with all C1/M3
 * experiments and SELFTEST; the threshold field requires TIER_BG. No regions. */
#define XI_START_TIER_BG 0x20000U
#define XI_START_TIME_ACCOUNTING 0x400000U /* opt-in detailed elapsed timing */
#define XI_START_TIER_LOG2_SHIFT 18U
#define XI_START_TIER_LOG2_MASK 0x3c0000U
#define XI_SERVICE_WORD_OFFSET 52U /* aligned uint32_t, K writes on owner return */
#define	XI_START_KNOB_MASK	(XI_START_SELFTEST | XI_START_PUBLISH_FP | XI_START_C1_MASK | XI_START_M3_MASK | XI_START_TIER_BG | XI_START_TIER_LOG2_MASK | XI_START_TIME_ACCOUNTING)

/* Keep identical to xi-abi::start_flags_valid; reject before exec as well. */
static inline int
xi_start_flags_valid(uint32_t flags)
{

	if ((flags & ~XI_START_KNOB_MASK) != 0)
		return (0);
	if ((flags & XI_START_TIER_LOG2_MASK) != 0 &&
	    (flags & XI_START_TIER_BG) == 0)
		return (0);
	if ((flags & XI_START_TIER_BG) != 0)
		return ((flags & (XI_START_C1_MASK | XI_START_M3_MASK |
		    XI_START_SELFTEST)) == 0);
	if ((flags & XI_START_M3_MASK) != 0)
		return ((flags & (XI_START_M3_INTERPRETER | XI_START_M3_REGION)) !=
		    (XI_START_M3_INTERPRETER | XI_START_M3_REGION) &&
		    (flags & XI_START_M3_WITNESS) != 0 &&
		    (flags & (XI_START_C1_MASK | XI_START_SELFTEST)) == 0);
	if ((flags & XI_START_C1) == 0)
		return ((flags & XI_START_C1_MASK) == 0);
	if ((flags & XI_START_SELFTEST) != 0 ||
	    ((flags & XI_START_C1_TIER) != 0 && (flags & XI_START_C1_SPEED) == 0) ||
	    ((flags & XI_START_C1_REGION) != 0 && (flags & XI_START_C1_TIER) == 0))
		return (0);
	if ((flags & XI_START_C1_DIAGNOSTIC) == 0 &&
	    ((flags & (XI_START_C1_COUNT | XI_START_C1_OBSERVER)) != 0 ||
	    (flags & XI_START_PUBLISH_FP) == 0))
		return (0);
	return (1);
}

/* Additive M3t-4 controls; no v5 context/start layout changes. Runtime host
 * resources are exclusively child-owned. CREATE is never a guest syscall. */
struct xi_child {
    uint32_t xch_size, xch_version;
    uint64_t xch_flags, xch_entry, xch_arg;
    uint64_t xch_stack, xch_stack_size, xch_tls;
    uint64_t xch_registration, xch_start_out;
};
_Static_assert(sizeof(struct xi_child) == 72, "xi_child size");
#define XI_REPORT_CHILD_FAILURE 58 /* a=reason, b=guest RIP, c=detail */
/* REPORT58 guest-fault detail: fixed numeric evidence, never guest bytes.
 * Version 2: appends syscall_count/last_syscall and entry_fs_base (the child
 * CpuState FS base when child_entry started) and the first syscall completion
 * that changed FS (1-based index, number, new value, first two arguments,
 * completion RAX and RFLAGS; index 0: none) and the 8 bytes the runtime reads
 * at the parms of the last successful sysarch SET_FSBASE after the call, and
 * the completion RAX and RFLAGS of the last forwarded syscall;
 * count=0 means no guest call
 * forwarded (last_syscall=0). known/not_applicable bits 0..7 correspond to vector, length,
 * address, operand base/size, access, transfer access/size. Other unavailable
 * scalar values are zero with an explicit kind/presence bit; see research note.
 * a=0x100, b=saved RIP, c=pointer to this synchronously copied record. */
#define XI_CHILD_FAULT_VERSION 2
struct xi_child_fault {
    uint32_t size, version;
    uint64_t known;
    uint64_t not_applicable;
    uint64_t path;
    uint64_t path_host;
    uint64_t path_entry;
    uint64_t site_rip;
    uint64_t site_width;
    uint64_t origin;
    uint64_t cause;
    uint64_t class;
    uint64_t vector;
    uint64_t error_kind;
    uint64_t error;
    uint64_t error_mask;
    uint64_t instruction_rip;
    uint64_t instruction_len;
    uint64_t address;
    uint64_t precision;
    uint64_t space;
    uint64_t operand_base;
    uint64_t operand_size;
    uint64_t access;
    uint64_t transfer_access;
    uint64_t transfer_size;
    uint64_t transfer_unit;
    uint64_t projection;
    uint64_t projection_kind;
    uint64_t projection_error;
    uint64_t projection_mask;
    uint64_t projection_fetch;
    uint64_t raw;
    uint64_t raw_platform;
    uint64_t raw_known;
    uint64_t raw_trap;
    uint64_t raw_error;
    uint64_t raw_address;
    uint64_t raw_esr;
    uint64_t raw_signal;
    uint64_t raw_signal_code;
    uint64_t raw_signal_address;
    uint64_t registers;
    uint64_t ram;
    uint64_t rep;
    uint64_t rep_source;
    uint64_t rep_destination;
    uint64_t rep_remaining;
    uint64_t rep_address_bits;
    uint64_t rep_element_size;
    uint64_t rep_df;
    uint64_t rep_flags;
    uint64_t rep_op; /* MOVS/STOS/LODS/CMPS/SCAS/INS/OUTS = 1..7 */
    uint64_t fs_base;
    uint64_t gs_base;
    uint64_t rsp;
    uint64_t syscall_count;
    uint64_t last_syscall;
    uint64_t entry_fs_base;
    uint64_t fs_change_index;
    uint64_t fs_change_syscall;
    uint64_t fs_change_value;
    uint64_t fs_change_arg0;
    uint64_t fs_change_arg1;
    uint64_t fs_change_rax;
    uint64_t fs_change_rflags;
    uint64_t set_parm_value;
    uint64_t last_rax;
    uint64_t last_rflags;
};
_Static_assert(sizeof(struct xi_child_fault) == 544, "xi_child_fault size");

/* Guest start state of a thread: REGISTER_PROCESS (main) or THR_PREPARE (stage B). */
struct xi_start {
	uint32_t	xs_size;	/*   0: sizeof(struct xi_start) */
	uint32_t	xs_version;	/*   4: XI_VERSION */
	uint64_t	xs_rip;		/*   8 */
	uint64_t	xs_rsp;		/*  16 */
	uint64_t	xs_rdi;		/*  24 */
	uint64_t	xs_rflags;	/*  32: main: PSL_USER (0x202), plus PSL_T if traced; THR_PREPARE: 0 */
	uint32_t	xs_mxcsr;	/*  40: main: 0x9fc0; THR_PREPARE: 0 (seeded from the creator) */
	uint16_t	xs_fpucw;	/*  44: main: 0x037f; THR_PREPARE: 0 */
	uint16_t	xs_pad0;	/*  46: 0 */
	uint64_t	xs_w_lo;	/*  48: vm_map_min */
	uint64_t	xs_w_hi;	/*  56: vm_map_max (exclusive) */
	uint64_t	xs_hole_lo;	/*  64: XI_HOST_HOLE_LO */
	uint64_t	xs_hole_hi;	/*  72: XI_HOST_HOLE_HI */
	uint64_t	xs_band_lo;	/*  80: XI_HOST_BAND_LO */
	uint64_t	xs_band_hi;	/*  88: XI_HOST_BAND_HI */
	uint64_t	xs_fsbase;	/*  96: main: 0; THR_PREPARE: tls_base */
	uint32_t	xs_flags;	/* 104: XI_START_* */
	uint32_t	xs_tid;		/* 108: this thread's lwpid */
	uint64_t	xs_anon_base;	/* 112: round_page(vm_daddr + RLIMIT_DATA max): Sony hint-less base */
};					/* 120 */
_Static_assert(sizeof(struct xi_start) == 120, "struct xi_start");

/* Loader effects are separate from checkpoint/completion consumption. The
 * kernel validates image generation and one-use sequence at CTL read. 4 KiB
 * ranges are half-open; FRESH proves a non-replacing private anonymous reserve.
 * Any other flag/header/version or FULL requires whole-cache invalidation.
 * Successful 594/595 completion publishes sequence in xc_aux[0] (zero on old
 * kernels); xc_aux[1] retains its signal-return meaning. Errors remain full. */
#define XI_DYNLIB_VERSION 1U
#define XI_DYNLIB_CAPACITY 64U
#define XI_DYNLIB_SEALED 1U
#define XI_DYNLIB_FULL 2U
#define XI_DYNLIB_FRESH 1U
struct xi_dynlib_range {
	uint64_t start, end;
	uint32_t flags, reserved;
};
struct xi_dynlib_record {
	uint32_t size, version;
	uint64_t generation, sequence;
	uint32_t syscall, flags, count, reserved;
	struct xi_dynlib_range ranges[XI_DYNLIB_CAPACITY];
};
_Static_assert(sizeof(struct xi_dynlib_range) == 24, "xi_dynlib_range");
_Static_assert(sizeof(struct xi_dynlib_record) == 1576, "xi_dynlib_record");

/* Per-thread band context; registration address alignment is 64, natural C
 * alignment is 8. Owner publishes complete guest state+FP for GUEST, RAISE_TRAP,
 * SIG_DELIVER and CHECKPOINT, clearing ret/pads/unused aux/reserved. Kernel
 * snapshots once, writes only fields authorized by xc_ret and commits ret last.
 * CHECKPOINT is read-only (ret/aux zero), never a CpuState/FP import or resume
 * authorization. No live Rust reference or borrowed user pointer survives a syscall. Raw host upcalls never
 * publish guest state. Bytes 0..959 retain v2 offsets, not v2 compatibility. */
#define	XI_CTX_ALIGN		64
#define	XI_GPR_RCX		1
#define	XI_GPR_R11		11
#define	XI_CTX_FP		0x1U	/* xc_flags: xc_fx and xc_ymmh are current */
/* RAISE_TRAP-only sentinel: never an architectural #PF error or frame value.
 * Accepted solely for legacy containment while guest delivery is disabled. */
#define	XI_PF_ERROR_UNAVAILABLE	UINT64_MAX
#define	XI_RET_FSBASE		0x1U	/* xc_ret: the kernel wrote xc_fsbase; load it */
#define	XI_RET_THR_EXIT		0x2U	/* non-last guest 431: leave host thread */
#define	XI_RET_CONTEXT		0x4U	/* import complete guest image; precedes host fixups */
#define	XI_RET_RESTART		0x8U	/* requires CONTEXT; guest syscall RIP, original args */
/* Only return sets 0, 1, 2, 4, 12 are valid; THR_EXIT is exclusive. Every
 * returning GUEST call except THR_EXIT produces CONTEXT, including errors. */
#define	XI_STATE_SYSCALL	1
#define	XI_STATE_TRAP		2
#define	XI_STATE_ASYNC		3
#define	XI_GUEST_MC_FLAGS_MASK	0x3U	/* HASSEGS=1, HASBASES=2 */
#define	XI_GUEST_XSTATE_MASK	0x7U	/* standard x87/SSE/AVX; not compacted */
#define	XI_HOST_FAULT		1
#define	XI_HOST_ASYNC		2
#define	XI_HOST_STACK_SIZE	65536U	/* usable; one inaccessible host page each side */
#define	XI_HOST_SLOT_SIZE	64U
#define	XI_HOST_SLOT_ALIGN	64U
#define	XI_ADMISSION_LIMIT	32U	/* copied events awaiting frame construction */
/* Full admission storage is fatal SIGILL with reason XI_ADMISSION_OVERFLOW
 * and a diagnostic counter, never silent loss or a sender errno. Active guest
 * frames do not occupy slots. Lossless native-queue deferral is M4. */
struct xi_ctx {
	uint32_t	xc_size;	/*   0: sizeof(struct xi_ctx) */
	uint32_t	xc_flags;	/*   4: exactly XI_CTX_FP for v5 publication */
	uint64_t	xc_gpr[16];	/*   8: x86 encoding order rax rcx rdx rbx rsp rbp rsi rdi r8-r15 */
	uint64_t	xc_rip;		/* 136: after the syscall instruction, or the trap RIP of the form */
	uint64_t	xc_rflags;	/* 144: architectural RFLAGS (IF set) */
	uint64_t	xc_fsbase;	/* 152 */
	uint64_t	xc_gsbase;	/* 160 */
	uint32_t	xc_ret;		/* 168: XI_RET_*; the translator zeroes it before each call */
	uint32_t	xc_pad0;	/* 172 */
	uint64_t	xc_aux[2];	/* 176: per-call; guest455 input aux[0]=tid; 594/595 output aux[0]=sequence; 417 output aux[1]=commit */
	uint8_t		xc_fx[512];	/* 192: canonical current guest FXSAVE, never host FP */
	uint8_t		xc_ymmh[256];	/* 704: YMM0-15 bits 255:128, XSAVE AVX order */
	uint64_t	xc_fault_addr;	/* 960: guest fault address */
	uint64_t	xc_err;		/* 968: guest architectural exception error */
	uint32_t	xc_trapno;	/* 976: FreeBSD amd64 guest trap number, not vector */
	uint32_t	xc_mc_flags;	/* 980: XI_GUEST_MC_FLAGS_MASK */
	uint16_t	xc_cs;		/* 984: guest selectors, never host registers */
	uint16_t	xc_ss;		/* 986 */
	uint16_t	xc_ds;		/* 988 */
	uint16_t	xc_es;		/* 990 */
	uint16_t	xc_fs;		/* 992 */
	uint16_t	xc_gs;		/* 994 */
	uint32_t	xc_state_kind;	/* 996: XI_STATE_* */
	uint64_t	xc_event_seq;	/* 1000: provenance, not suspend identity or host token */
	uint64_t	xc_xstate_bv;	/* 1008: XI_GUEST_XSTATE_MASK; absent = init state */
	uint64_t	xc_reserved;	/* 1016: zero */
};					/* 1024 */
_Static_assert(sizeof(struct xi_ctx) == 1024, "struct xi_ctx");

/* Copied once at REGISTER_PROCESS/THR_PREPARE; all reserved inputs zero.
 * Descriptor alignment 8; context/slot address alignment 64. Resources are
 * translator-owned, disjoint, live until thread teardown; see XI.md validation. */
struct xi_registration {
	uint32_t	xr_size;		/*   0: 128 */
	uint32_t	xr_version;		/*   4: XI_VERSION */
	uint64_t	xr_ctx;			/*   8: writable band context */
	uint64_t	xr_upcall;		/*  16: executable own host callback */
	uint64_t	xr_trampoline;		/*  24: executable own host entry */
	uint64_t	xr_host_stack_lo;	/*  32: page-aligned usable band bottom */
	uint64_t	xr_host_stack_size;	/*  40: XI_HOST_STACK_SIZE */
	uint64_t	xr_slot;		/*  48: band runtime slot; service word at byte 52 */
	uint64_t	xr_slot_size;		/*  56: XI_HOST_SLOT_SIZE */
	uint64_t	xr_reserved[8];		/*  64: all zero */
};
_Static_assert(sizeof(struct xi_registration) == 128, "struct xi_registration");

/* Kernel output on registered host stack, callback reads only. Native ucontext
 * layout stays in the host adapter, not XI. Callback ABI: void (*)(const struct
 * xi_host_event *). Sequences start at 1, never wrap; token binds owner,
 * registration generation and exact in-flight host frame, and is one-use. */
struct xi_host_event {
	uint32_t	xh_size;		/*  0: 64 */
	uint32_t	xh_version;		/*  4: XI_VERSION */
	uint32_t	xh_reason;		/*  8: XI_HOST_FAULT or XI_HOST_ASYNC */
	uint32_t	xh_signo;		/* 12: raw host signo; async 0 */
	int32_t		xh_code;		/* 16: signed raw host code; async 0 */
	uint32_t	xh_flags;		/* 20: zero, no defined flags */
	uint64_t	xh_token;		/* 24: nonzero opaque host-return token */
	uint64_t	xh_sequence;		/* 32: separate from guest event sequence */
	uint64_t	xh_tid;			/* 40: zero-extended native lwpid */
	uint64_t	xh_host_context;	/* 48: native context in registered stack */
	uint64_t	xh_addr;		/* 56: raw host fault address; async 0 */
};
_Static_assert(sizeof(struct xi_host_event) == 64, "struct xi_host_event");

/* Lifecycle wire values. Use fixed-width integers, never enum-typed fields.
 * These declarations do not enable lifecycle execution. See XI.md section 5.2. */
#define XI_LIFECYCLE_SIZE	256U
#define XI_LIFECYCLE_ALIGN	8U
#define XI_LIFECYCLE_KIND_FORK	1U
#define XI_LIFECYCLE_KIND_RFORK	2U
#define XI_LIFECYCLE_KIND_EXEC	3U
#define XI_LIFECYCLE_QUIESCE_QUERY	0U
#define XI_LIFECYCLE_QUIESCE_ACK	1U
#define XI_LIFECYCLE_QUIESCE_WAIT	2U
#define XI_LIFECYCLE_QUIESCE_REBOUND	3U
#define XI_LIFECYCLE_FINISH_COMMIT	0U
#define XI_LIFECYCLE_FINISH_ROLLBACK	1U
#define XI_LIFECYCLE_ABORT_REQUEST	0U
#define XI_LIFECYCLE_PHASE_IDLE	0U
#define XI_LIFECYCLE_PHASE_PREPARING	1U
#define XI_LIFECYCLE_PHASE_QUIESCING	2U
#define XI_LIFECYCLE_PHASE_FROZEN	3U
#define XI_LIFECYCLE_PHASE_ARMED	4U
#define XI_LIFECYCLE_PHASE_COPYING	5U
#define XI_LIFECYCLE_PHASE_REBUILDING	6U
#define XI_LIFECYCLE_PHASE_RELEASED	7U
#define XI_LIFECYCLE_PHASE_ABORTING	8U
#define XI_LIFECYCLE_PHASE_EXECUTING	9U
#define XI_LIFECYCLE_PHASE_CHILD_BOOTSTRAP	10U
#define XI_LIFECYCLE_OUTCOME_NONE	0U
#define XI_LIFECYCLE_OUTCOME_SIGNAL_RETRY	1U
#define XI_LIFECYCLE_OUTCOME_PARENT	2U
#define XI_LIFECYCLE_OUTCOME_CHILD	3U
#define XI_LIFECYCLE_OUTCOME_NATIVE_FAILED	4U
#define XI_LIFECYCLE_OUTCOME_ABORTED	5U
#define XI_LIFECYCLE_OUTCOME_EXEC_REPLACED	6U
#define XI_LIFECYCLE_OUTCOME_RUNTIME_FAILED	7U
#define XI_LIFECYCLE_OUTCOME_GUEST_FAILED	8U
#define XI_LIFECYCLE_PARTICIPANT_NONE	0U
#define XI_LIFECYCLE_PARTICIPANT_RUNNING	1U
#define XI_LIFECYCLE_PARTICIPANT_SAVED	2U
#define XI_LIFECYCLE_PARTICIPANT_ACTIVE_CALL	3U
#define XI_LIFECYCLE_PARTICIPANT_HELD	4U
#define XI_LIFECYCLE_PARTICIPANT_DETACHED	5U
#define XI_LIFECYCLE_PARTICIPANT_REBOUND	6U
#define XI_LIFECYCLE_F_SAVED	1ULL
#define XI_LIFECYCLE_F_ENGINE_INDEPENDENT	2ULL
#define XI_LIFECYCLE_F_TOKENS_DRAINED	4ULL
#define XI_LIFECYCLE_F_ENGINE_DISPOSED	8ULL
#define XI_LIFECYCLE_F_REBUILT	16ULL
#define XI_LIFECYCLE_F_EXEC_TERMINAL	32ULL
#define XI_LIFECYCLE_F_MASK	63ULL
#define XI_LIFECYCLE_ABORT_REASON_RESOURCE	1U
#define XI_LIFECYCLE_ABORT_REASON_INTERRUPTED	2U
#define XI_LIFECYCLE_ABORT_REASON_PROTOCOL	3U
#define XI_LIFECYCLE_PROTOCOL	0x52310001U
#define XI_LIFECYCLE_COMPLETION	0x52310002U
#define XI_LIFECYCLE_CHILD_REBUILD	0x52310003U
#define XI_LIFECYCLE_PARENT_REBUILD	0x52310004U
#define XI_LIFECYCLE_SHUTDOWN		0x52310006U
#define XI_LIFECYCLE_SHARED_VM	0x52310005U

/* Synchronous in/out descriptor: copy once after scalar version/size checks.
 * Natural/address alignment 8; all reserved and unused input fields are zero.
 * Kernel owns identities, counts, phase and results. Never retain this pointer. */
struct xi_lifecycle {
	uint32_t	xl_size;	/*   0: XI_LIFECYCLE_SIZE */
	uint32_t	xl_version;	/*   4: XI_VERSION */
	uint32_t	xl_kind;	/*   8: XI_LIFECYCLE_KIND_*; QUERY may use 0 */
	uint32_t	xl_command;	/*  12: operation-specific; BEGIN/ARM use 0 */
	uint64_t	xl_image_epoch;	/*  16: current kernel-issued process-image identity */
	uint64_t	xl_lifecycle_epoch;	/*  24: 0 on BEGIN; exact transaction thereafter */
	uint64_t	xl_coordinator_tid;	/*  32: kernel-issued zero-extended lwpid */
	uint64_t	xl_coordinator_generation;	/*  40: coordinator registration generation */
	uint64_t	xl_participant_tid;	/*  48: ACK/REBOUND target lwpid */
	uint64_t	xl_participant_generation;	/*  56: target registration generation */
	uint64_t	xl_guest_number;	/*  64: 2, 251 or 59, matching original publication */
	uint64_t	xl_guest_args[6];	/*  72: RDI, RSI, RDX, R10, R8, R9 */
	uint32_t	xl_phase;	/* 120: kernel output; expected phase on mutation */
	uint32_t	xl_outcome;	/* 124: kernel output only */
	uint32_t	xl_status;	/* 128: ABORT reason input; otherwise kernel guest errno */
	uint32_t	xl_participant_state;	/* 132: ACK/REBOUND claim; otherwise kernel output */
	uint64_t	xl_participant_count;	/* 136: frozen guest membership, including coordinator */
	uint64_t	xl_quiescent_count;	/* 144: accepted guest records, excluding workers */
	uint64_t	xl_flags;	/* 152: XI_LIFECYCLE_F_* assertions; other bits zero */
	uint64_t	xl_continuation_id;	/* 160: opaque inventory ID, never pointer or authority */
	uint64_t	xl_registration_ptr;	/* 168: child FINISH only: fresh xi_registration */
	uint64_t	xl_child_pid;	/* 176: kernel actual PID; 0 before creation */
	uint64_t	xl_origin_image_epoch;	/* 184: kernel parent image identity for child correlation */
	int32_t	xl_native_error;	/* 192: kernel diagnostic native errno, possibly ERESTART */
	uint32_t	xl_reserved0;	/* 196: zero */
	uint64_t	xl_reserved[7];	/* 200: all zero */
};
_Static_assert(sizeof(struct xi_lifecycle) == XI_LIFECYCLE_SIZE, "struct xi_lifecycle");
_Static_assert(_Alignof(struct xi_lifecycle) == XI_LIFECYCLE_ALIGN, "xi_lifecycle alignment");

/* Per-process XI state, embedded in struct sce_proc. Selection survives Sony
 * exec/fork; translated fork state is installed by the lifecycle adapter.
 * Outside _KERNEL with fixed-width types: host tests embed sce_proc. */
struct sce_xi_proc {
	uint8_t		translated;	/* set by imgact_sce before the image runs */
	uint8_t		registered;	/* REGISTER_PROCESS succeeded */
	uint8_t		selected;	/* translated or native-oracle exec chain */
	uint8_t		xp_pad[5];
	uint64_t	host_entry;	/* translator e_entry */
	uint64_t	host_ap;	/* &argc of the native frame */
	struct xi_start	start;		/* main thread; filled by sce_xi_setregs */
};
_Static_assert(sizeof(struct sce_xi_proc) == 144, "struct sce_xi_proc");

#ifdef _KERNEL
struct image_params;
struct ksiginfo;
struct proc;
struct sce_proc;
struct sysent;
struct thread;
struct vnode;

/* sce_thread.c: fixed per-owner loader completion storage. */
void sce_thread_xi_dynlib_begin(struct thread *, uint64_t, uint32_t);
void sce_xi_dynlib_range(struct thread *, uint64_t, uint64_t, uint32_t);
uint64_t sce_thread_xi_dynlib_seal(struct thread *);
int sce_thread_xi_dynlib_take(struct thread *, uint64_t, uint64_t,
    struct xi_dynlib_record *);

/* sce_xi.c */
int	sce_xi_exec_select(struct image_params *, struct vnode **);
int	sce_xi_exec_map(struct thread *, struct image_params *, struct sce_proc *,
	    struct vnode *);
void	sce_xi_setregs(struct thread *, uint32_t mxcsr, uint16_t fpucw);
bool	sce_xi_translated(struct proc *);	/* Sony sysvec only (p_emuldata) */
int	sce_xi_fetch_syscall_args(struct thread *, struct sysent *table, u_int size,
	    struct sysent *nosys);
void	sce_xi_set_syscall_retval(struct thread *, int error);
uint64_t sce_xi_guest_rip(struct thread *);	/* curthread; tf_rip if untranslated */
int	sce_xi_guest_va(struct thread *, uint64_t start, uint64_t end);
int	sce_xi_sysarch_fsbase(struct thread *, int op, void *parms);
int	sce_xi_refused(struct thread *, int error, uint32_t reason);
/* sce_xi_signal.c */
struct sysent *sce_xi_native_signal(struct thread *, u_int code);
int	sce_xi_raise_trap(struct thread *, void *args);
bool	sce_xi_sendsig_contain(void (*)(int), struct ksiginfo *, sigset_t *);
#endif
#endif
