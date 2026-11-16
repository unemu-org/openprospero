// SPDX-License-Identifier: BSD-2-Clause
//! Normal process allocation and timing snapshots; never called by signal/restricted child paths.
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use x86jit_core::{MemoryStats, SharedChildRetirement, SourceBarrierMode, TimeStats};
use xi_abi::*;

pub(crate) struct RetirementCounters([AtomicU64; 2]);
pub(crate) static RETIREMENTS: RetirementCounters = RetirementCounters::new();
impl RetirementCounters {
    pub(crate) const fn new() -> Self {
        Self([const { AtomicU64::new(0) }; 2])
    }
    pub(crate) fn record(&self, outcome: SharedChildRetirement) {
        let i = match outcome {
            SharedChildRetirement::Retired => 0,
            SharedChildRetirement::NotFound => 1,
        };
        self.0[i].fetch_add(1, Ordering::Relaxed);
    }
    pub(crate) fn snapshot(&self) -> [u64; 2] {
        self.0.each_ref().map(|v| v.load(Ordering::Relaxed))
    }
    pub(crate) fn reset(&self) {
        for counter in &self.0 {
            counter.store(0, Ordering::Relaxed);
        }
    }
}

const PERIOD_NS: u64 = 10_000_000_000;
const CALL_MASK: u64 = 1023;
static LIFETIME_COUNTER: AtomicU64 = AtomicU64::new(0);
pub(crate) static PROCESS: MemoryReports = MemoryReports::new();

pub(crate) fn monotonic_ns() -> u64 {
    // Native clock_gettime has no allocation or lazy-initialization lock to
    // inherit over fork. These are the native <time.h> CLOCK_MONOTONIC values.
    #[cfg(target_os = "freebsd")]
    const CLOCK: core::ffi::c_int = 4;
    #[cfg(target_os = "macos")]
    const CLOCK: core::ffi::c_int = 6;
    #[cfg(not(any(target_os = "freebsd", target_os = "macos")))]
    const CLOCK: core::ffi::c_int = 1;
    #[repr(C)]
    struct Timespec {
        seconds: core::ffi::c_long,
        nanos: core::ffi::c_long,
    }
    extern "C" {
        fn clock_gettime(clock: core::ffi::c_int, time: *mut Timespec) -> core::ffi::c_int;
    }
    let mut time = Timespec {
        seconds: 0,
        nanos: 0,
    };
    assert_eq!(unsafe { clock_gettime(CLOCK, &mut time) }, 0);
    (time.seconds as u64)
        .saturating_mul(1_000_000_000)
        .saturating_add(time.nanos as u64)
}

