// SPDX-License-Identifier: BSD-2-Clause
//! Hand mirror of kernel/sys/compat/sce/sce_xi.h. The C probe checks drift.
#![no_std]

// Mirrored from sce_xi.h; checked by the C contract probe.
pub const XI_GUEST_MINUSER: u64 = 0x10000;

pub const XI_VERSION: u32 = 5;
pub const XI_PF_ERROR_UNAVAILABLE: u64 = u64::MAX;
pub const XI_TAG_SHIFT: u32 = 32;
pub const XI_TAG_NATIVE: u32 = 0;
pub const XI_TAG_GUEST: u32 = 0x5849_0001;
pub const XI_TAG_CTL: u32 = 0x5849_0002;
pub const XI_CTL_REGISTER_PROCESS: u32 = 1;
pub const XI_CTL_REPORT: u32 = 2;
pub const XI_CTL_RAISE_TRAP: u32 = 3;
pub const XI_CTL_THR_PREPARE: u32 = 4;
pub const XI_CTL_HOST_SIGRETURN: u32 = 5;
pub const XI_CTL_SIG_DELIVER: u32 = 6;
pub const XI_CTL_QUERY_FETCH: u32 = 7; // RAX: XI_FETCH_* verdict; RDX: valid-PTE P (0/1).
/// Read-only owned ASYNC+FP publication and execution gate; zero arguments.
pub const XI_CTL_CHECKPOINT: u32 = 8;
pub const XI_CTL_LIFECYCLE_BEGIN: u32 = 9;
pub const XI_CTL_LIFECYCLE_QUIESCE: u32 = 10;
pub const XI_CTL_LIFECYCLE_ARM: u32 = 11;
pub const XI_CTL_LIFECYCLE_FINISH: u32 = 12;
pub const XI_CTL_LIFECYCLE_ABORT: u32 = 13;
pub const XI_CTL_CHILD_CREATE: u32 = 14;
pub const XI_CTL_CHILD_POLL: u32 = 15;
pub const XI_CTL_CHILD_MAP: u32 = 16;
pub const XI_CTL_DYNLIB_RECORD: u32 = 17;
pub const XI_CTL_COUNT: u32 = 18;
pub const XI_REPORT_CHILD_FAILURE: u32 = 58;
pub const XI_CHILD_FAULT_VERSION: u32 = 2;
/// Numeric REPORT58 payload. Knowledge bits and numeric codes are documented
/// with the kernel mirror and docs/research/s32-m3t4-child.md.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct XiChildFault {
    pub size: u32,
    pub version: u32,
    pub known: u64,
    pub not_applicable: u64,
    pub path: u64,
    pub path_host: u64,
    pub path_entry: u64,
    pub site_rip: u64,
    pub site_width: u64,
    pub origin: u64,
    pub cause: u64,
    pub class: u64,
    pub vector: u64,
    pub error_kind: u64,
    pub error: u64,
    pub error_mask: u64,
    pub instruction_rip: u64,
    pub instruction_len: u64,
    pub address: u64,
    pub precision: u64,
    pub space: u64,
    pub operand_base: u64,
    pub operand_size: u64,
    pub access: u64,
    pub transfer_access: u64,
    pub transfer_size: u64,
    pub transfer_unit: u64,
    pub projection: u64,
    pub projection_kind: u64,
    pub projection_error: u64,
    pub projection_mask: u64,
    pub projection_fetch: u64,
    pub raw: u64,
    pub raw_platform: u64,
    pub raw_known: u64,
    pub raw_trap: u64,
    pub raw_error: u64,
    pub raw_address: u64,
    pub raw_esr: u64,
    pub raw_signal: u64,
    pub raw_signal_code: u64,
    pub raw_signal_address: u64,
    pub registers: u64,
    pub ram: u64,
    pub rep: u64,
    pub rep_source: u64,
    pub rep_destination: u64,
    pub rep_remaining: u64,
    pub rep_address_bits: u64,
    pub rep_element_size: u64,
    pub rep_df: u64,
    pub rep_flags: u64,
    pub rep_op: u64,
    pub fs_base: u64,
    pub gs_base: u64,
    pub rsp: u64,
    pub syscall_count: u64,
    pub last_syscall: u64,
    pub entry_fs_base: u64,
    pub fs_change_index: u64,
    pub fs_change_syscall: u64,
    pub fs_change_value: u64,
    pub fs_change_arg0: u64,
    pub fs_change_arg1: u64,
    pub fs_change_rax: u64,
    pub fs_change_rflags: u64,
    pub set_parm_value: u64,
    pub last_rax: u64,
    pub last_rflags: u64,
}
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct XiChild {
    pub xch_size: u32,
    pub xch_version: u32,
    pub xch_flags: u64,
    pub xch_entry: u64,
    pub xch_arg: u64,
    pub xch_stack: u64,
    pub xch_stack_size: u64,
    pub xch_tls: u64,
    pub xch_registration: u64,
    pub xch_start_out: u64,
}
pub const XI_CHILD_MAP_TRAP: u64 = 0x100;
pub const XI_FETCH_ALLOW: u32 = 0;
pub const XI_FETCH_PROTECTION: u32 = 1;
pub const XI_FETCH_NOT_PRESENT: u32 = 2;
pub const XI_SIGRETURN_COMMITTED: u64 = 1;

