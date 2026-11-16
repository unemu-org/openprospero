// SPDX-License-Identifier: BSD-2-Clause
use std::{env, fmt::Write, fs, path::PathBuf, process::Command};
use xi_abi::*;

#[test]
fn kernel_header_matches_rust() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let llvm = env::var_os("LLVM_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let host = match env::consts::OS {
                "macos" => "macos",
                "linux" => "linux",
                other => panic!("set LLVM_BIN on {other}"),
            };
            let arch = match env::consts::ARCH {
                "aarch64" => "arm64",
                "x86_64" => "x64",
                other => panic!("set LLVM_BIN on {other}"),
            };
            PathBuf::from(env::var_os("HOME").expect("HOME"))
                .join(format!(".cache/ps4-abi-llvm/22.1.8/{host}-{arch}/bin"))
        });
    let mut source = String::from("#include <stddef.h>\n#include <compat/sce/sce_xi.h>\n");
    macro_rules! layout {
        ($c:ident, $rust:ty, $($field:ident),+ $(,)?) => {
            writeln!(source, "_Static_assert(sizeof(struct {}) == {}, \"size\");",
                stringify!($c), size_of::<$rust>()).unwrap();
            $(writeln!(source, "_Static_assert(offsetof(struct {}, {}) == {}, \"{}\");",
                stringify!($c), stringify!($field), core::mem::offset_of!($rust, $field),
                stringify!($field)).unwrap();)+
        };
    }
    layout!(xi_dynlib_range, XiDynlibRange, start, end, flags, reserved);
    layout!(
        xi_dynlib_record,
        XiDynlibRecord,
        size,
        version,
        generation,
        sequence,
        syscall,
        flags,
        count,
        reserved,
        ranges
    );
    layout!(
        xi_child_fault,
        XiChildFault,
        size,
        version,
        known,
        not_applicable,
        path,
        path_host,
        path_entry,
        site_rip,
        site_width,
        origin,
        cause,
        class,
        vector,
        error_kind,
        error,
        error_mask,
        instruction_rip,
        instruction_len,
        address,
        precision,
        space,
        operand_base,
        operand_size,
        access,
        transfer_access,
        transfer_size,
        transfer_unit,
        projection,
        projection_kind,
        projection_error,
        projection_mask,
        projection_fetch,
        raw,
        raw_platform,
        raw_known,
        raw_trap,
        raw_error,
        raw_address,
        raw_esr,
        raw_signal,
        raw_signal_code,
        raw_signal_address,
        registers,
        ram,
        rep,
        rep_source,
        rep_destination,
        rep_remaining,
        rep_address_bits,
        rep_element_size,
        rep_df,
        rep_flags,
        rep_op,
        fs_base,
        gs_base,
        rsp,
        syscall_count,
        last_syscall,
        entry_fs_base,
        fs_change_index,
        fs_change_syscall,
        fs_change_value,
        fs_change_arg0,
        fs_change_arg1,
        fs_change_rax,
        fs_change_rflags,
        set_parm_value,
        last_rax,
        last_rflags
    );
    layout!(
        xi_child,
        XiChild,
        xch_size,
        xch_version,
        xch_flags,
        xch_entry,
        xch_arg,
        xch_stack,
        xch_stack_size,
        xch_tls,
        xch_registration,
        xch_start_out
    );
    layout!(
        xi_start,
        XiStart,
        xs_size,
        xs_version,
        xs_rip,
        xs_rsp,
        xs_rdi,
        xs_rflags,
        xs_mxcsr,
        xs_fpucw,
        xs_pad0,
        xs_w_lo,
        xs_w_hi,
        xs_hole_lo,
        xs_hole_hi,
        xs_band_lo,
        xs_band_hi,
        xs_fsbase,
        xs_flags,
        xs_tid,
        xs_anon_base
    );
    layout!(
        xi_ctx,
        XiCtx,
        xc_size,
        xc_flags,
        xc_gpr,
        xc_rip,
        xc_rflags,
        xc_fsbase,
        xc_gsbase,
        xc_ret,
        xc_pad0,
        xc_aux,
        xc_fx,
        xc_ymmh,
        xc_fault_addr,
        xc_err,
        xc_trapno,
        xc_mc_flags,
        xc_cs,
        xc_ss,
        xc_ds,
        xc_es,
        xc_fs,
        xc_gs,
        xc_state_kind,
        xc_event_seq,
        xc_xstate_bv,
        xc_reserved
    );
    layout!(
        xi_registration,
        XiRegistration,
        xr_size,
        xr_version,
        xr_ctx,
        xr_upcall,
        xr_trampoline,
        xr_host_stack_lo,
        xr_host_stack_size,
        xr_slot,
        xr_slot_size,
        xr_reserved
    );
    layout!(
        xi_host_event,
        XiHostEvent,
        xh_size,
        xh_version,
        xh_reason,
        xh_signo,
        xh_code,
        xh_flags,
        xh_token,
        xh_sequence,
        xh_tid,
        xh_host_context,
        xh_addr
    );
    writeln!(
        source,
        "_Static_assert(_Alignof(struct xi_start) == {}, \"start alignment\");",
        align_of::<XiStart>()
    )
    .unwrap();
    // C natural alignment and Rust allocation alignment differ intentionally.
    source.push_str("_Static_assert(_Alignof(struct xi_ctx) == 8, \"ctx C alignment\");\n");
    assert_eq!(align_of::<XiCtx>(), XI_CTX_ALIGN as usize);
    source.push_str("_Static_assert(sizeof(struct sce_xi_proc) == 144, \"proc size\");\n");
    macro_rules! constants {
        ($($name:ident),+ $(,)?) => { $(
            writeln!(source, "_Static_assert({} == {}ULL, \"{}\");",
                stringify!($name), $name, stringify!($name)).unwrap();
        )+ };
    }
    constants!(
        XI_GUEST_MINUSER,
        XI_VERSION,
        XI_PF_ERROR_UNAVAILABLE,
        XI_TAG_SHIFT,
        XI_TAG_NATIVE,
        XI_TAG_GUEST,
        XI_TAG_CTL,
        XI_CTL_REGISTER_PROCESS,
        XI_CTL_REPORT,
        XI_CTL_RAISE_TRAP,
        XI_CTL_THR_PREPARE,
        XI_CTL_CHECKPOINT,
        XI_CTL_LIFECYCLE_BEGIN,
        XI_CTL_LIFECYCLE_QUIESCE,
        XI_CTL_LIFECYCLE_ARM,
        XI_CTL_LIFECYCLE_FINISH,
        XI_CTL_LIFECYCLE_ABORT,
        XI_CTL_CHILD_CREATE,
        XI_CTL_CHILD_POLL,
        XI_CTL_CHILD_MAP,
        XI_CHILD_MAP_TRAP,
        XI_REPORT_CHILD_FAILURE,
        XI_CHILD_FAULT_VERSION,
        XI_CTL_DYNLIB_RECORD,
        XI_DYNLIB_VERSION,
        XI_DYNLIB_CAPACITY,
        XI_DYNLIB_SEALED,
        XI_DYNLIB_FULL,
        XI_DYNLIB_FRESH,
        XI_CTL_COUNT,
        XI_LIFECYCLE_SIZE,
        XI_LIFECYCLE_ALIGN,
        XI_LIFECYCLE_KIND_FORK,
        XI_LIFECYCLE_KIND_RFORK,
        XI_LIFECYCLE_KIND_EXEC,
        XI_LIFECYCLE_QUIESCE_QUERY,
        XI_LIFECYCLE_QUIESCE_ACK,
        XI_LIFECYCLE_QUIESCE_WAIT,
        XI_LIFECYCLE_QUIESCE_REBOUND,
        XI_LIFECYCLE_FINISH_COMMIT,
        XI_LIFECYCLE_FINISH_ROLLBACK,
        XI_LIFECYCLE_ABORT_REQUEST,
        XI_LIFECYCLE_PHASE_IDLE,
        XI_LIFECYCLE_PHASE_PREPARING,
        XI_LIFECYCLE_PHASE_QUIESCING,
        XI_LIFECYCLE_PHASE_FROZEN,
        XI_LIFECYCLE_PHASE_ARMED,
        XI_LIFECYCLE_PHASE_COPYING,
        XI_LIFECYCLE_PHASE_REBUILDING,
        XI_LIFECYCLE_PHASE_RELEASED,
        XI_LIFECYCLE_PHASE_ABORTING,
        XI_LIFECYCLE_PHASE_EXECUTING,
        XI_LIFECYCLE_PHASE_CHILD_BOOTSTRAP,
        XI_LIFECYCLE_OUTCOME_NONE,
        XI_LIFECYCLE_OUTCOME_SIGNAL_RETRY,
        XI_LIFECYCLE_OUTCOME_PARENT,
        XI_LIFECYCLE_OUTCOME_CHILD,
        XI_LIFECYCLE_OUTCOME_NATIVE_FAILED,
        XI_LIFECYCLE_OUTCOME_ABORTED,
        XI_LIFECYCLE_OUTCOME_EXEC_REPLACED,
        XI_LIFECYCLE_OUTCOME_RUNTIME_FAILED,
        XI_LIFECYCLE_OUTCOME_GUEST_FAILED,
        XI_LIFECYCLE_PARTICIPANT_NONE,
        XI_LIFECYCLE_PARTICIPANT_RUNNING,
        XI_LIFECYCLE_PARTICIPANT_SAVED,
        XI_LIFECYCLE_PARTICIPANT_ACTIVE_CALL,
        XI_LIFECYCLE_PARTICIPANT_HELD,
        XI_LIFECYCLE_PARTICIPANT_DETACHED,
        XI_LIFECYCLE_PARTICIPANT_REBOUND,
        XI_LIFECYCLE_F_SAVED,
        XI_LIFECYCLE_F_ENGINE_INDEPENDENT,
        XI_LIFECYCLE_F_TOKENS_DRAINED,
        XI_LIFECYCLE_F_ENGINE_DISPOSED,
        XI_LIFECYCLE_F_REBUILT,
        XI_LIFECYCLE_F_EXEC_TERMINAL,
        XI_LIFECYCLE_F_MASK,
        XI_LIFECYCLE_ABORT_REASON_RESOURCE,
        XI_LIFECYCLE_ABORT_REASON_INTERRUPTED,
        XI_LIFECYCLE_ABORT_REASON_PROTOCOL,
        XI_LIFECYCLE_PROTOCOL,
        XI_LIFECYCLE_COMPLETION,
        XI_LIFECYCLE_CHILD_REBUILD,
        XI_LIFECYCLE_PARENT_REBUILD,
        XI_LIFECYCLE_SHARED_VM,
        XI_LIFECYCLE_SHUTDOWN,
        XI_REPORT_EXIT,
        XI_REPORT_INIT,
        XI_REPORT_PANIC,
        XI_REPORT_LIFT,
        XI_REPORT_CONFIG,
        XI_REPORT_SELFTEST,
        XI_REPORT_STATS,
        XI_REPORT_MEM,
        XI_REPORT_TIME,
        XI_MEM_UNKNOWN,
        XI_MEM_COMPILED_UNITS_LIVE,
        XI_MEM_COMPILED_UNITS_TOTAL,
        XI_MEM_CODE_BYTES_EMITTED,
        XI_MEM_CODE_BYTES_RESERVED,
        XI_MEM_CACHE_INTERPRETED_ENTRIES,
        XI_MEM_CACHE_COMPILED_ENTRIES,
        XI_MEM_CACHE_REGION_ENTRIES,
        XI_MEM_INTERPRETED_IR_BYTES,
        XI_MEM_CODEMAP_BYTES,
        XI_MEM_BACKGROUND_QUEUE_LEN,
        XI_MEM_BACKGROUND_IN_FLIGHT,
        XI_MEM_VCPU_COUNT,
        XI_MEM_VCPU_STATE_BYTES,
        XI_MEM_VCPU_FAST_RESOLVE_BYTES,
        XI_MEM_VCPU_SCRATCH_BYTES,
        XI_MEM_VCPU_REFILL_BYTES,
        XI_MEM_GUEST_RAM_RESERVED,
        XI_MEM_GUEST_RAM_COMMITTED,
        XI_MEM_MEMORY_TRACKING_BYTES,
        XI_MEM_INVALIDATION_CALLS,
        XI_MEM_INVALIDATION_BLOCKS_DROPPED,
        XI_MEM_TIER_BG_SUBMITTED,
        XI_MEM_TIER_BG_DUPLICATES_SKIPPED,
        XI_MEM_TIER_BG_COMPLETED,
        XI_MEM_TIER_BG_PUBLISHED,
        XI_MEM_TIER_BG_REJECTED,
        XI_MEM_TIER_BG_REJECTED_GENERATION,
        XI_MEM_TIER_BG_REJECTED_COMPILE_FAILED,
        XI_MEM_TIER_BG_SUPERSEDED,
        XI_MEM_LOCAL_FULL_INVALIDATIONS,
        XI_MEM_LOCAL_RANGE_INVALIDATIONS,
        XI_MEM_LOCAL_RANGE_BYTES_INVALIDATED,
        XI_MEM_LOCAL_FULL_DYNLIB_LOAD,
        XI_MEM_LOCAL_FULL_DYNLIB_UNLOAD,
        XI_MEM_LOCAL_FULL_DYNLIB_RELOCATE,
        XI_MEM_LOCAL_FULL_BATCH,
        XI_MEM_LOCAL_FULL_TRUNCATE,
        XI_MEM_LOCAL_FULL_FTRUNCATE,
        XI_MEM_LOCAL_FULL_OPEN_TRUNC,
        XI_MEM_LOCAL_FULL_DMEM_RELEASE,
        XI_MEM_LOCAL_FULL_SHARED_MAPPING,
        XI_MEM_LOCAL_FULL_UNKNOWN_MAPPING,
        XI_MEM_LOCAL_FULL_FIXED_SHARED,
        XI_MEM_LOCAL_FULL_FIXED_UNKNOWN,
        XI_MEM_LOCAL_FULL_BAD_ARGS_OR_PARTIAL,
        XI_MEM_LOCAL_FULL_STACK_LIMIT,
        XI_MEM_DYNLIB_RECORDS_USED,
        XI_MEM_RELEASE_FAILED,
        XI_MEM_RELEASE_CONCURRENT,
        XI_MEM_RELEASE_HISTORY_INCOMPLETE,
        XI_MEM_RELEASE_MISSING_RANGE,
        XI_MEM_RELEASE_BLOCKING_INTERVAL,
        XI_MEM_DYNLIB_ERROR_WITHOUT_RECORD,
        XI_MEM_DYNLIB_RESTART,
        XI_MEM_DYNLIB_OVERFLOW,
        XI_MEM_DYNLIB_MISMATCH,
        XI_MEM_DYNLIB_MISSING_RECORD,
        XI_MEM_DYNLIB_CONCURRENT,
        XI_MEM_DYNLIB_BACKING,
        XI_MEM_SHARED_EXEC_EVER,
        XI_MEM_AVOIDED_FULL_DYNLIB_LOAD,
        XI_MEM_AVOIDED_FULL_DYNLIB_UNLOAD,
        XI_MEM_AVOIDED_FULL_TRUNCATE,
        XI_MEM_AVOIDED_FULL_FTRUNCATE,
        XI_MEM_AVOIDED_FULL_OPEN_TRUNC,
        XI_MEM_AVOIDED_FULL_SHARED_MAPPING,
        XI_MEM_AVOIDED_FULL_UNKNOWN_MAPPING,
        XI_MEM_AVOIDED_FULL_FIXED_SHARED,
        XI_MEM_AVOIDED_FULL_FIXED_UNKNOWN,
        XI_MEM_CODE_REGIONS,
        XI_MEM_CODE_MAPPING_VIEWS,
        XI_MEM_CODE_PROCESS_RESERVATION_BYTES,
        XI_MEM_CODE_BYTES_COMMITTED,
        XI_MEM_CODE_BYTES_USED,
        XI_MEM_CODE_BYTES_FREE,
        XI_MEM_CODE_LARGEST_FREE_EXTENT,
        XI_MEM_CODE_ALLOCATION_FAILURES,
        XI_MEM_CODE_ALLOCATION_METADATA_BYTES,
        XI_MEM_TIER_BG_FAILED_DESCRIPTOR_LIMIT,
        XI_MEM_TIER_BG_FAILED_CODE_SPACE,
        XI_MEM_TIER_BG_FAILED_OTHER_BACKEND,
        XI_MEM_TIER_BG_INTERPRETER_ONLY,
        XI_MEM_TIER_BG_INTERPRETER_ONLY_SKIPPED,
        XI_MEM_COMPILE_FAILED_DESCRIPTOR_LIMIT,
        XI_MEM_COMPILE_FAILED_CODE_SPACE,
        XI_MEM_COMPILE_FAILED_OTHER_BACKEND,
        XI_MEM_COMPILE_FAILED_UNCLASSIFIED,
        XI_MEM_CODE_PROVIDER_KIND,
        XI_MEM_CODE_PROVIDER_FALLBACK,
        XI_MEM_CODE_FIRST_FAILURE_OP,
        XI_MEM_CODE_FIRST_FAILURE_ERRNO,
        XI_MEM_CODE_LAST_FAILURE_OP,
        XI_MEM_CODE_LAST_FAILURE_ERRNO,
        XI_MEM_SOURCE_BARRIER_MODE,
        XI_MEM_SOURCE_BARRIER_FAILURES,
        XI_MEM_SOURCE_BARRIER_LAST_ERRNO,
        XI_MEM_SHARED_CHILD_RETIREMENTS,
        XI_MEM_SHARED_CHILD_RETIRE_NOT_FOUND,
        XI_TIME_INTERPRETER_NS,
        XI_TIME_COMPILED_NS,
        XI_TIME_FOREGROUND_COMPILE_NS,
        XI_TIME_BACKGROUND_COMPILE_NS,
        XI_TIME_HELPERS_CALLS,
        XI_TIME_HELPERS_SAMPLES,
        XI_TIME_HELPERS_SAMPLE_NS,
        XI_TIME_FETCH_TRANSLATE_CALLS,
        XI_TIME_FETCH_TRANSLATE_SAMPLES,
        XI_TIME_FETCH_TRANSLATE_SAMPLE_NS,
        XI_TIME_EXIT_SYSCALL_COUNT,
        XI_TIME_EXIT_SYSCALL_OUTSIDE_NS,
        XI_TIME_EXIT_FAULT_COUNT,
        XI_TIME_EXIT_FAULT_OUTSIDE_NS,
        XI_TIME_EXIT_INTERRUPTED_COUNT,
        XI_TIME_EXIT_INTERRUPTED_OUTSIDE_NS,
        XI_TIME_EXIT_PORT_IO_COUNT,
        XI_TIME_EXIT_PORT_IO_OUTSIDE_NS,
        XI_TIME_EXIT_MMIO_COUNT,
        XI_TIME_EXIT_MMIO_OUTSIDE_NS,
        XI_TIME_EXIT_HLT_COUNT,
        XI_TIME_EXIT_HLT_OUTSIDE_NS,
        XI_TIME_EXIT_BUDGET_COUNT,
        XI_TIME_EXIT_BUDGET_OUTSIDE_NS,
        XI_TIME_EXIT_OTHER_COUNT,
        XI_TIME_EXIT_OTHER_OUTSIDE_NS,
        XI_TIME_BLOCK_LOOKUPS,
        XI_TIME_BLOCK_MISSES,
        XI_TIME_INDIRECT_BRANCH_RESOLVES,
        XI_TIME_CHAIN_HITS,
        XI_TIME_TIER_UP_LATENCY_NS,
        XI_TIME_TIER_UP_LATENCY_COUNT,
        XI_TIME_FETCH_HITS_CALLS,
        XI_TIME_FETCH_HITS_SAMPLES,
        XI_TIME_FETCH_HITS_SAMPLE_NS,
        XI_TIME_FETCH_MISSES,
        XI_TIME_FETCH_APPROVAL_NS,
        XI_TIME_FETCH_LIFT_NS,
        XI_TIME_FETCH_MISS_APPROVAL_NS,
        XI_TIME_FETCH_MISS_LIFT_NS,
        XI_TIME_FETCH_MISS_OTHER_NS,
        XI_REPORT_JIT,
        XI_REPORT_C1_PHASE,
        XI_REPORT_C1_COMPILE,
        XI_REPORT_C1_LOCK,
        XI_REPORT_M3_RECOVERED,
        XI_REPORT_M3_EXIT,
        XI_M3_FAULT_TRAP,
        XI_M3_FAULT_HOST,
        XI_M3_FETCH_ABSENT,
        XI_M3_FETCH_PROTECTION,
        XI_REPORT_M3_RESUME,
        XI_REPORT_M3_DELIVER,
        XI_REPORT_M3_EXEC_SITE,
        XI_REPORT_M3T2_BOUNDARY,
        XI_REPORT_M3_PATH,
        XI_REPORT_M3_PATH_SITE,
        XI_REPORT_M3_POLICY,
        XI_REPORT_M3_INTERRUPTION,
        XI_REPORT_M3_INTERRUPTED_SITE,
        XI_REPORT_M3_INTERRUPTED_PATH,
        XI_REPORT_M3_INTERRUPTED_BOUNDARY,
        XI_REPORT_M3_COMPILED_UNIT,
        XI_C1_REPORT_VERSION,
        XI_C1_UNMEASURED,
        XI_EXIT_HLT,
        XI_EXIT_UNMAPPED,
        XI_EXIT_UNKNOWN_INSN,
        XI_EXIT_EXCEPTION,
        XI_EXIT_PORTIO,
        XI_EXIT_INT80,
        XI_EXIT_OTHER,
        XI_EXIT_TRAP_RETURNED,
        XI_INIT_REGISTER,
        XI_INIT_START,
        XI_INIT_MAP,
        XI_INIT_BAND,
        XI_INIT_SPAN,
        XI_CFG_FP_PUBLISH,
        XI_CFG_PRECISE_SPLIT_STORES,
        XI_TRAP_EXC,
        XI_TRAP_INTN,
        XI_TRAP_PRIV,
        XI_TRAP_NONCANON,
        XI_TRAP_PGFLT,
        XI_ACC_READ,
        XI_ACC_WRITE,
        XI_ACC_EXEC,
        XI_REFUSE_UNREGISTERED,
        XI_REFUSE_INDIRECT,
        XI_REFUSE_ESCAPE,
        XI_REFUSE_NARG,
        XI_REFUSE_CTL,
        XI_REFUSE_TAG,
        XI_REFUSE_GUEST_VA,
        XI_REFUSE_NATIVE_VA,
        XI_REFUSE_NATIVE_FD,
        XI_REFUSE_NATIVE_SIG,
        XI_REFUSE_NATIVE_PROC,
        XI_REFUSE_BAND_FULL,
        XI_REFUSE_NO_CTX,
        XI_REFUSE_ACCESSIBLE,
        XI_AMD64_HOLE_LO,
        XI_AMD64_IMAGE_HI,
        XI_AMD64_STACK_TOP,
        XI_AMD64_STACK_SIZE,
        XI_AMD64_HOLE_HI,
        XI_AMD64_FRAME_OFF,
        XI_AMD64_BAND_LO,
        XI_AMD64_BAND_HI,
        XI_START_RET_IRET,
        XI_START_SERVICE_WORD,
        XI_START_TIER_BG,
        XI_START_TIME_ACCOUNTING,
        XI_START_TIER_LOG2_SHIFT,
        XI_START_TIER_LOG2_MASK,
        XI_SERVICE_WORD_OFFSET,
        XI_START_SELFTEST,
        XI_START_PUBLISH_FP,
        XI_START_KNOB_MASK,
        XI_START_C1,
        XI_START_C1_SPEED,
        XI_START_C1_TIER,
        XI_START_C1_REGION,
        XI_START_C1_COUNT,
        XI_START_C1_OBSERVER,
        XI_START_C1_DIAGNOSTIC,
        XI_START_C1_MASK,
        XI_START_M3_WITNESS,
        XI_START_M3_INTERPRETER,
        XI_START_M3_MASK,
        XI_START_M3_REGION,
        XI_START_M3_COMPILE_HOLD,
        XI_CTX_ALIGN,
        XI_GPR_RCX,
        XI_GPR_R11,
        XI_CTX_FP,
        XI_RET_FSBASE,
        XI_RET_THR_EXIT,
        XI_CTL_HOST_SIGRETURN,
        XI_CTL_SIG_DELIVER,
        XI_CTL_QUERY_FETCH,
        XI_FETCH_ALLOW,
        XI_FETCH_PROTECTION,
        XI_FETCH_NOT_PRESENT,
        XI_SIGRETURN_COMMITTED,
        XI_RET_CONTEXT,
        XI_RET_RESTART,
        XI_STATE_SYSCALL,
        XI_STATE_TRAP,
        XI_STATE_ASYNC,
        XI_GUEST_MC_FLAGS_MASK,
        XI_GUEST_XSTATE_MASK,
        XI_HOST_FAULT,
        XI_HOST_ASYNC,
        XI_HOST_STACK_SIZE,
        XI_HOST_SLOT_SIZE,
        XI_HOST_SLOT_ALIGN,
        XI_ADMISSION_LIMIT,
    );
    layout!(
        xi_lifecycle,
        XiLifecycle,
        xl_size,
        xl_version,
        xl_kind,
        xl_command,
        xl_image_epoch,
        xl_lifecycle_epoch,
        xl_coordinator_tid,
        xl_coordinator_generation,
        xl_participant_tid,
        xl_participant_generation,
        xl_guest_number,
        xl_guest_args,
        xl_phase,
        xl_outcome,
        xl_status,
        xl_participant_state,
        xl_participant_count,
        xl_quiescent_count,
        xl_flags,
        xl_continuation_id,
        xl_registration_ptr,
        xl_child_pid,
        xl_origin_image_epoch,
        xl_native_error,
        xl_reserved0,
        xl_reserved
    );
    // Frozen v5 ledger (unchanged v4 layouts): check each field's offset, size and natural alignment
    // independently of agreement between the two mirrors.
    fn field_layout<T>(_: *const T) -> (usize, usize) {
        (size_of::<T>(), align_of::<T>())
    }
    macro_rules! field {
        ($c:ident, $rust:ty, $field:ident, $offset:expr, $size:expr, $align:expr) => {{
            assert_eq!(core::mem::offset_of!($rust, $field), $offset);
            let value = core::mem::MaybeUninit::<$rust>::uninit();
            // Only form a field pointer; never read the uninitialized object.
            let ptr = unsafe { core::ptr::addr_of!((*value.as_ptr()).$field) };
            assert_eq!(field_layout(ptr), ($size, $align));
            writeln!(source, "_Static_assert(offsetof(struct {}, {}) == {}, \"offset\");",
                stringify!($c), stringify!($field), $offset).unwrap();
            writeln!(source, "_Static_assert(sizeof(((struct {} *)0)->{}) == {}, \"field size\");",
                stringify!($c), stringify!($field), $size).unwrap();
            writeln!(source, "_Static_assert(_Alignof(__typeof__(((struct {} *)0)->{})) == {}, \"field alignment\");",
                stringify!($c), stringify!($field), $align).unwrap();
        }};
    }
    field!(xi_start, XiStart, xs_size, 0, 4, 4);
    field!(xi_start, XiStart, xs_version, 4, 4, 4);
    field!(xi_start, XiStart, xs_rip, 8, 8, 8);
    field!(xi_start, XiStart, xs_rsp, 16, 8, 8);
    field!(xi_start, XiStart, xs_rdi, 24, 8, 8);
    field!(xi_start, XiStart, xs_rflags, 32, 8, 8);
    field!(xi_start, XiStart, xs_mxcsr, 40, 4, 4);
    field!(xi_start, XiStart, xs_fpucw, 44, 2, 2);
    field!(xi_start, XiStart, xs_pad0, 46, 2, 2);
    field!(xi_start, XiStart, xs_w_lo, 48, 8, 8);
    field!(xi_start, XiStart, xs_w_hi, 56, 8, 8);
    field!(xi_start, XiStart, xs_hole_lo, 64, 8, 8);
    field!(xi_start, XiStart, xs_hole_hi, 72, 8, 8);
    field!(xi_start, XiStart, xs_band_lo, 80, 8, 8);
    field!(xi_start, XiStart, xs_band_hi, 88, 8, 8);
    field!(xi_start, XiStart, xs_fsbase, 96, 8, 8);
    field!(xi_start, XiStart, xs_flags, 104, 4, 4);
    field!(xi_start, XiStart, xs_tid, 108, 4, 4);
    field!(xi_start, XiStart, xs_anon_base, 112, 8, 8);
    field!(xi_ctx, XiCtx, xc_size, 0, 4, 4);
    field!(xi_ctx, XiCtx, xc_flags, 4, 4, 4);
    field!(xi_ctx, XiCtx, xc_gpr, 8, 128, 8);
    field!(xi_ctx, XiCtx, xc_rip, 136, 8, 8);
    field!(xi_ctx, XiCtx, xc_rflags, 144, 8, 8);
    field!(xi_ctx, XiCtx, xc_fsbase, 152, 8, 8);
    field!(xi_ctx, XiCtx, xc_gsbase, 160, 8, 8);
    field!(xi_ctx, XiCtx, xc_ret, 168, 4, 4);
    field!(xi_ctx, XiCtx, xc_pad0, 172, 4, 4);
    field!(xi_ctx, XiCtx, xc_aux, 176, 16, 8);
    field!(xi_ctx, XiCtx, xc_fx, 192, 512, 1);
    field!(xi_ctx, XiCtx, xc_ymmh, 704, 256, 1);
    field!(xi_ctx, XiCtx, xc_fault_addr, 960, 8, 8);
    field!(xi_ctx, XiCtx, xc_err, 968, 8, 8);
    field!(xi_ctx, XiCtx, xc_trapno, 976, 4, 4);
    field!(xi_ctx, XiCtx, xc_mc_flags, 980, 4, 4);
    field!(xi_ctx, XiCtx, xc_cs, 984, 2, 2);
    field!(xi_ctx, XiCtx, xc_ss, 986, 2, 2);
    field!(xi_ctx, XiCtx, xc_ds, 988, 2, 2);
    field!(xi_ctx, XiCtx, xc_es, 990, 2, 2);
    field!(xi_ctx, XiCtx, xc_fs, 992, 2, 2);
    field!(xi_ctx, XiCtx, xc_gs, 994, 2, 2);
    field!(xi_ctx, XiCtx, xc_state_kind, 996, 4, 4);
    field!(xi_ctx, XiCtx, xc_event_seq, 1000, 8, 8);
    field!(xi_ctx, XiCtx, xc_xstate_bv, 1008, 8, 8);
    field!(xi_ctx, XiCtx, xc_reserved, 1016, 8, 8);
    field!(xi_registration, XiRegistration, xr_size, 0, 4, 4);
    field!(xi_registration, XiRegistration, xr_version, 4, 4, 4);
    field!(xi_registration, XiRegistration, xr_ctx, 8, 8, 8);
    field!(xi_registration, XiRegistration, xr_upcall, 16, 8, 8);
    field!(xi_registration, XiRegistration, xr_trampoline, 24, 8, 8);
    field!(xi_registration, XiRegistration, xr_host_stack_lo, 32, 8, 8);
    field!(
        xi_registration,
        XiRegistration,
        xr_host_stack_size,
        40,
        8,
        8
    );
    field!(xi_registration, XiRegistration, xr_slot, 48, 8, 8);
    field!(xi_registration, XiRegistration, xr_slot_size, 56, 8, 8);
    field!(xi_registration, XiRegistration, xr_reserved, 64, 64, 8);
    field!(xi_host_event, XiHostEvent, xh_size, 0, 4, 4);
    field!(xi_host_event, XiHostEvent, xh_version, 4, 4, 4);
    field!(xi_host_event, XiHostEvent, xh_reason, 8, 4, 4);
    field!(xi_host_event, XiHostEvent, xh_signo, 12, 4, 4);
    field!(xi_host_event, XiHostEvent, xh_code, 16, 4, 4);
    field!(xi_host_event, XiHostEvent, xh_flags, 20, 4, 4);
    field!(xi_host_event, XiHostEvent, xh_token, 24, 8, 8);
    field!(xi_host_event, XiHostEvent, xh_sequence, 32, 8, 8);
    field!(xi_host_event, XiHostEvent, xh_tid, 40, 8, 8);
    field!(xi_host_event, XiHostEvent, xh_host_context, 48, 8, 8);
    field!(xi_host_event, XiHostEvent, xh_addr, 56, 8, 8);
    field!(xi_lifecycle, XiLifecycle, xl_size, 0, 4, 4);
    field!(xi_lifecycle, XiLifecycle, xl_version, 4, 4, 4);
    field!(xi_lifecycle, XiLifecycle, xl_kind, 8, 4, 4);
    field!(xi_lifecycle, XiLifecycle, xl_command, 12, 4, 4);
    field!(xi_lifecycle, XiLifecycle, xl_image_epoch, 16, 8, 8);
    field!(xi_lifecycle, XiLifecycle, xl_lifecycle_epoch, 24, 8, 8);
    field!(xi_lifecycle, XiLifecycle, xl_coordinator_tid, 32, 8, 8);
    field!(
        xi_lifecycle,
        XiLifecycle,
        xl_coordinator_generation,
        40,
        8,
        8
    );
    field!(xi_lifecycle, XiLifecycle, xl_participant_tid, 48, 8, 8);
    field!(
        xi_lifecycle,
        XiLifecycle,
        xl_participant_generation,
        56,
        8,
        8
    );
    field!(xi_lifecycle, XiLifecycle, xl_guest_number, 64, 8, 8);
    field!(xi_lifecycle, XiLifecycle, xl_guest_args, 72, 48, 8);
    field!(xi_lifecycle, XiLifecycle, xl_phase, 120, 4, 4);
    field!(xi_lifecycle, XiLifecycle, xl_outcome, 124, 4, 4);
    field!(xi_lifecycle, XiLifecycle, xl_status, 128, 4, 4);
    field!(xi_lifecycle, XiLifecycle, xl_participant_state, 132, 4, 4);
    field!(xi_lifecycle, XiLifecycle, xl_participant_count, 136, 8, 8);
    field!(xi_lifecycle, XiLifecycle, xl_quiescent_count, 144, 8, 8);
    field!(xi_lifecycle, XiLifecycle, xl_flags, 152, 8, 8);
    field!(xi_lifecycle, XiLifecycle, xl_continuation_id, 160, 8, 8);
    field!(xi_lifecycle, XiLifecycle, xl_registration_ptr, 168, 8, 8);
    field!(xi_lifecycle, XiLifecycle, xl_child_pid, 176, 8, 8);
    field!(xi_lifecycle, XiLifecycle, xl_origin_image_epoch, 184, 8, 8);
    field!(xi_lifecycle, XiLifecycle, xl_native_error, 192, 4, 4);
    field!(xi_lifecycle, XiLifecycle, xl_reserved0, 196, 4, 4);
    field!(xi_lifecycle, XiLifecycle, xl_reserved, 200, 56, 8);
    macro_rules! elements {
        ($c:ident, $rust:ty, $field:ident, $base:expr, $count:expr, $stride:expr) => {{
            let value = core::mem::MaybeUninit::<$rust>::uninit();
            for i in 0..$count {
                let ptr = unsafe { core::ptr::addr_of!((*value.as_ptr()).$field[i]) };
                assert_eq!(field_layout(ptr), ($stride, $stride));
                assert_eq!(ptr as usize - value.as_ptr() as usize, $base + i * $stride);
                writeln!(source, "_Static_assert(offsetof(struct {}, {}[{}]) == {}, \"element offset\");",
                    stringify!($c), stringify!($field), i, $base + i * $stride).unwrap();
                writeln!(source, "_Static_assert(sizeof(((struct {} *)0)->{}[{}]) == {}, \"element size\");",
                    stringify!($c), stringify!($field), i, $stride).unwrap();
                writeln!(source, "_Static_assert(_Alignof(__typeof__(((struct {} *)0)->{}[{}])) == {}, \"element alignment\");",
                    stringify!($c), stringify!($field), i, $stride).unwrap();
            }
        }};
    }
    elements!(xi_ctx, XiCtx, xc_gpr, 8, 16, 8);
    elements!(xi_ctx, XiCtx, xc_aux, 176, 2, 8);
    elements!(xi_ctx, XiCtx, xc_fx, 192, 512, 1);
    elements!(xi_ctx, XiCtx, xc_ymmh, 704, 256, 1);
    elements!(xi_registration, XiRegistration, xr_reserved, 64, 8, 8);
    elements!(xi_lifecycle, XiLifecycle, xl_guest_args, 72, 6, 8);
    elements!(xi_lifecycle, XiLifecycle, xl_reserved, 200, 7, 8);
    assert_eq!(size_of::<XiLifecycle>(), 256);
    assert_eq!(align_of::<XiLifecycle>(), 8);
    source
        .push_str("_Static_assert(_Alignof(struct xi_lifecycle) == 8, \"lifecycle alignment\");\n");
    source.push_str("_Static_assert(_Generic(((struct xi_lifecycle *)0)->xl_native_error, int32_t: 1, default: 0), \"signed native error\");\n");
    let _: i32 = XiLifecycle::default().xl_native_error;
    assert_eq!(size_of::<XiStart>(), 120);
    assert_eq!(size_of::<XiCtx>(), 1024);
    assert_eq!(size_of::<XiRegistration>(), 128);
    assert_eq!(size_of::<XiHostEvent>(), 64);
    assert_eq!(align_of::<XiStart>(), 8);
    assert_eq!(align_of::<XiCtx>(), 64);
    assert_eq!(align_of::<XiRegistration>(), 8);
    assert_eq!(align_of::<XiHostEvent>(), 8);
    source.push_str(
        "_Static_assert(_Alignof(struct xi_registration) == 8, \"registration alignment\");\n",
    );
    source.push_str("_Static_assert(_Alignof(struct xi_host_event) == 8, \"event alignment\");\n");
    source.push_str("_Static_assert(_Generic(((struct xi_host_event *)0)->xh_code, int32_t: 1, default: 0), \"signed code\");\n");
    let _: i32 = XiHostEvent::default().xh_code;
    // Also anchor the new constants to their frozen numbers.
    assert_eq!(XI_VERSION, 5);
    assert_eq!(XI_CTL_LIFECYCLE_BEGIN, 9);
    assert_eq!(XI_CTL_LIFECYCLE_QUIESCE, 10);
    assert_eq!(XI_CTL_LIFECYCLE_ARM, 11);
    assert_eq!(XI_CTL_LIFECYCLE_FINISH, 12);
    assert_eq!(XI_CTL_LIFECYCLE_ABORT, 13);
    assert_eq!(XI_LIFECYCLE_SIZE, 256);
    assert_eq!(XI_LIFECYCLE_ALIGN, 8);
    assert_eq!(XI_LIFECYCLE_KIND_FORK, 1);
    assert_eq!(XI_LIFECYCLE_KIND_RFORK, 2);
    assert_eq!(XI_LIFECYCLE_KIND_EXEC, 3);
    assert_eq!(XI_LIFECYCLE_QUIESCE_QUERY, 0);
    assert_eq!(XI_LIFECYCLE_QUIESCE_ACK, 1);
    assert_eq!(XI_LIFECYCLE_QUIESCE_WAIT, 2);
    assert_eq!(XI_LIFECYCLE_QUIESCE_REBOUND, 3);
    assert_eq!(XI_LIFECYCLE_FINISH_COMMIT, 0);
    assert_eq!(XI_LIFECYCLE_FINISH_ROLLBACK, 1);
    assert_eq!(XI_LIFECYCLE_ABORT_REQUEST, 0);
    assert_eq!(XI_LIFECYCLE_PHASE_IDLE, 0);
    assert_eq!(XI_LIFECYCLE_PHASE_PREPARING, 1);
    assert_eq!(XI_LIFECYCLE_PHASE_QUIESCING, 2);
    assert_eq!(XI_LIFECYCLE_PHASE_FROZEN, 3);
    assert_eq!(XI_LIFECYCLE_PHASE_ARMED, 4);
    assert_eq!(XI_LIFECYCLE_PHASE_COPYING, 5);
    assert_eq!(XI_LIFECYCLE_PHASE_REBUILDING, 6);
    assert_eq!(XI_LIFECYCLE_PHASE_RELEASED, 7);
    assert_eq!(XI_LIFECYCLE_PHASE_ABORTING, 8);
    assert_eq!(XI_LIFECYCLE_PHASE_EXECUTING, 9);
    assert_eq!(XI_LIFECYCLE_PHASE_CHILD_BOOTSTRAP, 10);
    assert_eq!(XI_LIFECYCLE_OUTCOME_NONE, 0);
    assert_eq!(XI_LIFECYCLE_OUTCOME_SIGNAL_RETRY, 1);
    assert_eq!(XI_LIFECYCLE_OUTCOME_PARENT, 2);
    assert_eq!(XI_LIFECYCLE_OUTCOME_CHILD, 3);
    assert_eq!(XI_LIFECYCLE_OUTCOME_NATIVE_FAILED, 4);
    assert_eq!(XI_LIFECYCLE_OUTCOME_ABORTED, 5);
    assert_eq!(XI_LIFECYCLE_OUTCOME_EXEC_REPLACED, 6);
    assert_eq!(XI_LIFECYCLE_OUTCOME_RUNTIME_FAILED, 7);
    assert_eq!(XI_LIFECYCLE_OUTCOME_GUEST_FAILED, 8);
    assert_eq!(XI_LIFECYCLE_PARTICIPANT_NONE, 0);
    assert_eq!(XI_LIFECYCLE_PARTICIPANT_RUNNING, 1);
    assert_eq!(XI_LIFECYCLE_PARTICIPANT_SAVED, 2);
    assert_eq!(XI_LIFECYCLE_PARTICIPANT_ACTIVE_CALL, 3);
    assert_eq!(XI_LIFECYCLE_PARTICIPANT_HELD, 4);
    assert_eq!(XI_LIFECYCLE_PARTICIPANT_DETACHED, 5);
    assert_eq!(XI_LIFECYCLE_PARTICIPANT_REBOUND, 6);
    assert_eq!(XI_LIFECYCLE_F_SAVED, 1);
    assert_eq!(XI_LIFECYCLE_F_ENGINE_INDEPENDENT, 2);
    assert_eq!(XI_LIFECYCLE_F_TOKENS_DRAINED, 4);
    assert_eq!(XI_LIFECYCLE_F_ENGINE_DISPOSED, 8);
    assert_eq!(XI_LIFECYCLE_F_REBUILT, 16);
    assert_eq!(XI_LIFECYCLE_F_EXEC_TERMINAL, 32);
    assert_eq!(XI_LIFECYCLE_F_MASK, 63);
    assert_eq!(XI_LIFECYCLE_ABORT_REASON_RESOURCE, 1);
    assert_eq!(XI_LIFECYCLE_ABORT_REASON_INTERRUPTED, 2);
    assert_eq!(XI_LIFECYCLE_ABORT_REASON_PROTOCOL, 3);
    assert_eq!(XI_LIFECYCLE_PROTOCOL, 0x52310001);
    assert_eq!(XI_LIFECYCLE_COMPLETION, 0x52310002);
    assert_eq!(XI_LIFECYCLE_CHILD_REBUILD, 0x52310003);
    assert_eq!(XI_LIFECYCLE_PARENT_REBUILD, 0x52310004);
    assert_eq!(XI_LIFECYCLE_SHARED_VM, 0x52310005);
    assert_eq!(XI_LIFECYCLE_SHUTDOWN, 0x52310006);
    assert_eq!(XI_CTL_HOST_SIGRETURN, 5);
    assert_eq!(XI_CTL_SIG_DELIVER, 6);
    assert_eq!(XI_CTL_QUERY_FETCH, 7);
    assert_eq!(XI_CTL_CHECKPOINT, 8);
    assert_eq!(XI_CTL_COUNT, 18);
    assert_eq!(XI_SIGRETURN_COMMITTED, 1);
    assert_eq!(XI_RET_CONTEXT, 0x4);
    assert_eq!(XI_RET_RESTART, 0x8);
    assert_eq!(XI_STATE_SYSCALL, 1);
    assert_eq!(XI_STATE_TRAP, 2);
    assert_eq!(XI_STATE_ASYNC, 3);
    assert_eq!(XI_GUEST_MC_FLAGS_MASK, 0x3);
    assert_eq!(XI_GUEST_XSTATE_MASK, 0x7);
    assert_eq!(XI_HOST_FAULT, 1);
    assert_eq!(XI_HOST_ASYNC, 2);
    assert_eq!(XI_HOST_STACK_SIZE, 65536);
    assert_eq!(XI_HOST_SLOT_SIZE, 64);
    assert_eq!(XI_HOST_SLOT_ALIGN, 64);
    assert_eq!(XI_ADMISSION_LIMIT, 32);
    let path = env::temp_dir().join(format!("orbis-xi-probe-{}.c", std::process::id()));
    fs::write(&path, source).unwrap();
    for target in ["x86_64-unknown-freebsd", "aarch64-unknown-freebsd"] {
        let output = Command::new(llvm.join("clang"))
            .args(["-fsyntax-only", "-ffreestanding", "-target", target, "-I"])
            .arg(repo.join("kernel/sys"))
            .arg(&path)
            .output()
            .expect("run pinned clang");
        assert!(
            output.status.success(),
            "clang ({target}): {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    fs::remove_file(path).unwrap();
}