fn lifetime_token(pid: u32, now: u64, previous: u32) -> u32 {
    // SplitMix64 finalizer mixes absolute monotonic time, PID and an atomic
    // process-wide nonce (also inherited by fork). No allocation or lock.
    let counter = LIFETIME_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut value = now ^ (u64::from(pid) << 32) ^ counter.wrapping_mul(0x9e3779b97f4a7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    let token = ((value ^ (value >> 31)) as u32).max(1);
    if token == previous {
        token.wrapping_add(1).max(1)
    } else {
        token
    }
}

pub(crate) struct MemoryReports {
    next_due: AtomicU64,
    sequence: AtomicU32,
    lifetime: AtomicU32,
}

impl MemoryReports {
    const fn new() -> Self {
        Self {
            next_due: AtomicU64::new(0),
            sequence: AtomicU32::new(0),
            lifetime: AtomicU32::new(0),
        }
    }

    /// At translator start, or in the copying child after libthr repair and
    /// before translated dispatch resumes. No reporting thread may be active.
    pub(crate) fn reset(&self, clock: impl FnOnce() -> u64, pid: impl FnOnce() -> u32) {
        crate::coherence::COUNTERS.reset();
        RETIREMENTS.reset();
        for counter in &FAILURES {
            counter.store(0, Ordering::Relaxed);
        }
        let token = lifetime_token(pid(), clock(), self.lifetime.load(Ordering::Relaxed));
        self.next_due.store(0, Ordering::Relaxed);
        self.sequence.store(0, Ordering::Relaxed);
        self.lifetime.store(token, Ordering::Release);
    }

    pub(crate) fn sample(
        &self,
        calls: u64,
        final_sample: bool,
        clock: impl FnOnce() -> u64,
        snapshot: impl FnOnce() -> (MemoryStats, TimeStats),
        mut report: impl FnMut(u32, u64, u64, u64),
    ) {
        // Per-dispatch counters avoid a process-wide atomic on every guest call.
        if !final_sample && calls & CALL_MASK != 0 {
            return;
        }
        let now = clock();
        // Portable dispatch/tests can run without the native entry point.
        // Publish one token without a OnceLock or an initialization spin lock.
        let mut lifetime = self.lifetime.load(Ordering::Acquire);
        if lifetime == 0 {
            let token = lifetime_token(std::process::id(), now, 0);
            lifetime =
                match self
                    .lifetime
                    .compare_exchange(0, token, Ordering::AcqRel, Ordering::Acquire)
                {
                    Ok(_) => token,
                    Err(existing) => existing,
                };
        }
        let mut due = self.next_due.load(Ordering::Relaxed);
        loop {
            if !final_sample && now < due {
                return;
            }
            match self.next_due.compare_exchange(
                due,
                now.saturating_add(PERIOD_NS),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(updated) if final_sample => due = updated,
                Err(_) => return,
            }
        }
        // Never wrap into sequence zero or merge with an earlier sample.
        let Ok(previous) =
            self.sequence
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |seq| {
                    seq.checked_add(1)
                })
        else {
            return;
        };
        let identity = (u64::from(lifetime) << 32) | u64::from(previous + 1);
        let (s, time) = snapshot();
        let [full, range, bytes] = crate::coherence::COUNTERS.snapshot();
        let [retired, not_found] = RETIREMENTS.snapshot();
        // Stack-only payload; upstream structs are non_exhaustive, read named fields.
        let fields = [
            (XI_MEM_COMPILED_UNITS_LIVE, s.backend.compiled_units_live),
            (XI_MEM_COMPILED_UNITS_TOTAL, s.backend.compiled_units_total),
            (XI_MEM_CODE_BYTES_EMITTED, s.backend.code_bytes_emitted),
            (XI_MEM_CODE_BYTES_RESERVED, s.backend.code_bytes_reserved),
            (
                XI_MEM_CACHE_INTERPRETED_ENTRIES,
                s.cache.interpreted_entries,
            ),
            (XI_MEM_CACHE_COMPILED_ENTRIES, s.cache.compiled_entries),
            (XI_MEM_CACHE_REGION_ENTRIES, s.cache.region_entries),
            (XI_MEM_INTERPRETED_IR_BYTES, s.cache.interpreted_ir_bytes),
            (XI_MEM_CODEMAP_BYTES, s.codemap_bytes),
            (XI_MEM_BACKGROUND_QUEUE_LEN, s.backend.background_queue_len),
            (XI_MEM_BACKGROUND_IN_FLIGHT, s.backend.background_in_flight),
            (XI_MEM_VCPU_COUNT, s.vcpus.count),
            (XI_MEM_VCPU_STATE_BYTES, s.vcpus.state_bytes),
            (XI_MEM_VCPU_FAST_RESOLVE_BYTES, s.vcpus.fast_resolve_bytes),
            (XI_MEM_VCPU_SCRATCH_BYTES, s.vcpus.scratch_bytes),
            (XI_MEM_VCPU_REFILL_BYTES, s.vcpus.refill_bytes),
            (XI_MEM_GUEST_RAM_RESERVED, s.guest_ram_reserved),
            (
                XI_MEM_GUEST_RAM_COMMITTED,
                s.guest_ram_committed.unwrap_or(XI_MEM_UNKNOWN),
            ),
            (XI_MEM_MEMORY_TRACKING_BYTES, s.memory_tracking_bytes),
            (XI_MEM_INVALIDATION_CALLS, s.cache.invalidation_calls),
            (
                XI_MEM_INVALIDATION_BLOCKS_DROPPED,
                s.cache.invalidation_blocks_dropped,
            ),
            (XI_MEM_TIER_BG_SUBMITTED, s.cache.tier_bg_submitted),
            (
                XI_MEM_TIER_BG_DUPLICATES_SKIPPED,
                s.cache.tier_bg_duplicates_skipped,
            ),
            (XI_MEM_TIER_BG_COMPLETED, s.cache.tier_bg_completed),
            (XI_MEM_TIER_BG_PUBLISHED, s.cache.tier_bg_published),
            (XI_MEM_TIER_BG_REJECTED, s.cache.tier_bg_rejected),
            (
                XI_MEM_TIER_BG_REJECTED_GENERATION,
                s.cache.tier_bg_rejected_generation,
            ),
            (
                XI_MEM_TIER_BG_REJECTED_COMPILE_FAILED,
                s.cache.tier_bg_rejected_compile_failed,
            ),
            (XI_MEM_TIER_BG_SUPERSEDED, s.cache.tier_bg_superseded),
            (XI_MEM_LOCAL_FULL_INVALIDATIONS, full),
            (XI_MEM_LOCAL_RANGE_INVALIDATIONS, range),
            (XI_MEM_LOCAL_RANGE_BYTES_INVALIDATED, bytes),
        ];
        // IDs append in FullReason order; payload stays stack-only.
        let reasons = crate::coherence::COUNTERS.reason_snapshot();
        for (field, value) in fields
            .into_iter()
            .chain(
                reasons
                    .into_iter()
                    .enumerate()
                    .map(|(i, value)| (XI_MEM_LOCAL_FULL_DYNLIB_LOAD + i as u64, value)),
            )
            .chain([(
                XI_MEM_DYNLIB_RECORDS_USED,
                crate::coherence::COUNTERS.dynlib_snapshot(),
            )])
            .chain(
                crate::coherence::COUNTERS
                    .fallback_snapshot()
                    .into_iter()
                    .enumerate()
                    .map(|(i, value)| (XI_MEM_RELEASE_FAILED + i as u64, value)),
            )
            // The dispatcher substitutes its Forwarder's process state at
            // emission. Standalone samplers/embedders stay conservative.
            .chain([(XI_MEM_SHARED_EXEC_EVER, 1)])
            .chain(
                crate::coherence::COUNTERS
                    .avoided_snapshot()
                    .into_iter()
                    .enumerate()
                    .map(|(i, value)| (XI_MEM_AVOIDED_FULL_DYNLIB_LOAD + i as u64, value)),
            )
            .chain([
                (XI_MEM_CODE_REGIONS, s.backend.code_regions),
                (XI_MEM_CODE_MAPPING_VIEWS, s.backend.code_mapping_views),
                (
                    XI_MEM_CODE_PROCESS_RESERVATION_BYTES,
                    s.backend.code_process_reservation_bytes,
                ),
                (XI_MEM_CODE_BYTES_COMMITTED, s.backend.code_bytes_committed),
                (XI_MEM_CODE_BYTES_USED, s.backend.code_bytes_used),
                (XI_MEM_CODE_BYTES_FREE, s.backend.code_bytes_free),
                (
                    XI_MEM_CODE_LARGEST_FREE_EXTENT,
                    s.backend.code_largest_free_extent,
                ),
                (
                    XI_MEM_CODE_ALLOCATION_FAILURES,
                    s.backend.code_allocation_failures,
                ),
                (
                    XI_MEM_CODE_ALLOCATION_METADATA_BYTES,
                    s.backend.code_allocation_metadata_bytes,
                ),
                (
                    XI_MEM_TIER_BG_FAILED_DESCRIPTOR_LIMIT,
                    s.cache.tier_bg_failed_descriptor_limit,
                ),
                (
                    XI_MEM_TIER_BG_FAILED_CODE_SPACE,
                    s.cache.tier_bg_failed_code_space,
                ),
                (
                    XI_MEM_TIER_BG_FAILED_OTHER_BACKEND,
                    s.cache.tier_bg_failed_other_backend,
                ),
                (
                    XI_MEM_TIER_BG_INTERPRETER_ONLY,
                    s.cache.tier_bg_interpreter_only,
                ),
                (
                    XI_MEM_TIER_BG_INTERPRETER_ONLY_SKIPPED,
                    s.cache.tier_bg_interpreter_only_skipped,
                ),
                (
                    XI_MEM_COMPILE_FAILED_DESCRIPTOR_LIMIT,
                    FAILURES[0].load(Ordering::Relaxed),
                ),
                (
                    XI_MEM_COMPILE_FAILED_CODE_SPACE,
                    FAILURES[1].load(Ordering::Relaxed),
                ),
                (
                    XI_MEM_COMPILE_FAILED_OTHER_BACKEND,
                    FAILURES[2].load(Ordering::Relaxed),
                ),
                (
                    XI_MEM_COMPILE_FAILED_UNCLASSIFIED,
                    FAILURES[3].load(Ordering::Relaxed),
                ),
                (XI_MEM_CODE_PROVIDER_KIND, provider_kind(&s.backend)),
                (
                    XI_MEM_CODE_PROVIDER_FALLBACK,
                    s.backend.code_provider_fallback,
                ),
                (
                    XI_MEM_CODE_FIRST_FAILURE_OP,
                    u64::from(s.backend.code_first_failure_op),
                ),
                (
                    XI_MEM_CODE_FIRST_FAILURE_ERRNO,
                    s.backend.code_first_failure_errno as i64 as u64,
                ),
                (
                    XI_MEM_CODE_LAST_FAILURE_OP,
                    u64::from(s.backend.code_last_failure_op),
                ),
                (
                    XI_MEM_CODE_LAST_FAILURE_ERRNO,
                    s.backend.code_last_failure_errno as i64 as u64,
                ),
                (
                    XI_MEM_SOURCE_BARRIER_MODE,
                    source_barrier_mode(s.source_barrier_mode),
                ),
                (XI_MEM_SOURCE_BARRIER_FAILURES, s.source_barrier_failures),
                (
                    XI_MEM_SOURCE_BARRIER_LAST_ERRNO,
                    s.source_barrier_last_errno.unwrap_or(0) as i64 as u64,
                ),
                (XI_MEM_SHARED_CHILD_RETIREMENTS, retired),
                (XI_MEM_SHARED_CHILD_RETIRE_NOT_FOUND, not_found),
            ])
        {
            report(XI_REPORT_MEM, field, value, identity);
        }
        // Shared cadence and identity; no extra clock or dispatch-path sampling.
        for (field, value) in time_fields(time) {
            report(XI_REPORT_TIME, field, value, identity);
        }
    }
}