pub const XI_REPORT_EXIT: u32 = 1;
pub const XI_REPORT_INIT: u32 = 2;
pub const XI_REPORT_PANIC: u32 = 3;
pub const XI_REPORT_LIFT: u32 = 4;
pub const XI_REPORT_CONFIG: u32 = 5;
pub const XI_REPORT_SELFTEST: u32 = 6;
pub const XI_REPORT_STATS: u32 = 7;
pub const XI_REPORT_JIT: u32 = 8;
pub const XI_REPORT_C1_PHASE: u32 = 9;
pub const XI_REPORT_C1_COMPILE: u32 = 10;
pub const XI_REPORT_C1_LOCK: u32 = 11;
pub const XI_REPORT_M3_RECOVERED: u32 = 12;
pub const XI_REPORT_M3_EXIT: u32 = 13;
pub const XI_M3_FAULT_TRAP: u32 = 1;
pub const XI_M3_FAULT_HOST: u32 = 3;
pub const XI_M3_FETCH_ABSENT: u32 = 5;
pub const XI_M3_FETCH_PROTECTION: u32 = 7;
pub const XI_REPORT_M3_RESUME: u32 = 14;
pub const XI_REPORT_M3_DELIVER: u32 = 15;
pub const XI_REPORT_M3_EXEC_SITE: u32 = 16;
// c=0: exported execution image; c=1: intact K completion mailbox.
pub const XI_REPORT_M3T2_BOUNDARY: u32 = 17;
pub const XI_REPORT_M3_PATH: u32 = 18;
pub const XI_REPORT_M3_PATH_SITE: u32 = 19;
pub const XI_REPORT_M3_POLICY: u32 = 20;
pub const XI_REPORT_M3_INTERRUPTION: u32 = 21;
// Interrupted path scalars precede REPORT21; boundary = chain, unit RIP, 0.
pub const XI_REPORT_M3_INTERRUPTED_SITE: u32 = 22;
pub const XI_REPORT_M3_INTERRUPTED_PATH: u32 = 23;
pub const XI_REPORT_M3_INTERRUPTED_BOUNDARY: u32 = 24;
pub const XI_REPORT_M3_COMPILED_UNIT: u32 = 25;
// Test-only lifecycle sites: kind=BASE+stage, a=generation, b=slot, c=detail.
pub const XI_REPORT_M3T3_BASE: u32 = 26;
pub const XI_REPORT_M3T3_LAST: u32 = 51;
// Private fatal diagnostics: original host PC, ESR, FAR; see sce_xi.h.
pub const XI_REPORT_A1_HOST_FAULT_BASE: u32 = 52;
pub const XI_REPORT_A1_HOST_FAULT_LAST: u32 = 57;
// Normal memory diagnostics; field semantics and precision: sce_xi.h.
// a=field, b=value, c=(lifetime_token << 32) | sequence. Both halves are
// nonzero u32s: token identifies a process image and is renewed in a copying
// fork child after repair, before dispatch; sequence starts at 1 per lifetime
// and never wraps (reports stop on exhaustion). Every field carries identity;
// CONFIG and timestamps do not define memory-report lifetimes.
pub const XI_REPORT_MEM: u32 = 59;
pub const XI_MEM_UNKNOWN: u64 = u64::MAX;
pub const XI_MEM_COMPILED_UNITS_LIVE: u64 = 1;
pub const XI_MEM_COMPILED_UNITS_TOTAL: u64 = 2;
pub const XI_MEM_CODE_BYTES_EMITTED: u64 = 3;
pub const XI_MEM_CODE_BYTES_RESERVED: u64 = 4;
pub const XI_MEM_CACHE_INTERPRETED_ENTRIES: u64 = 5;
pub const XI_MEM_CACHE_COMPILED_ENTRIES: u64 = 6;
pub const XI_MEM_CACHE_REGION_ENTRIES: u64 = 7;
pub const XI_MEM_INTERPRETED_IR_BYTES: u64 = 8;
pub const XI_MEM_CODEMAP_BYTES: u64 = 9;
pub const XI_MEM_BACKGROUND_QUEUE_LEN: u64 = 10;
pub const XI_MEM_BACKGROUND_IN_FLIGHT: u64 = 11;
pub const XI_MEM_VCPU_COUNT: u64 = 12;
pub const XI_MEM_VCPU_STATE_BYTES: u64 = 13;
pub const XI_MEM_VCPU_FAST_RESOLVE_BYTES: u64 = 14;
pub const XI_MEM_VCPU_SCRATCH_BYTES: u64 = 15;
pub const XI_MEM_VCPU_REFILL_BYTES: u64 = 16;
pub const XI_MEM_GUEST_RAM_RESERVED: u64 = 17;
pub const XI_MEM_GUEST_RAM_COMMITTED: u64 = 18;
pub const XI_MEM_MEMORY_TRACKING_BYTES: u64 = 19;
pub const XI_MEM_INVALIDATION_CALLS: u64 = 20;
pub const XI_MEM_INVALIDATION_BLOCKS_DROPPED: u64 = 21;
pub const XI_MEM_TIER_BG_SUBMITTED: u64 = 22;
pub const XI_MEM_TIER_BG_DUPLICATES_SKIPPED: u64 = 23;
pub const XI_MEM_TIER_BG_COMPLETED: u64 = 24;
pub const XI_MEM_TIER_BG_PUBLISHED: u64 = 25;
pub const XI_MEM_TIER_BG_REJECTED: u64 = 26;
pub const XI_MEM_TIER_BG_REJECTED_GENERATION: u64 = 27;
pub const XI_MEM_TIER_BG_REJECTED_COMPILE_FAILED: u64 = 28;
pub const XI_MEM_TIER_BG_SUPERSEDED: u64 = 29;
pub const XI_MEM_LOCAL_FULL_INVALIDATIONS: u64 = 30;
pub const XI_MEM_LOCAL_RANGE_INVALIDATIONS: u64 = 31;
pub const XI_MEM_LOCAL_RANGE_BYTES_INVALIDATED: u64 = 32;
pub const XI_MEM_LOCAL_FULL_DYNLIB_LOAD: u64 = 33;
pub const XI_MEM_LOCAL_FULL_DYNLIB_UNLOAD: u64 = 34;
pub const XI_MEM_LOCAL_FULL_DYNLIB_RELOCATE: u64 = 35;
pub const XI_MEM_LOCAL_FULL_BATCH: u64 = 36;
pub const XI_MEM_LOCAL_FULL_TRUNCATE: u64 = 37;
pub const XI_MEM_LOCAL_FULL_FTRUNCATE: u64 = 38;
pub const XI_MEM_LOCAL_FULL_OPEN_TRUNC: u64 = 39;
pub const XI_MEM_LOCAL_FULL_DMEM_RELEASE: u64 = 40;
pub const XI_MEM_LOCAL_FULL_SHARED_MAPPING: u64 = 41;
pub const XI_MEM_LOCAL_FULL_UNKNOWN_MAPPING: u64 = 42;
pub const XI_MEM_LOCAL_FULL_FIXED_SHARED: u64 = 43;
pub const XI_MEM_LOCAL_FULL_FIXED_UNKNOWN: u64 = 44;
pub const XI_MEM_LOCAL_FULL_BAD_ARGS_OR_PARTIAL: u64 = 45;
pub const XI_MEM_LOCAL_FULL_STACK_LIMIT: u64 = 46;
pub const XI_MEM_DYNLIB_RECORDS_USED: u64 = 47;
pub const XI_MEM_RELEASE_FAILED: u64 = 48;
pub const XI_MEM_RELEASE_CONCURRENT: u64 = 49;
pub const XI_MEM_RELEASE_HISTORY_INCOMPLETE: u64 = 50;
pub const XI_MEM_RELEASE_MISSING_RANGE: u64 = 51;
pub const XI_MEM_RELEASE_BLOCKING_INTERVAL: u64 = 52;
pub const XI_MEM_DYNLIB_ERROR_WITHOUT_RECORD: u64 = 53;
pub const XI_MEM_DYNLIB_RESTART: u64 = 54;
pub const XI_MEM_DYNLIB_OVERFLOW: u64 = 55;
pub const XI_MEM_DYNLIB_MISMATCH: u64 = 56;
pub const XI_MEM_DYNLIB_MISSING_RECORD: u64 = 57;
pub const XI_MEM_DYNLIB_CONCURRENT: u64 = 58;
pub const XI_MEM_DYNLIB_BACKING: u64 = 59;
pub const XI_MEM_SHARED_EXEC_EVER: u64 = 60;
pub const XI_MEM_AVOIDED_FULL_DYNLIB_LOAD: u64 = 61;
pub const XI_MEM_AVOIDED_FULL_DYNLIB_UNLOAD: u64 = 62;
pub const XI_MEM_AVOIDED_FULL_TRUNCATE: u64 = 63;
pub const XI_MEM_AVOIDED_FULL_FTRUNCATE: u64 = 64;
pub const XI_MEM_AVOIDED_FULL_OPEN_TRUNC: u64 = 65;
pub const XI_MEM_AVOIDED_FULL_SHARED_MAPPING: u64 = 66;
pub const XI_MEM_AVOIDED_FULL_UNKNOWN_MAPPING: u64 = 67;
pub const XI_MEM_AVOIDED_FULL_FIXED_SHARED: u64 = 68;
pub const XI_MEM_AVOIDED_FULL_FIXED_UNKNOWN: u64 = 69;
// Observer totals include foreground and background failures.
pub const XI_MEM_CODE_REGIONS: u64 = 70;
pub const XI_MEM_CODE_MAPPING_VIEWS: u64 = 71;
pub const XI_MEM_CODE_PROCESS_RESERVATION_BYTES: u64 = 72;
pub const XI_MEM_CODE_BYTES_COMMITTED: u64 = 73;
pub const XI_MEM_CODE_BYTES_USED: u64 = 74;
pub const XI_MEM_CODE_BYTES_FREE: u64 = 75;
pub const XI_MEM_CODE_LARGEST_FREE_EXTENT: u64 = 76;
pub const XI_MEM_CODE_ALLOCATION_FAILURES: u64 = 77;
pub const XI_MEM_CODE_ALLOCATION_METADATA_BYTES: u64 = 78;
pub const XI_MEM_TIER_BG_FAILED_DESCRIPTOR_LIMIT: u64 = 79;
pub const XI_MEM_TIER_BG_FAILED_CODE_SPACE: u64 = 80;
pub const XI_MEM_TIER_BG_FAILED_OTHER_BACKEND: u64 = 81;
pub const XI_MEM_TIER_BG_INTERPRETER_ONLY: u64 = 82;
pub const XI_MEM_TIER_BG_INTERPRETER_ONLY_SKIPPED: u64 = 83;
pub const XI_MEM_COMPILE_FAILED_DESCRIPTOR_LIMIT: u64 = 84;
pub const XI_MEM_COMPILE_FAILED_CODE_SPACE: u64 = 85;
pub const XI_MEM_COMPILE_FAILED_OTHER_BACKEND: u64 = 86;
pub const XI_MEM_COMPILE_FAILED_UNCLASSIFIED: u64 = 87;
pub const XI_MEM_CODE_PROVIDER_KIND: u64 = 88;
pub const XI_MEM_CODE_PROVIDER_FALLBACK: u64 = 89;
pub const XI_MEM_CODE_FIRST_FAILURE_OP: u64 = 90;
pub const XI_MEM_CODE_FIRST_FAILURE_ERRNO: u64 = 91;
pub const XI_MEM_CODE_LAST_FAILURE_OP: u64 = 92;
pub const XI_MEM_CODE_LAST_FAILURE_ERRNO: u64 = 93;
// Source mode: 0 Process, 1 Degraded. Errno: sign-extended i32, 0 absent.
pub const XI_MEM_SOURCE_BARRIER_MODE: u64 = 94;
pub const XI_MEM_SOURCE_BARRIER_FAILURES: u64 = 95;
pub const XI_MEM_SOURCE_BARRIER_LAST_ERRNO: u64 = 96;
pub const XI_MEM_SHARED_CHILD_RETIREMENTS: u64 = 97;
pub const XI_MEM_SHARED_CHILD_RETIRE_NOT_FOUND: u64 = 98;

pub const XI_DYNLIB_VERSION: u32 = 1;
pub const XI_DYNLIB_CAPACITY: usize = 64;
pub const XI_DYNLIB_SEALED: u32 = 1;
pub const XI_DYNLIB_FULL: u32 = 2;
pub const XI_DYNLIB_FRESH: u32 = 1;
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct XiDynlibRange {
    pub start: u64,
    pub end: u64,
    pub flags: u32,
    pub reserved: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct XiDynlibRecord {
    pub size: u32,
    pub version: u32,
    pub generation: u64,
    pub sequence: u64,
    pub syscall: u32,
    pub flags: u32,
    pub count: u32,
    pub reserved: u32,
    pub ranges: [XiDynlibRange; XI_DYNLIB_CAPACITY],
}
impl Default for XiDynlibRecord {
    fn default() -> Self {
        Self {
            size: 0,
            version: 0,
            generation: 0,
            sequence: 0,
            syscall: 0,
            flags: 0,
            count: 0,
            reserved: 0,
            ranges: [XiDynlibRange::default(); XI_DYNLIB_CAPACITY],
        }
    }
}
const _: () = assert!(core::mem::size_of::<XiDynlibRecord>() == 1576);

pub const XI_REPORT_TIME: u32 = 60;
pub const XI_TIME_INTERPRETER_NS: u64 = 1;
pub const XI_TIME_COMPILED_NS: u64 = 2;
pub const XI_TIME_FOREGROUND_COMPILE_NS: u64 = 3;
pub const XI_TIME_BACKGROUND_COMPILE_NS: u64 = 4;
pub const XI_TIME_HELPERS_CALLS: u64 = 5;
pub const XI_TIME_HELPERS_SAMPLES: u64 = 6;
pub const XI_TIME_HELPERS_SAMPLE_NS: u64 = 7;
pub const XI_TIME_FETCH_TRANSLATE_CALLS: u64 = 8;
pub const XI_TIME_FETCH_TRANSLATE_SAMPLES: u64 = 9;
pub const XI_TIME_FETCH_TRANSLATE_SAMPLE_NS: u64 = 10;
pub const XI_TIME_EXIT_SYSCALL_COUNT: u64 = 11;
pub const XI_TIME_EXIT_SYSCALL_OUTSIDE_NS: u64 = 12;
pub const XI_TIME_EXIT_FAULT_COUNT: u64 = 13;
pub const XI_TIME_EXIT_FAULT_OUTSIDE_NS: u64 = 14;
pub const XI_TIME_EXIT_INTERRUPTED_COUNT: u64 = 15;
pub const XI_TIME_EXIT_INTERRUPTED_OUTSIDE_NS: u64 = 16;
pub const XI_TIME_EXIT_PORT_IO_COUNT: u64 = 17;
pub const XI_TIME_EXIT_PORT_IO_OUTSIDE_NS: u64 = 18;
pub const XI_TIME_EXIT_MMIO_COUNT: u64 = 19;
pub const XI_TIME_EXIT_MMIO_OUTSIDE_NS: u64 = 20;
pub const XI_TIME_EXIT_HLT_COUNT: u64 = 21;
pub const XI_TIME_EXIT_HLT_OUTSIDE_NS: u64 = 22;
pub const XI_TIME_EXIT_BUDGET_COUNT: u64 = 23;
pub const XI_TIME_EXIT_BUDGET_OUTSIDE_NS: u64 = 24;
pub const XI_TIME_EXIT_OTHER_COUNT: u64 = 25;
pub const XI_TIME_EXIT_OTHER_OUTSIDE_NS: u64 = 26;
pub const XI_TIME_BLOCK_LOOKUPS: u64 = 27;
pub const XI_TIME_BLOCK_MISSES: u64 = 28;
pub const XI_TIME_INDIRECT_BRANCH_RESOLVES: u64 = 29;
pub const XI_TIME_CHAIN_HITS: u64 = 30;
pub const XI_TIME_TIER_UP_LATENCY_NS: u64 = 31;
pub const XI_TIME_TIER_UP_LATENCY_COUNT: u64 = 32;
pub const XI_TIME_FETCH_HITS_CALLS: u64 = 33;
pub const XI_TIME_FETCH_HITS_SAMPLES: u64 = 34;
pub const XI_TIME_FETCH_HITS_SAMPLE_NS: u64 = 35;
pub const XI_TIME_FETCH_MISSES: u64 = 36;
pub const XI_TIME_FETCH_APPROVAL_NS: u64 = 37;
pub const XI_TIME_FETCH_LIFT_NS: u64 = 38;
pub const XI_TIME_FETCH_MISS_APPROVAL_NS: u64 = 39;
pub const XI_TIME_FETCH_MISS_LIFT_NS: u64 = 40;
pub const XI_TIME_FETCH_MISS_OTHER_NS: u64 = 41;
pub const XI_C1_REPORT_VERSION: u32 = 1;
pub const XI_C1_UNMEASURED: u64 = u64::MAX;
pub const XI_EXIT_HLT: u32 = 1;
pub const XI_EXIT_UNMAPPED: u32 = 2;
pub const XI_EXIT_UNKNOWN_INSN: u32 = 3;
pub const XI_EXIT_EXCEPTION: u32 = 4;
pub const XI_EXIT_PORTIO: u32 = 5;
pub const XI_EXIT_INT80: u32 = 6;
pub const XI_EXIT_OTHER: u32 = 7;
pub const XI_EXIT_TRAP_RETURNED: u32 = 8;
pub const XI_INIT_REGISTER: u32 = 1;
pub const XI_INIT_START: u32 = 2;
pub const XI_INIT_MAP: u32 = 3;
pub const XI_INIT_BAND: u32 = 4;
pub const XI_INIT_SPAN: u32 = 5;
pub const XI_CFG_FP_PUBLISH: u32 = 0x1;
pub const XI_CFG_PRECISE_SPLIT_STORES: u32 = 0x2;
pub const XI_TRAP_EXC: u32 = 1;
pub const XI_TRAP_INTN: u32 = 2;
pub const XI_TRAP_PRIV: u32 = 3;
pub const XI_TRAP_NONCANON: u32 = 4;
pub const XI_TRAP_PGFLT: u32 = 5;
pub const XI_ACC_READ: u32 = 1;
pub const XI_ACC_WRITE: u32 = 2;
pub const XI_ACC_EXEC: u32 = 4;
pub const XI_REFUSE_UNREGISTERED: u32 = 1;
pub const XI_REFUSE_INDIRECT: u32 = 2;
pub const XI_REFUSE_ESCAPE: u32 = 3;
pub const XI_REFUSE_NARG: u32 = 4;
pub const XI_REFUSE_CTL: u32 = 5;
pub const XI_REFUSE_TAG: u32 = 6;
pub const XI_REFUSE_GUEST_VA: u32 = 7;
pub const XI_REFUSE_NATIVE_VA: u32 = 8;
pub const XI_REFUSE_NATIVE_FD: u32 = 9;
pub const XI_REFUSE_NATIVE_SIG: u32 = 10;
pub const XI_REFUSE_NATIVE_PROC: u32 = 11;
pub const XI_REFUSE_BAND_FULL: u32 = 12;
pub const XI_REFUSE_NO_CTX: u32 = 13;
pub const XI_REFUSE_ACCESSIBLE: u32 = 14;
pub const XI_AMD64_HOLE_LO: u64 = 0x7000_0000;
pub const XI_AMD64_IMAGE_HI: u64 = 0x7e00_0000;
pub const XI_AMD64_STACK_TOP: u64 = 0x7f80_0000;
pub const XI_AMD64_STACK_SIZE: u64 = 0x0080_0000;
pub const XI_AMD64_HOLE_HI: u64 = 0x8000_0000;
pub const XI_AMD64_FRAME_OFF: u64 = 256;
pub const XI_AMD64_BAND_LO: u64 = 0x7e00_0000_0000;
pub const XI_AMD64_BAND_HI: u64 = 0x7f00_0000_0000;
#[cfg(all(target_arch = "aarch64", target_os = "freebsd"))]
pub const XI_HOST_HOLE_LO: u64 = 0x800000000000;
#[cfg(not(all(target_arch = "aarch64", target_os = "freebsd")))]
pub const XI_HOST_HOLE_LO: u64 = XI_AMD64_HOLE_LO;
#[cfg(all(target_arch = "aarch64", target_os = "freebsd"))]
pub const XI_HOST_IMAGE_HI: u64 = 0x80000e000000;
#[cfg(not(all(target_arch = "aarch64", target_os = "freebsd")))]
pub const XI_HOST_IMAGE_HI: u64 = XI_AMD64_IMAGE_HI;
#[cfg(all(target_arch = "aarch64", target_os = "freebsd"))]
pub const XI_HOST_STACK_TOP: u64 = 0x80000f800000;
#[cfg(not(all(target_arch = "aarch64", target_os = "freebsd")))]
pub const XI_HOST_STACK_TOP: u64 = XI_AMD64_STACK_TOP;
#[cfg(all(target_arch = "aarch64", target_os = "freebsd"))]
pub const XI_HOST_MAIN_STACK_SIZE: u64 = 0x00800000;
#[cfg(not(all(target_arch = "aarch64", target_os = "freebsd")))]
pub const XI_HOST_MAIN_STACK_SIZE: u64 = XI_AMD64_STACK_SIZE;
#[cfg(all(target_arch = "aarch64", target_os = "freebsd"))]
pub const XI_HOST_HOLE_HI: u64 = 0x800010000000;
#[cfg(not(all(target_arch = "aarch64", target_os = "freebsd")))]
pub const XI_HOST_HOLE_HI: u64 = XI_AMD64_HOLE_HI;
#[cfg(all(target_arch = "aarch64", target_os = "freebsd"))]
pub const XI_HOST_FRAME_OFF: u64 = 256;
#[cfg(not(all(target_arch = "aarch64", target_os = "freebsd")))]
pub const XI_HOST_FRAME_OFF: u64 = XI_AMD64_FRAME_OFF;
#[cfg(all(target_arch = "aarch64", target_os = "freebsd"))]
pub const XI_HOST_BAND_LO: u64 = 0x810000000000;
#[cfg(not(all(target_arch = "aarch64", target_os = "freebsd")))]
pub const XI_HOST_BAND_LO: u64 = XI_AMD64_BAND_LO;
#[cfg(all(target_arch = "aarch64", target_os = "freebsd"))]
pub const XI_HOST_BAND_HI: u64 = 0x820000000000;
#[cfg(not(all(target_arch = "aarch64", target_os = "freebsd")))]
pub const XI_HOST_BAND_HI: u64 = XI_AMD64_BAND_HI;

pub const XI_START_RET_IRET: u32 = 0x1;
pub const XI_START_SELFTEST: u32 = 0x2;
pub const XI_START_PUBLISH_FP: u32 = 0x4;
pub const XI_START_C1: u32 = 0x8;
pub const XI_START_C1_SPEED: u32 = 0x10;
pub const XI_START_C1_TIER: u32 = 0x20;
pub const XI_START_C1_REGION: u32 = 0x40;
pub const XI_START_C1_COUNT: u32 = 0x80;
pub const XI_START_C1_OBSERVER: u32 = 0x100;
pub const XI_START_C1_DIAGNOSTIC: u32 = 0x200;
pub const XI_START_C1_MASK: u32 = 0x3f8;
pub const XI_START_M3_WITNESS: u32 = 0x400;
pub const XI_START_M3_INTERPRETER: u32 = 0x800;
pub const XI_START_M3_REGION: u32 = 0x1000;
pub const XI_START_M3_COMPILE_HOLD: u32 = 0x2000;
pub const XI_START_M3_PREATTACHED: u32 = 0x4000;
pub const XI_START_M3_BACKGROUND: u32 = 0x8000;
pub const XI_START_M3_MASK: u32 = 0xfc00;
pub const XI_START_SERVICE_WORD: u32 = 0x10000;
// Production interpreter-first blocks; exclusive with C1/M3 and SELFTEST.
pub const XI_START_TIER_BG: u32 = 0x20000;
pub const XI_START_TIME_ACCOUNTING: u32 = 0x400000;
pub const XI_START_TIER_LOG2_SHIFT: u32 = 18;
pub const XI_START_TIER_LOG2_MASK: u32 = 0x3c0000;
pub const XI_SERVICE_WORD_OFFSET: usize = 52;
pub const XI_START_KNOB_MASK: u32 = XI_START_SELFTEST
    | XI_START_PUBLISH_FP
    | XI_START_C1_MASK
    | XI_START_M3_MASK
    | XI_START_TIER_BG
    | XI_START_TIER_LOG2_MASK
    | XI_START_TIME_ACCOUNTING;

pub fn start_flags_valid(flags: u32) -> bool {
    if flags & !XI_START_KNOB_MASK != 0 {
        return false;
    }
    if flags & XI_START_TIER_LOG2_MASK != 0 && flags & XI_START_TIER_BG == 0 {
        return false;
    }
    if flags & XI_START_TIER_BG != 0 {
        return flags & (XI_START_C1_MASK | XI_START_M3_MASK | XI_START_SELFTEST) == 0;
    }
    if flags & XI_START_M3_MASK != 0 {
        return flags & (XI_START_M3_INTERPRETER | XI_START_M3_REGION)
            != (XI_START_M3_INTERPRETER | XI_START_M3_REGION)
            && flags & XI_START_M3_WITNESS != 0
            && flags & (XI_START_C1_MASK | XI_START_SELFTEST) == 0;
    }
    if flags & XI_START_C1 == 0 {
        return flags & XI_START_C1_MASK == 0;
    }
    if flags & XI_START_SELFTEST != 0
        || (flags & XI_START_C1_TIER != 0 && flags & XI_START_C1_SPEED == 0)
        || (flags & XI_START_C1_REGION != 0 && flags & XI_START_C1_TIER == 0)
    {
        return false;
    }
    flags & XI_START_C1_DIAGNOSTIC != 0
        || (flags & (XI_START_C1_COUNT | XI_START_C1_OBSERVER) == 0
            && flags & XI_START_PUBLISH_FP != 0)
}

#[cfg(test)]
mod c1_tests {
    use super::*;
    #[test]
    fn timing_flag_is_independent_of_execution_profile() {
        for flags in [
            0,
            XI_START_SELFTEST,
            XI_START_TIER_BG,
            XI_START_C1 | XI_START_C1_DIAGNOSTIC,
            XI_START_M3_WITNESS | XI_START_M3_REGION,
        ] {
            assert!(start_flags_valid(flags | XI_START_TIME_ACCOUNTING));
        }
        assert!(!start_flags_valid(0x800000));
    }

    #[test]
    fn production_tiering() {
        for k in 0..16 {
            let field = k << XI_START_TIER_LOG2_SHIFT;
            let flags = XI_START_TIER_BG | field;
            assert!(start_flags_valid(flags));
            assert!(start_flags_valid(flags | XI_START_PUBLISH_FP));
            assert_eq!(start_flags_valid(field), k == 0);
            for bit in 0..32 {
                let extra = 1 << bit;
                if extra
                    & (XI_START_C1_MASK
                        | XI_START_M3_MASK
                        | XI_START_SELFTEST
                        | XI_START_RET_IRET
                        | XI_START_SERVICE_WORD
                        | !XI_START_KNOB_MASK)
                    != 0
                {
                    assert!(!start_flags_valid(flags | extra));
                }
            }
        }
    }

    #[test]
    fn allow_list_and_combinations() {
        for flags in [
            0,
            XI_START_SELFTEST,
            XI_START_M3_WITNESS | XI_START_M3_COMPILE_HOLD,
            XI_START_M3_WITNESS | XI_START_M3_COMPILE_HOLD | XI_START_M3_INTERPRETER,
            XI_START_M3_WITNESS | XI_START_M3_COMPILE_HOLD | XI_START_M3_REGION,
            XI_START_PUBLISH_FP,
            XI_START_C1 | XI_START_PUBLISH_FP,
            XI_START_C1 | XI_START_C1_DIAGNOSTIC | XI_START_C1_COUNT | XI_START_C1_OBSERVER,
            XI_START_C1
                | XI_START_PUBLISH_FP
                | XI_START_C1_SPEED
                | XI_START_C1_TIER
                | XI_START_C1_REGION,
        ] {
            assert!(start_flags_valid(flags));
        }
        for flags in [
            8,
            16,
            XI_START_M3_INTERPRETER,
            XI_START_M3_COMPILE_HOLD,
            XI_START_M3_WITNESS | XI_START_M3_COMPILE_HOLD | XI_START_C1,
            0x1000,
            0xffff_ffff,
            8 | 4 | 32,
            8 | 4 | 64,
            8 | 4 | 128,
            8 | 4 | 256,
            8 | 4 | 2,
        ] {
            assert!(!start_flags_valid(flags));
        }
    }
}
pub const XI_CTX_ALIGN: u32 = 64;
pub const XI_GPR_RCX: u32 = 1;
pub const XI_GPR_R11: u32 = 11;
pub const XI_CTX_FP: u32 = 0x1;
pub const XI_RET_FSBASE: u32 = 0x1;
pub const XI_RET_THR_EXIT: u32 = 0x2;
pub const XI_RET_CONTEXT: u32 = 0x4;
pub const XI_RET_RESTART: u32 = 0x8;
pub const XI_STATE_SYSCALL: u32 = 1;
pub const XI_STATE_TRAP: u32 = 2;
pub const XI_STATE_ASYNC: u32 = 3;
pub const XI_GUEST_MC_FLAGS_MASK: u32 = 0x3;
pub const XI_GUEST_XSTATE_MASK: u32 = 0x7;
pub const XI_HOST_FAULT: u32 = 1;
pub const XI_HOST_ASYNC: u32 = 2;
pub const XI_HOST_STACK_SIZE: u32 = 65536;
pub const XI_HOST_SLOT_SIZE: u32 = 64;
pub const XI_HOST_SLOT_ALIGN: u32 = 64;
pub const XI_ADMISSION_LIMIT: u32 = 32;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct XiStart {
    pub xs_size: u32,
    pub xs_version: u32,
    pub xs_rip: u64,
    pub xs_rsp: u64,
    pub xs_rdi: u64,
    pub xs_rflags: u64,
    pub xs_mxcsr: u32,
    pub xs_fpucw: u16,
    pub xs_pad0: u16,
    pub xs_w_lo: u64,
    pub xs_w_hi: u64,
    pub xs_hole_lo: u64,
    pub xs_hole_hi: u64,
    pub xs_band_lo: u64,
    pub xs_band_hi: u64,
    pub xs_fsbase: u64,
    pub xs_flags: u32,
    pub xs_tid: u32,
    pub xs_anon_base: u64,
}

impl XiStart {
    /// Exact start header shared by main registration and child adoption.
    pub fn header_valid(&self) -> bool {
        self.xs_size as usize == core::mem::size_of::<Self>()
            && self.xs_version == XI_VERSION
            && self.xs_flags & (XI_START_PUBLISH_FP | XI_START_RET_IRET)
                == (XI_START_PUBLISH_FP | XI_START_RET_IRET)
    }
}

#[cfg(test)]
mod version_tests {
    use super::*;

    #[test]
    fn start_header_requires_exact_v5_size_version_and_existing_flags() {
        let start = XiStart {
            xs_size: 120,
            xs_version: XI_VERSION,
            xs_flags: XI_START_PUBLISH_FP | XI_START_RET_IRET,
            ..XiStart::default()
        };
        assert_eq!(XI_VERSION, 5);
        assert!(start.header_valid());
        for version in [0, 1, 2, 3, 4, 6, u32::MAX] {
            assert!(!XiStart {
                xs_version: version,
                ..start
            }
            .header_valid());
        }
        for size in [0, 119, 121, u32::MAX] {
            assert!(!XiStart {
                xs_size: size,
                ..start
            }
            .header_valid());
        }
        for flags in [0, XI_START_PUBLISH_FP, XI_START_RET_IRET] {
            assert!(!XiStart {
                xs_flags: flags,
                ..start
            }
            .header_valid());
        }
        // Preserve the old gate: profile validation remains a separate check.
        assert!(XiStart {
            xs_flags: start.xs_flags | XI_START_M3_WITNESS,
            ..start
        }
        .header_valid());
    }
}

#[repr(C, align(64))]
#[derive(Clone, Copy, Debug)]
pub struct XiCtx {
    pub xc_size: u32,
    pub xc_flags: u32,
    pub xc_gpr: [u64; 16],
    pub xc_rip: u64,
    pub xc_rflags: u64,
    pub xc_fsbase: u64,
    pub xc_gsbase: u64,
    pub xc_ret: u32,
    pub xc_pad0: u32,
    pub xc_aux: [u64; 2],
    /// Canonical REX.W FXSAVE image, including FOP and 64-bit FIP/FDP.
    /// This format has no FCS/FDS slots; import preserves local engine selectors.
    pub xc_fx: [u8; 512],
    pub xc_ymmh: [u8; 256],
    pub xc_fault_addr: u64,
    pub xc_err: u64,
    pub xc_trapno: u32,
    pub xc_mc_flags: u32,
    pub xc_cs: u16,
    pub xc_ss: u16,
    pub xc_ds: u16,
    pub xc_es: u16,
    pub xc_fs: u16,
    pub xc_gs: u16,
    pub xc_state_kind: u32,
    /// Guest image provenance, not suspend identity, a host token or expected-next sequence.
    pub xc_event_seq: u64,
    pub xc_xstate_bv: u64,
    pub xc_reserved: u64,
}

/// Copied registration descriptor. Integer addresses are validated before use.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct XiRegistration {
    pub xr_size: u32,
    pub xr_version: u32,
    pub xr_ctx: u64,
    pub xr_upcall: u64,
    pub xr_trampoline: u64,
    pub xr_host_stack_lo: u64,
    pub xr_host_stack_size: u64,
    pub xr_slot: u64,
    pub xr_slot_size: u64,
    pub xr_reserved: [u64; 8],
}