// One API-owned observer allocation at installation; callback only performs a
// lock-free relaxed increment. No logging, allocation, engine access or wait_idle.
static FAILURES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
pub(crate) fn observe_failures(jit: &x86jit_cranelift::JitBackend) {
    install_failure_observer(jit, &FAILURES);
}
fn install_failure_observer(jit: &x86jit_cranelift::JitBackend, counts: &'static [AtomicU64; 4]) {
    jit.set_compile_failure_observer(move |event| failure(counts, event.reason));
}
fn failure(counts: &[AtomicU64; 4], reason: x86jit_core::CompileFailureReason) {
    use x86jit_core::CompileFailureReason::*;
    let index = match reason {
        DescriptorLimit => 0,
        CodeSpace => 1,
        OtherBackendError => 2,
        _ => 3,
    };
    counts[index].fetch_add(1, Ordering::Relaxed);
}
fn source_barrier_mode(mode: SourceBarrierMode) -> u64 {
    match mode {
        SourceBarrierMode::Process => 0,
        SourceBarrierMode::Degraded => 1,
    }
}

// 979ba53 exposes fallback stages, not a provider-kind accessor. Production
// backends all use automatic selection; these stages are pinned upstream policy.
// Values: 0 unselected/unknown, 1 alias, 2 anonymous W^X, 3 system, 4 macOS MAP_JIT.
fn provider_kind(s: &x86jit_core::BackendMemoryStats) -> u64 {
    if cfg!(any(target_os = "freebsd", target_os = "linux")) {
        match s.code_provider_fallback {
            2 => 3,
            1 if s.code_regions != 0 => 2,
            0 if s.code_regions != 0 => 1,
            _ => 0,
        }
    } else if cfg!(target_os = "macos") {
        match s.code_provider_fallback {
            1 => 3,
            0 if s.code_regions != 0 => 4,
            _ => 0,
        }
    } else {
        0
    }
}