/// Read-only host callback envelope; native ucontext is deliberately opaque.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct XiHostEvent {
    pub xh_size: u32,
    pub xh_version: u32,
    pub xh_reason: u32,
    pub xh_signo: u32,
    pub xh_code: i32,
    pub xh_flags: u32,
    pub xh_token: u64,
    pub xh_sequence: u64,
    pub xh_tid: u64,
    pub xh_host_context: u64,
    pub xh_addr: u64,
}

const _: () = assert!(core::mem::size_of::<XiStart>() == 120);
const _: () = assert!(core::mem::size_of::<XiCtx>() == 1024);
const _: () = assert!(core::mem::align_of::<XiCtx>() == XI_CTX_ALIGN as usize);

const _: () = assert!(core::mem::size_of::<XiRegistration>() == 128);
const _: () = assert!(core::mem::size_of::<XiHostEvent>() == 64);
const _: () = assert!(core::mem::align_of::<XiStart>() == 8);
const _: () = assert!(core::mem::align_of::<XiRegistration>() == 8);
const _: () = assert!(core::mem::align_of::<XiHostEvent>() == 8);

// Fixed lifecycle wire values; no Rust enums cross XI. Execution is deferred.
pub const XI_LIFECYCLE_SIZE: u32 = 256;
pub const XI_LIFECYCLE_ALIGN: u32 = 8;
pub const XI_LIFECYCLE_KIND_FORK: u32 = 1;
pub const XI_LIFECYCLE_KIND_RFORK: u32 = 2;
pub const XI_LIFECYCLE_KIND_EXEC: u32 = 3;
pub const XI_LIFECYCLE_QUIESCE_QUERY: u32 = 0;
pub const XI_LIFECYCLE_QUIESCE_ACK: u32 = 1;
pub const XI_LIFECYCLE_QUIESCE_WAIT: u32 = 2;
pub const XI_LIFECYCLE_QUIESCE_REBOUND: u32 = 3;
pub const XI_LIFECYCLE_FINISH_COMMIT: u32 = 0;
pub const XI_LIFECYCLE_FINISH_ROLLBACK: u32 = 1;
pub const XI_LIFECYCLE_ABORT_REQUEST: u32 = 0;
pub const XI_LIFECYCLE_PHASE_IDLE: u32 = 0;
pub const XI_LIFECYCLE_PHASE_PREPARING: u32 = 1;
pub const XI_LIFECYCLE_PHASE_QUIESCING: u32 = 2;
pub const XI_LIFECYCLE_PHASE_FROZEN: u32 = 3;
pub const XI_LIFECYCLE_PHASE_ARMED: u32 = 4;
pub const XI_LIFECYCLE_PHASE_COPYING: u32 = 5;
pub const XI_LIFECYCLE_PHASE_REBUILDING: u32 = 6;
pub const XI_LIFECYCLE_PHASE_RELEASED: u32 = 7;
pub const XI_LIFECYCLE_PHASE_ABORTING: u32 = 8;
pub const XI_LIFECYCLE_PHASE_EXECUTING: u32 = 9;
pub const XI_LIFECYCLE_PHASE_CHILD_BOOTSTRAP: u32 = 10;
pub const XI_LIFECYCLE_OUTCOME_NONE: u32 = 0;
pub const XI_LIFECYCLE_OUTCOME_SIGNAL_RETRY: u32 = 1;
pub const XI_LIFECYCLE_OUTCOME_PARENT: u32 = 2;
pub const XI_LIFECYCLE_OUTCOME_CHILD: u32 = 3;
pub const XI_LIFECYCLE_OUTCOME_NATIVE_FAILED: u32 = 4;
pub const XI_LIFECYCLE_OUTCOME_ABORTED: u32 = 5;
pub const XI_LIFECYCLE_OUTCOME_EXEC_REPLACED: u32 = 6;
pub const XI_LIFECYCLE_OUTCOME_RUNTIME_FAILED: u32 = 7;
pub const XI_LIFECYCLE_OUTCOME_GUEST_FAILED: u32 = 8;
pub const XI_LIFECYCLE_PARTICIPANT_NONE: u32 = 0;
pub const XI_LIFECYCLE_PARTICIPANT_RUNNING: u32 = 1;
pub const XI_LIFECYCLE_PARTICIPANT_SAVED: u32 = 2;
pub const XI_LIFECYCLE_PARTICIPANT_ACTIVE_CALL: u32 = 3;
pub const XI_LIFECYCLE_PARTICIPANT_HELD: u32 = 4;
pub const XI_LIFECYCLE_PARTICIPANT_DETACHED: u32 = 5;
pub const XI_LIFECYCLE_PARTICIPANT_REBOUND: u32 = 6;
pub const XI_LIFECYCLE_F_SAVED: u64 = 1;
pub const XI_LIFECYCLE_F_ENGINE_INDEPENDENT: u64 = 2;
pub const XI_LIFECYCLE_F_TOKENS_DRAINED: u64 = 4;
pub const XI_LIFECYCLE_F_ENGINE_DISPOSED: u64 = 8;
pub const XI_LIFECYCLE_F_REBUILT: u64 = 16;
pub const XI_LIFECYCLE_F_EXEC_TERMINAL: u64 = 32;
pub const XI_LIFECYCLE_F_MASK: u64 = 63;
pub const XI_LIFECYCLE_ABORT_REASON_RESOURCE: u32 = 1;
pub const XI_LIFECYCLE_ABORT_REASON_INTERRUPTED: u32 = 2;
pub const XI_LIFECYCLE_ABORT_REASON_PROTOCOL: u32 = 3;
pub const XI_LIFECYCLE_PROTOCOL: u32 = 0x52310001;
pub const XI_LIFECYCLE_COMPLETION: u32 = 0x52310002;
pub const XI_LIFECYCLE_CHILD_REBUILD: u32 = 0x52310003;
pub const XI_LIFECYCLE_PARENT_REBUILD: u32 = 0x52310004;
pub const XI_LIFECYCLE_SHUTDOWN: u32 = 0x52310006;
pub const XI_LIFECYCLE_SHARED_VM: u32 = 0x52310005;

/// Synchronous lifecycle descriptor. Kernel owns returned identities and results.
/// Reserved/unused input is zero; integer addresses require validation before use.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct XiLifecycle {
    pub xl_size: u32,
    pub xl_version: u32,
    pub xl_kind: u32,
    pub xl_command: u32,
    pub xl_image_epoch: u64,
    pub xl_lifecycle_epoch: u64,
    pub xl_coordinator_tid: u64,
    pub xl_coordinator_generation: u64,
    pub xl_participant_tid: u64,
    pub xl_participant_generation: u64,
    pub xl_guest_number: u64,
    pub xl_guest_args: [u64; 6],
    pub xl_phase: u32,
    pub xl_outcome: u32,
    pub xl_status: u32,
    pub xl_participant_state: u32,
    pub xl_participant_count: u64,
    pub xl_quiescent_count: u64,
    pub xl_flags: u64,
    pub xl_continuation_id: u64,
    pub xl_registration_ptr: u64,
    pub xl_child_pid: u64,
    pub xl_origin_image_epoch: u64,
    pub xl_native_error: i32,
    pub xl_reserved0: u32,
    pub xl_reserved: [u64; 7],
}

const _: () = assert!(core::mem::size_of::<XiLifecycle>() == XI_LIFECYCLE_SIZE as usize);
const _: () = assert!(core::mem::align_of::<XiLifecycle>() == XI_LIFECYCLE_ALIGN as usize);