fn time_fields(s: TimeStats) -> [(u64, u64); 41] {
    [
        (XI_TIME_INTERPRETER_NS, s.interpreter_ns),
        (XI_TIME_COMPILED_NS, s.compiled_ns),
        (XI_TIME_FOREGROUND_COMPILE_NS, s.foreground_compile_ns),
        (XI_TIME_BACKGROUND_COMPILE_NS, s.background_compile_ns),
        (XI_TIME_HELPERS_CALLS, s.helpers.calls),
        (XI_TIME_HELPERS_SAMPLES, s.helpers.samples),
        (XI_TIME_HELPERS_SAMPLE_NS, s.helpers.sample_ns),
        (XI_TIME_FETCH_TRANSLATE_CALLS, s.fetch_translate.calls),
        (XI_TIME_FETCH_TRANSLATE_SAMPLES, s.fetch_translate.samples),
        (
            XI_TIME_FETCH_TRANSLATE_SAMPLE_NS,
            s.fetch_translate.sample_ns,
        ),
        (XI_TIME_EXIT_SYSCALL_COUNT, s.exits.syscall.count),
        (XI_TIME_EXIT_SYSCALL_OUTSIDE_NS, s.exits.syscall.outside_ns),
        (XI_TIME_EXIT_FAULT_COUNT, s.exits.fault.count),
        (XI_TIME_EXIT_FAULT_OUTSIDE_NS, s.exits.fault.outside_ns),
        (XI_TIME_EXIT_INTERRUPTED_COUNT, s.exits.interrupted.count),
        (
            XI_TIME_EXIT_INTERRUPTED_OUTSIDE_NS,
            s.exits.interrupted.outside_ns,
        ),
        (XI_TIME_EXIT_PORT_IO_COUNT, s.exits.port_io.count),
        (XI_TIME_EXIT_PORT_IO_OUTSIDE_NS, s.exits.port_io.outside_ns),
        (XI_TIME_EXIT_MMIO_COUNT, s.exits.mmio.count),
        (XI_TIME_EXIT_MMIO_OUTSIDE_NS, s.exits.mmio.outside_ns),
        (XI_TIME_EXIT_HLT_COUNT, s.exits.hlt.count),
        (XI_TIME_EXIT_HLT_OUTSIDE_NS, s.exits.hlt.outside_ns),
        (XI_TIME_EXIT_BUDGET_COUNT, s.exits.budget.count),
        (XI_TIME_EXIT_BUDGET_OUTSIDE_NS, s.exits.budget.outside_ns),
        (XI_TIME_EXIT_OTHER_COUNT, s.exits.other.count),
        (XI_TIME_EXIT_OTHER_OUTSIDE_NS, s.exits.other.outside_ns),
        (XI_TIME_BLOCK_LOOKUPS, s.block_lookups),
        (XI_TIME_BLOCK_MISSES, s.block_misses),
        (XI_TIME_INDIRECT_BRANCH_RESOLVES, s.indirect_branch_resolves),
        (XI_TIME_CHAIN_HITS, s.chain_hits),
        (XI_TIME_TIER_UP_LATENCY_NS, s.tier_up_latency_ns),
        (XI_TIME_TIER_UP_LATENCY_COUNT, s.tier_up_latency_count),
        (XI_TIME_FETCH_HITS_CALLS, s.fetch_hits.calls),
        (XI_TIME_FETCH_HITS_SAMPLES, s.fetch_hits.samples),
        (XI_TIME_FETCH_HITS_SAMPLE_NS, s.fetch_hits.sample_ns),
        (XI_TIME_FETCH_MISSES, s.fetch_misses),
        (XI_TIME_FETCH_APPROVAL_NS, s.fetch_approval_ns),
        (XI_TIME_FETCH_LIFT_NS, s.fetch_lift_ns),
        (XI_TIME_FETCH_MISS_APPROVAL_NS, s.fetch_miss_approval_ns),
        (XI_TIME_FETCH_MISS_LIFT_NS, s.fetch_miss_lift_ns),
        (XI_TIME_FETCH_MISS_OTHER_NS, s.fetch_miss_other_ns),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn cheap_gate_period_and_final_sample() {
        let gate = MemoryReports::new();
        let mut rows = Vec::new();
        gate.sample(
            1,
            false,
            || panic!("cheap gate read clock"),
            || panic!("cheap gate took snapshot"),
            |_, _, _, _| panic!(),
        );
        let mut emit = |calls, final_sample, now| {
            gate.sample(
                calls,
                final_sample,
                || now,
                || (MemoryStats::default(), TimeStats::default()),
                |k, a, b, c| rows.push((k, a, b, c)),
            );
        };
        emit(1024, false, 100);
        emit(2048, false, 100 + PERIOD_NS - 1);
        emit(3072, false, 100 + PERIOD_NS);
        // Exit bypasses both the call mask and due time, even just after a sample.
        emit(3073, true, 101 + PERIOD_NS);
        assert_eq!(rows.len(), 3 * (98 + 41));
        let times: Vec<_> = rows.iter().filter(|r| r.0 == XI_REPORT_TIME).collect();
        assert_eq!(times.len(), 3 * 41);
        rows.retain(|r| r.0 == XI_REPORT_MEM);
        for (i, sample) in rows.chunks_exact(98).enumerate() {
            assert!(sample.iter().all(|r| r.0 == XI_REPORT_MEM
                && r.3 as u32 == i as u32 + 1
                && r.3 >> 32 == rows[0].3 >> 32
                && r.3 >> 32 != 0));
            assert_eq!(sample[0].1, XI_MEM_COMPILED_UNITS_LIVE);
            assert_eq!(sample[18].1, XI_MEM_MEMORY_TRACKING_BYTES);
            assert_eq!(sample[28].1, XI_MEM_TIER_BG_SUPERSEDED);
            assert_eq!(sample[29].1, XI_MEM_LOCAL_FULL_INVALIDATIONS);
            assert_eq!(sample[30].1, XI_MEM_LOCAL_RANGE_INVALIDATIONS);
            assert_eq!(sample[31].1, XI_MEM_LOCAL_RANGE_BYTES_INVALIDATED);
            for (i, row) in sample[32..59].iter().enumerate() {
                assert_eq!(row.1, XI_MEM_LOCAL_FULL_DYNLIB_LOAD + i as u64);
            }
            assert_eq!(sample[17].2, XI_MEM_UNKNOWN);
        }
    }

    #[test]
    fn due_time_compare_exchange_has_one_winner() {
        let gate = MemoryReports::new();
        let barrier = Barrier::new(8);
        let emitted = AtomicU64::new(0);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    // All read the same fake monotonic time; only one wins admission.
                    gate.sample(
                        1024,
                        false,
                        || {
                            barrier.wait();
                            123
                        },
                        || {
                            emitted.fetch_add(1, Ordering::Relaxed);
                            (MemoryStats::default(), TimeStats::default())
                        },
                        |_, _, _, _| {},
                    );
                });
            }
        });
        assert_eq!(emitted.load(Ordering::Relaxed), 1);
        assert_eq!(gate.next_due.load(Ordering::Relaxed), 123 + PERIOD_NS);
    }

    #[test]
    fn snapshot_payload_preserves_unknown_and_live_values() {
        let gate = MemoryReports::new();
        let mut stats = MemoryStats::default();
        stats.backend.code_bytes_reserved = 8192;
        stats.vcpus.count = 3;
        stats.guest_ram_committed = Some(0);
        stats.cache.invalidation_calls = 120;
        stats.cache.invalidation_blocks_dropped = 121;
        stats.cache.tier_bg_submitted = 122;
        stats.cache.tier_bg_duplicates_skipped = 123;
        stats.cache.tier_bg_completed = 124;
        stats.cache.tier_bg_published = 125;
        stats.cache.tier_bg_rejected = 126;
        stats.cache.tier_bg_rejected_generation = 127;
        stats.cache.tier_bg_rejected_compile_failed = 128;
        stats.cache.tier_bg_superseded = 129;
        let mut rows = Vec::new();
        gate.sample(
            1,
            true,
            || 0,
            || (stats, TimeStats::default()),
            |kind, a, b, _| {
                if kind == XI_REPORT_MEM {
                    rows.push((a, b));
                }
            },
        );
        assert!(rows.contains(&(XI_MEM_SOURCE_BARRIER_MODE, 0)));
        assert!(rows.contains(&(XI_MEM_SOURCE_BARRIER_FAILURES, 0)));
        assert!(rows.contains(&(XI_MEM_SOURCE_BARRIER_LAST_ERRNO, 0)));
        assert!(rows.contains(&(XI_MEM_CODE_BYTES_RESERVED, 8192)));
        assert!(rows.contains(&(XI_MEM_VCPU_COUNT, 3)));
        assert!(rows.contains(&(XI_MEM_GUEST_RAM_COMMITTED, 0)));
        assert_eq!(
            &rows[19..29],
            &[
                (XI_MEM_INVALIDATION_CALLS, 120),
                (XI_MEM_INVALIDATION_BLOCKS_DROPPED, 121),
                (XI_MEM_TIER_BG_SUBMITTED, 122),
                (XI_MEM_TIER_BG_DUPLICATES_SKIPPED, 123),
                (XI_MEM_TIER_BG_COMPLETED, 124),
                (XI_MEM_TIER_BG_PUBLISHED, 125),
                (XI_MEM_TIER_BG_REJECTED, 126),
                (XI_MEM_TIER_BG_REJECTED_GENERATION, 127),
                (XI_MEM_TIER_BG_REJECTED_COMPILE_FAILED, 128),
                (XI_MEM_TIER_BG_SUPERSEDED, 129),
            ]
        );
    }

    #[test]
    fn copying_fork_child_resets_lifetime_sequence_and_deadline() {
        let inherited = MemoryReports::new();
        inherited.reset(|| 123, || 10);
        for _ in 0..2 {
            inherited.sample(
                1,
                true,
                || 123,
                || (MemoryStats::default(), TimeStats::default()),
                |_, _, _, _| {},
            );
        }
        let parent_token = inherited.lifetime.load(Ordering::Relaxed);
        assert_eq!(inherited.sequence.load(Ordering::Relaxed), 2);
        assert_eq!(inherited.next_due.load(Ordering::Relaxed), 123 + PERIOD_NS);

        // Model the child's inherited static after fork repair. The same fake
        // time is still before the parent's deadline; the child is due now.
        inherited.reset(|| 123, || 11);
        let child_token = inherited.lifetime.load(Ordering::Relaxed);
        assert_ne!(child_token, 0);
        assert_ne!(child_token, parent_token);
        assert_eq!(inherited.sequence.load(Ordering::Relaxed), 0);
        assert_eq!(inherited.next_due.load(Ordering::Relaxed), 0);
        let mut identities = Vec::new();
        inherited.sample(
            1024,
            false,
            || 123,
            || (MemoryStats::default(), TimeStats::default()),
            |kind, _, _, c| {
                if kind == XI_REPORT_MEM {
                    identities.push(c);
                }
            },
        );
        assert_eq!(identities, vec![(u64::from(child_token) << 32) | 1; 98]);

        // Another lifetime with the same PID/clock still gets a fresh token.
        inherited.reset(|| 123, || 11);
        assert_ne!(inherited.lifetime.load(Ordering::Relaxed), child_token);
    }

    #[test]
    fn new_provider_failure_and_time_payloads_use_distinct_ids_and_one_identity() {
        let gate = MemoryReports::new();
        let mut memory = MemoryStats::default();
        memory.source_barrier_mode = SourceBarrierMode::Degraded;
        memory.source_barrier_failures = 7;
        memory.source_barrier_last_errno = Some(-22);
        memory.backend.code_regions = 3;
        memory.backend.code_provider_fallback = 1;
        memory.backend.code_first_failure_op = 1;
        memory.backend.code_first_failure_errno = 1;
        memory.backend.code_last_failure_op = 16;
        memory.backend.code_last_failure_errno = -5;
        memory.backend.code_bytes_committed = 4096;
        memory.backend.code_process_reservation_bytes = 0; // FreeBSD
        memory.cache.tier_bg_failed_descriptor_limit = 8;
        memory.cache.tier_bg_failed_code_space = 9;
        memory.cache.tier_bg_failed_other_backend = 10;
        memory.cache.tier_bg_interpreter_only = 11;
        memory.cache.tier_bg_interpreter_only_skipped = 12;
        let mut time = TimeStats::default();
        time.compiled_ns = 987;
        time.helpers.calls = 128;
        time.helpers.samples = 2;
        time.helpers.sample_ns = 42;
        time.exits.fault.count = 4;
        time.exits.fault.outside_ns = 25;
        time.tier_up_latency_count = 3;
        time.fetch_hits.calls = 330;
        time.fetch_hits.samples = 340;
        time.fetch_hits.sample_ns = 350;
        time.fetch_misses = 360;
        time.fetch_approval_ns = 370;
        time.fetch_lift_ns = 380;
        time.fetch_miss_approval_ns = 390;
        time.fetch_miss_lift_ns = 400;
        time.fetch_miss_other_ns = 410;
        let mut rows = Vec::new();
        gate.sample(
            1,
            true,
            || 0,
            || (memory, time),
            |k, a, b, c| rows.push((k, a, b, c)),
        );
        let identity = rows[0].3;
        assert_eq!(rows.len(), 139);
        assert!(rows.iter().all(|r| r.3 == identity));
        assert_eq!(
            rows[..98].iter().map(|r| r.1).collect::<Vec<_>>(),
            (1..=98).collect::<Vec<_>>()
        );
        assert!(rows[..98].iter().all(|r| r.0 == XI_REPORT_MEM));
        assert!(rows[98..].iter().all(|r| r.0 == XI_REPORT_TIME));
        for (kind, field, value) in [
            (XI_REPORT_MEM, XI_MEM_SOURCE_BARRIER_MODE, 1),
            (XI_REPORT_MEM, XI_MEM_SOURCE_BARRIER_FAILURES, 7),
            (
                XI_REPORT_MEM,
                XI_MEM_SOURCE_BARRIER_LAST_ERRNO,
                (-22i64) as u64,
            ),
            (XI_REPORT_MEM, XI_MEM_CODE_REGIONS, 3),
            (
                XI_REPORT_MEM,
                XI_MEM_CODE_PROVIDER_KIND,
                provider_kind(&memory.backend),
            ),
            (XI_REPORT_MEM, XI_MEM_CODE_PROVIDER_FALLBACK, 1),
            (XI_REPORT_MEM, XI_MEM_CODE_FIRST_FAILURE_OP, 1),
            (XI_REPORT_MEM, XI_MEM_CODE_FIRST_FAILURE_ERRNO, 1),
            (XI_REPORT_MEM, XI_MEM_CODE_LAST_FAILURE_OP, 16),
            (
                XI_REPORT_MEM,
                XI_MEM_CODE_LAST_FAILURE_ERRNO,
                (-5i64) as u64,
            ),
            (XI_REPORT_MEM, XI_MEM_CODE_BYTES_COMMITTED, 4096),
            (XI_REPORT_MEM, XI_MEM_TIER_BG_FAILED_DESCRIPTOR_LIMIT, 8),
            (XI_REPORT_MEM, XI_MEM_TIER_BG_FAILED_CODE_SPACE, 9),
            (XI_REPORT_MEM, XI_MEM_TIER_BG_FAILED_OTHER_BACKEND, 10),
            (XI_REPORT_MEM, XI_MEM_TIER_BG_INTERPRETER_ONLY, 11),
            (XI_REPORT_MEM, XI_MEM_TIER_BG_INTERPRETER_ONLY_SKIPPED, 12),
            (XI_REPORT_TIME, XI_TIME_FETCH_HITS_CALLS, 330),
            (XI_REPORT_TIME, XI_TIME_FETCH_HITS_SAMPLES, 340),
            (XI_REPORT_TIME, XI_TIME_FETCH_HITS_SAMPLE_NS, 350),
            (XI_REPORT_TIME, XI_TIME_FETCH_MISSES, 360),
            (XI_REPORT_TIME, XI_TIME_FETCH_APPROVAL_NS, 370),
            (XI_REPORT_TIME, XI_TIME_FETCH_LIFT_NS, 380),
            (XI_REPORT_TIME, XI_TIME_FETCH_MISS_APPROVAL_NS, 390),
            (XI_REPORT_TIME, XI_TIME_FETCH_MISS_LIFT_NS, 400),
            (XI_REPORT_TIME, XI_TIME_FETCH_MISS_OTHER_NS, 410),
            (XI_REPORT_TIME, XI_TIME_COMPILED_NS, 987),
            (XI_REPORT_TIME, XI_TIME_HELPERS_CALLS, 128),
            (XI_REPORT_TIME, XI_TIME_HELPERS_SAMPLES, 2),
            (XI_REPORT_TIME, XI_TIME_HELPERS_SAMPLE_NS, 42),
            (XI_REPORT_TIME, XI_TIME_EXIT_FAULT_COUNT, 4),
            (XI_REPORT_TIME, XI_TIME_EXIT_FAULT_OUTSIDE_NS, 25),
            (XI_REPORT_TIME, XI_TIME_TIER_UP_LATENCY_COUNT, 3),
        ] {
            assert!(rows.contains(&(kind, field, value, identity)));
        }
        assert_eq!(
            rows[98..].iter().map(|r| r.1).collect::<Vec<_>>(),
            (1..=41).collect::<Vec<_>>()
        );
    }

    #[test]
    fn automatic_provider_kind_distinguishes_startup_stages() {
        let mut s = x86jit_core::BackendMemoryStats::default();
        assert_eq!(provider_kind(&s), 0);
        s.code_regions = 2;
        let unix = cfg!(any(target_os = "freebsd", target_os = "linux"));
        let mac = cfg!(target_os = "macos");
        assert_eq!(
            provider_kind(&s),
            if unix {
                1
            } else if mac {
                4
            } else {
                0
            }
        );
        s.code_provider_fallback = 1;
        assert_eq!(
            provider_kind(&s),
            if unix {
                2
            } else if mac {
                3
            } else {
                0
            }
        );
        s.code_regions = 0;
        assert_eq!(provider_kind(&s), if mac { 3 } else { 0 });
        s.code_provider_fallback = 2;
        assert_eq!(provider_kind(&s), if unix { 3 } else { 0 });
    }

    #[test]
    fn observer_collects_real_failure_without_allocating_in_callback() {
        use x86jit_core::{Backend, CpuMode, MemConsistency, Reg};
        static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
        let jit = x86jit_cranelift::JitBackend::new();
        install_failure_observer(&jit, &COUNTS);
        // Deterministically fail allocation without exhausting host resources.
        jit.set_compile_limit(0);
        let mut vm = x86jit_core::Vm::new(x86jit_core::VmConfig::flat(0x2000));
        vm.map(
            0,
            0x2000,
            x86jit_core::Prot::RWX,
            x86jit_core::RegionKind::Ram,
        )
        .unwrap();
        vm.write_bytes(0x1000, &[0x90, 0xf4]).unwrap();
        let mut cpu = vm.new_vcpu();
        cpu.set_reg(Reg::Rip, 0x1000);
        cpu.run(&vm, None);
        let key = x86jit_core::cache::BlockKey::new(0x1000, CpuMode::Long64);
        let x86jit_core::CachedBlock::Interpreted(ir) = vm.cache.get(key).unwrap() else {
            panic!()
        };
        jit.materialize(&ir, MemConsistency::FullTso, None, 0);
        assert_eq!(COUNTS[1].load(Ordering::Relaxed), 1);
        // Other reasons use the same allocation-free aggregation callback.
        for reason in [
            x86jit_core::CompileFailureReason::DescriptorLimit,
            x86jit_core::CompileFailureReason::OtherBackendError,
            x86jit_core::CompileFailureReason::Unclassified,
        ] {
            let (_, events) = crate::sparse_alloc::allocator_events(|| failure(&COUNTS, reason));
            assert_eq!(events, 0);
        }
        assert_eq!(COUNTS.each_ref().map(|c| c.load(Ordering::Relaxed)), [1; 4]);
    }

    #[test]
    fn exhausted_sequence_does_not_wrap() {
        let gate = MemoryReports::new();
        gate.reset(|| 123, || 10);
        gate.sequence.store(u32::MAX, Ordering::Relaxed);
        gate.sample(
            1,
            true,
            || 123,
            || panic!("sequence exhausted"),
            |_, _, _, _| panic!(),
        );
        assert_eq!(gate.sequence.load(Ordering::Relaxed), u32::MAX);
    }
}
