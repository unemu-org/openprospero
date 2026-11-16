// SPDX-License-Identifier: BSD-2-Clause
//! Explicit test-only identity-VM configuration and diagnostic compile-lock snapshots.
use crate::c1_config::{Config, Mode, Ordering};
use crate::c1_metrics::{lock_payloads, LockSample};
use std::sync::{
    atomic::{AtomicU64, Ordering as AtomicOrdering},
    Arc, RwLock,
};
use x86jit_core::{
    ir::{IrBlock, IrRegion},
    vm::{TierUpFinished, TierUpRequest, TierUpSubmit},
    Backend, CachedBlock, MemConsistency, RegionCaps, Vcpu, Vm,
};
use x86jit_cranelift::{CompiledCodeKind, HostTarget, JitBackend, OptLevel};
use xi_abi::*;

pub fn config(flags: u32) -> Result<Option<Config>, &'static str> {
    if !start_flags_valid(flags & !(XI_START_RET_IRET | XI_START_SERVICE_WORD)) {
        return Err("invalid XI test flags");
    }
    if flags & XI_START_C1 == 0 {
        return Ok(None);
    }
    let config = Config {
        mode: if flags & XI_START_C1_REGION != 0 {
            Mode::R
        } else if flags & XI_START_C1_TIER != 0 {
            Mode::T
        } else if flags & XI_START_C1_SPEED != 0 {
            Mode::E1
        } else {
            Mode::E0
        },
        count: flags & XI_START_C1_COUNT != 0,
        observer: flags & XI_START_C1_OBSERVER != 0,
        primary: flags & XI_START_C1_DIAGNOSTIC == 0,
        ordering: Ordering::FullTso, // ARM job additionally requires HVF EnTSO.
    };
    config.plan()?;
    Ok(Some(config))
}

// Vm owns a trait object; Metrics retains the same concrete backend for snapshots.
struct SharedBackend(Arc<RwLock<Option<JitBackend>>>);
macro_rules! forward_backend {
    ($(fn $name:ident(&self $(, $arg:ident: $ty:ty)*) -> $ret:ty;)+) => {
        $(fn $name(&self $(, $arg: $ty)*) -> $ret {
            self.0.$name($($arg),*)
        })+
    };
}
macro_rules! forward_shared_backend {
    ($(fn $name:ident(&self $(, $arg:ident: $ty:ty)*) -> $ret:ty;)+) => {
        $(fn $name(&self $(, $arg: $ty)*) -> $ret {
            self.0.read().unwrap().as_ref().expect("live VM backend").$name($($arg),*)
        })+
    };
}
impl Backend for SharedBackend {
    fn shutdown(&mut self) -> Result<x86jit_core::ShutdownReport, x86jit_core::ShutdownError> {
        // Metrics owns only this slot after shutdown, never a live compiler.
        // Join and destroy the concrete backend before Vm drops cache/memory.
        match self.0.write().unwrap_or_else(|e| e.into_inner()).take() {
            Some(mut backend) => backend.shutdown(),
            None => Ok(Default::default()),
        }
    }
    forward_shared_backend! {
        fn memory_stats(&self) -> x86jit_core::BackendMemoryStats;
        fn time_stats(&self) -> x86jit_core::BackendTimeStats;
        fn set_time_accounting(&self, enabled: bool) -> ();
        fn code_space_exhausted(&self) -> bool;
        fn register_dispatch_word(&self, word: &Arc<AtomicU64>) -> ();
        fn materialize(&self, ir: &IrBlock, consistency: MemConsistency, mmio: Option<(u64, u64)>, guest_base: u64) -> CachedBlock;
        fn materialize_with_split_stores(&self, ir: &IrBlock, consistency: MemConsistency, mmio: Option<(u64, u64)>, guest_base: u64, mxcsr_mode: u32, precise_split_stores: bool) -> CachedBlock;
        fn materialize_region_with_split_stores(&self, region: &IrRegion, consistency: MemConsistency, mmio: Option<(u64, u64)>, guest_base: u64, mxcsr_mode: u32, precise_split_stores: bool) -> CachedBlock;
        fn materialize_with_mxcsr(&self, ir: &IrBlock, consistency: MemConsistency, mmio: Option<(u64, u64)>, guest_base: u64, mxcsr_mode: u32) -> CachedBlock;
        fn materialize_region(&self, region: &IrRegion, consistency: MemConsistency, mmio: Option<(u64, u64)>, guest_base: u64) -> CachedBlock;
        fn materialize_region_with_mxcsr(&self, region: &IrRegion, consistency: MemConsistency, mmio: Option<(u64, u64)>, guest_base: u64, mxcsr_mode: u32) -> CachedBlock;
        fn region_caps(&self) -> Option<RegionCaps>;
        fn invalidate_links(&self) -> ();
        fn tier_up_async(&self, req: TierUpRequest) -> TierUpSubmit;
        fn tier_up_async_with_fetch_permit(&self, req: TierUpRequest, permit: x86jit_core::FetchPermit) -> TierUpSubmit;
        fn tier_up_finished(&self) -> Vec<TierUpFinished>;
        fn compile_ns(&self) -> u64;
        fn set_tiering(&self, tiered: bool) -> ();
        fn codegen_description(&self) -> String;
        fn helper_calls(&self) -> Vec<(&'static str, u64)>;
    }
}

// Test profile only. The shared production VM cannot be mutably forced after
// thread publication. Compile later single-block fallbacks as real regions too;
// normal cache spans, fetch validation and invalidation still own publication.
pub const M3_REGION_CAPS: RegionCaps = RegionCaps {
    max_blocks: 16,
    max_icount: 256,
};
struct TestRegionBackend(JitBackend);
struct TestProductsBackend(Box<dyn Backend>, crate::m3_compile::Driver);
impl Backend for TestProductsBackend {
    fn shutdown(&mut self) -> Result<x86jit_core::ShutdownReport, x86jit_core::ShutdownError> {
        self.1.shutdown(self.0.as_mut())
    }
    fn tier_up_async(&self, req: TierUpRequest) -> TierUpSubmit {
        self.1.warm(self.0.as_ref());
        self.0.tier_up_async(req)
    }
    fn tier_up_async_with_fetch_permit(
        &self,
        req: TierUpRequest,
        permit: x86jit_core::FetchPermit,
    ) -> TierUpSubmit {
        self.1.warm(self.0.as_ref());
        self.0.tier_up_async_with_fetch_permit(req, permit)
    }
    fn materialize(
        &self,
        ir: &IrBlock,
        c: MemConsistency,
        mmio: Option<(u64, u64)>,
        base: u64,
    ) -> CachedBlock {
        self.1.warm(self.0.as_ref());
        self.0.materialize(ir, c, mmio, base)
    }
    fn materialize_with_split_stores(
        &self,
        ir: &IrBlock,
        c: MemConsistency,
        mmio: Option<(u64, u64)>,
        base: u64,
        mxcsr: u32,
        precise: bool,
    ) -> CachedBlock {
        self.1.warm(self.0.as_ref());
        self.0
            .materialize_with_split_stores(ir, c, mmio, base, mxcsr, precise)
    }
    fn materialize_region_with_split_stores(
        &self,
        ir: &IrRegion,
        c: MemConsistency,
        mmio: Option<(u64, u64)>,
        base: u64,
        mxcsr: u32,
        precise: bool,
    ) -> CachedBlock {
        self.1.warm(self.0.as_ref());
        self.0
            .materialize_region_with_split_stores(ir, c, mmio, base, mxcsr, precise)
    }
    forward_backend! {
        fn memory_stats(&self) -> x86jit_core::BackendMemoryStats;
        fn time_stats(&self) -> x86jit_core::BackendTimeStats;
        fn set_time_accounting(&self, enabled: bool) -> ();
        fn code_space_exhausted(&self) -> bool;
        fn register_dispatch_word(&self, word: &Arc<AtomicU64>) -> ();
        fn region_caps(&self) -> Option<RegionCaps>;
        fn invalidate_links(&self) -> ();
        fn tier_up_finished(&self) -> Vec<TierUpFinished>;
        fn set_tiering(&self, tiered: bool) -> ();
    }
}
impl Backend for TestRegionBackend {
    fn shutdown(&mut self) -> Result<x86jit_core::ShutdownReport, x86jit_core::ShutdownError> {
        self.0.shutdown()
    }
    fn materialize(
        &self,
        ir: &IrBlock,
        c: MemConsistency,
        mmio: Option<(u64, u64)>,
        base: u64,
    ) -> CachedBlock {
        self.materialize_with_split_stores(ir, c, mmio, base, 0x1f80, true)
    }
    fn materialize_with_split_stores(
        &self,
        ir: &IrBlock,
        c: MemConsistency,
        mmio: Option<(u64, u64)>,
        base: u64,
        mxcsr: u32,
        precise: bool,
    ) -> CachedBlock {
        self.0.materialize_region_with_split_stores(
            &IrRegion {
                entry: ir.guest_start,
                blocks: vec![ir.clone()],
                has_loop: false,
            },
            c,
            mmio,
            base,
            mxcsr,
            precise,
        )
    }
    forward_backend! {
        fn memory_stats(&self) -> x86jit_core::BackendMemoryStats;
        fn time_stats(&self) -> x86jit_core::BackendTimeStats;
        fn set_time_accounting(&self, enabled: bool) -> ();
        fn materialize_region_with_split_stores(&self, region: &IrRegion, consistency: MemConsistency, mmio: Option<(u64,u64)>, guest_base: u64, mxcsr_mode: u32, precise_split_stores: bool) -> CachedBlock;
        fn region_caps(&self) -> Option<RegionCaps>;
        fn invalidate_links(&self) -> ();
        fn register_dispatch_word(&self, word: &Arc<AtomicU64>) -> ();
        fn code_space_exhausted(&self) -> bool;
        fn tier_up_async(&self, req: TierUpRequest) -> TierUpSubmit;
        fn tier_up_async_with_fetch_permit(&self, req: TierUpRequest, permit: x86jit_core::FetchPermit) -> TierUpSubmit;
        fn tier_up_finished(&self) -> Vec<TierUpFinished>;
    }
}

pub struct Metrics {
    config: Config,
    backend: Arc<RwLock<Option<JitBackend>>>,
    counters: Arc<ObserverCounters>,
}

#[derive(Default)]
struct ObserverCounters {
    blocks: AtomicU64,
    regions: AtomicU64,
    bytes: AtomicU64,
}

pub fn backend(flags: u32) -> Result<(Box<dyn Backend>, Option<Arc<Metrics>>), &'static str> {
    if !start_flags_valid(flags & !(XI_START_RET_IRET | XI_START_SERVICE_WORD)) {
        return Err("invalid XI test flags");
    }
    // 00400e9 probes aliases -> anonymous W^X -> system at first module build.
    // FreeBSD XI refuses shm_open descriptors; keep automatic selection so the
    // no-fd fallback and its original EPERM remain visible in memory reports.
    crate::m3_witness::enable(flags);
    if flags & XI_START_M3_INTERPRETER != 0 {
        return Ok((Box::new(x86jit_core::InterpreterBackend), None));
    }
    if flags & XI_START_M3_REGION != 0 {
        let mut jit =
            JitBackend::with_options(Some(M3_REGION_CAPS), HostTarget::Native, OptLevel::None);
        jit.set_worker_spawner(crate::worker::spawn);
        crate::memory_report::observe_failures(&jit);
        jit.set_compiled_code_observer(crate::m3_witness::compiled_unit);
        let driver = crate::m3_compile::Driver::install(&mut jit, flags);
        let backend: Box<dyn Backend> = Box::new(TestRegionBackend(jit));
        return Ok((
            match driver {
                Some(driver) => Box::new(TestProductsBackend(backend, driver)),
                None => backend,
            },
            None,
        ));
    }
    let Some(config) = config(flags)? else {
        let mut jit = JitBackend::new();
        jit.set_worker_spawner(crate::worker::spawn);
        crate::memory_report::observe_failures(&jit);
        if flags & XI_START_M3_WITNESS != 0 {
            jit.set_compiled_code_observer(crate::m3_witness::compiled_unit);
        }
        let driver = crate::m3_compile::Driver::install(&mut jit, flags);
        let backend: Box<dyn Backend> = Box::new(jit);
        return Ok((
            match driver {
                Some(driver) => Box::new(TestProductsBackend(backend, driver)),
                None => backend,
            },
            None,
        ));
    };
    let plan = config.plan()?;
    let mut backend = JitBackend::with_options(
        plan.regions.then_some(RegionCaps {
            max_blocks: plan.region_max_blocks as usize,
            max_icount: plan.region_max_instructions,
        }),
        HostTarget::Native,
        if plan.optimize {
            OptLevel::Speed
        } else {
            OptLevel::None
        },
    );
    backend.set_worker_spawner(crate::worker::spawn);
    crate::memory_report::observe_failures(&backend);
    if config.count {
        backend.enable_icount();
    }
    // Lock telemetry is diagnostic-only, independent of observer/count switches.
    backend.set_lock_telemetry(!config.primary);
    if config.primary {
        return Ok((Box::new(backend), None));
    }
    let counters = Arc::new(ObserverCounters::default());
    let output = Arc::clone(&counters);
    if config.observer {
        backend.set_compiled_code_observer(move |code| {
            match code.kind {
                CompiledCodeKind::Block => &output.blocks,
                CompiledCodeKind::Region => &output.regions,
            }
            .fetch_add(1, AtomicOrdering::Relaxed);
            output
                .bytes
                .fetch_add(u64::from(code.host_len), AtomicOrdering::Relaxed);
        });
    }
    let backend = Arc::new(RwLock::new(Some(backend)));
    let metrics = Arc::new(Metrics {
        config,
        backend: Arc::clone(&backend),
        counters,
    });
    Ok((Box::new(SharedBackend(backend)), Some(metrics)))
}

pub fn configure(vm: &mut Vm, flags: u32) {
    if flags & XI_START_TIME_ACCOUNTING != 0 {
        vm.set_time_accounting(true);
    }
    vm.set_precise_split_stores(true);
    vm.set_x87_pointer_model(x86jit_core::X87PointerModel::Amd);
    crate::m3_witness::configure_compile_hold(vm, flags);
    if flags & XI_START_TIER_BG != 0 {
        let k = (flags & XI_START_TIER_LOG2_MASK) >> XI_START_TIER_LOG2_SHIFT;
        vm.set_tier_up_after(Some(1 << k));
        vm.set_tier_up_background(true);
        vm.set_tier_up_region_after(None);
    }
    if flags & (XI_START_M3_WITNESS | XI_START_M3_BACKGROUND)
        == XI_START_M3_WITNESS | XI_START_M3_BACKGROUND
    {
        vm.set_tier_up_after(Some(1));
        vm.set_tier_up_background(true);
    }
    if let Some(config) = config(flags).expect("validated XI flags") {
        let plan = config.plan().unwrap();
        vm.set_tier_up_after(plan.threshold);
        vm.set_tier_up_background(plan.background);
        vm.set_tier_up_region_after(None);
    }
}

// Plain arm64 HVF supplies no hardware TSO. FullTso is required for both
// compiled code and interpreter/helper/replay accesses (upstream 287061e).
// The restricted child::step has its own ordering limits; see the pin note.
// Separate from Metrics so primary runs need no metrics allocation.
pub fn consistency() -> MemConsistency {
    MemConsistency::FullTso
}

impl Metrics {
    /// One thread emits header, shared compile snapshot and JIT tuple in order.
    /// Shared observer counters and compile ns are NOT an atomic joint sample.
    pub fn reports(
        &self,
        vm: &Vm,
        vcpu: &Vcpu,
        phase: u64,
        calls: u64,
    ) -> Vec<(u32, u64, u64, u64)> {
        let measured = |counter: &AtomicU64| {
            if self.config.observer {
                counter.load(AtomicOrdering::Relaxed)
            } else {
                XI_C1_UNMEASURED
            }
        };
        let blocks = measured(&self.counters.blocks);
        let regions = measured(&self.counters.regions);
        let units = if self.config.observer {
            blocks.checked_add(regions).unwrap_or(XI_C1_UNMEASURED)
        } else {
            XI_C1_UNMEASURED
        };
        let mut reports = vec![
            (
                XI_REPORT_C1_PHASE,
                u64::from(XI_C1_REPORT_VERSION),
                phase,
                calls,
            ),
            (
                XI_REPORT_C1_COMPILE,
                vm.backend.compile_ns(),
                blocks,
                regions,
            ),
            (
                XI_REPORT_JIT,
                units,
                measured(&self.counters.bytes),
                if self.config.count {
                    vcpu.executed_instructions()
                } else {
                    XI_C1_UNMEASURED
                },
            ),
        ];
        if phase == 4 {
            let snapshot = self
                .backend
                .read()
                .unwrap()
                .as_ref()
                .expect("live VM backend")
                .lock_telemetry();
            let entries = [
                snapshot.compile_serial,
                snapshot.default_module,
                snapshot.nondefault_module,
            ]
            .map(|entry| LockSample {
                acquisitions: entry.acquisitions,
                total_hold_ns: entry.total_hold_ns,
                max_hold_ns: entry.max_hold_ns,
                total_wait_ns: entry.total_wait_ns,
                max_wait_ns: entry.max_wait_ns,
                hold_histogram: entry.hold_histogram,
                wait_histogram: entry.wait_histogram,
            });
            reports.extend(
                lock_payloads(&entries)
                    .into_iter()
                    .map(|(a, b, c)| (XI_REPORT_C1_LOCK, a, b, c)),
            );
        }
        reports
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x86jit_core::{Exit, MemoryModel, Prot, Reg, RegionKind, VmConfig};

    #[test]
    fn detailed_timing_is_opt_in_and_wrappers_forward_it() {
        // Plain, diagnostic SharedBackend, forced-region wrapper, and products wrapper.
        for profile in [
            0,
            XI_START_C1 | XI_START_C1_DIAGNOSTIC,
            XI_START_M3_WITNESS | XI_START_M3_REGION,
            XI_START_M3_WITNESS | XI_START_M3_BACKGROUND,
        ] {
            for enabled in [false, true] {
                let flags = profile | if enabled { XI_START_TIME_ACCOUNTING } else { 0 };
                let (backend, _) = backend(flags).unwrap();
                let mut vm = Vm::with_backend(VmConfig::flat(0x2000), backend);
                configure(&mut vm, flags);
                vm.map(0, 0x2000, Prot::RWX, RegionKind::Ram).unwrap();
                vm.write_bytes(0x1000, &[0x90, 0xf4]).unwrap();
                let mut cpu = vm.new_vcpu();
                for _ in 0..3 {
                    cpu.set_reg(Reg::Rip, 0x1000);
                    assert!(matches!(cpu.run(&vm, None), Exit::Hlt));
                }
                let stats = vm.time_stats();
                assert_eq!(stats.exits.hlt.count, 3);
                assert!(stats.block_lookups > 0);
                if !enabled {
                    assert_eq!(
                        stats.interpreter_ns
                            + stats.compiled_ns
                            + stats.foreground_compile_ns
                            + stats.background_compile_ns,
                        0
                    );
                    assert_eq!(stats.fetch_translate.samples, 0);
                } else {
                    assert!(stats.interpreter_ns + stats.compiled_ns > 0);
                    assert!(stats.fetch_translate.samples > 0);
                }
                // Worker lifetime must end before VM/cache disposal.
                drop(cpu);
                vm.shutdown().unwrap();
            }
        }
    }

    #[test]
    fn production_background_threshold_controls_vm_dispatch() {
        struct Probe(Arc<AtomicU64>);
        impl Backend for Probe {
            fn materialize(
                &self,
                _: &IrBlock,
                _: MemConsistency,
                _: Option<(u64, u64)>,
                _: u64,
            ) -> CachedBlock {
                panic!("production tier-up must never compile in the foreground");
            }
            fn tier_up_async(&self, req: TierUpRequest) -> TierUpSubmit {
                assert!(matches!(req.unit, x86jit_core::TierUpUnit::Block(_)));
                self.0.fetch_add(1, AtomicOrdering::Relaxed);
                TierUpSubmit::Queued
            }
        }
        for k in [0, 1, 4, 15] {
            let flags = XI_START_TIER_BG | (k << XI_START_TIER_LOG2_SHIFT);
            let submitted = Arc::new(AtomicU64::new(0));
            let mut vm = Vm::with_backend(
                VmConfig::flat(0x2000),
                Box::new(Probe(Arc::clone(&submitted))),
            );
            configure(&mut vm, flags | XI_START_SERVICE_WORD | XI_START_RET_IRET);
            vm.map(0, 0x2000, Prot::RWX, RegionKind::Ram).unwrap();
            vm.write_bytes(0x1000, &[0x90, 0xf4]).unwrap();
            let mut vcpu = vm.new_vcpu();
            for run in 0..=(1 << k) {
                vcpu.set_reg(Reg::Rip, 0x1000);
                assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
                assert_eq!(
                    submitted.load(AtomicOrdering::Relaxed),
                    u64::from(run >= (1 << k)),
                    "k={k} run={run}"
                );
            }
            let (backend, metrics) = backend(flags).unwrap();
            assert!(backend.region_caps().is_none());
            assert!(metrics.is_none());
        }
    }

    #[test]
    fn m3_interpreter_is_exclusive_and_block_is_eager() {
        use x86jit_core::{cache::BlockKey, CachedBlock, CpuMode};
        assert_eq!(consistency(), MemConsistency::FullTso);
        for (flags, interpreted) in [
            ((XI_START_M3_WITNESS | XI_START_M3_INTERPRETER), true),
            (XI_START_M3_WITNESS, false),
        ] {
            let (backend, metrics) = backend(flags).unwrap();
            assert!(metrics.is_none());
            let mut vm = Vm::with_backend(
                VmConfig {
                    memory_model: MemoryModel::Flat { size: 0x2000 },
                    consistency: consistency(),
                },
                backend,
            );
            configure(&mut vm, flags);
            vm.map(0, 0x2000, Prot::RWX, RegionKind::Ram).unwrap();
            vm.write_bytes(0x1000, &[0x90, 0xf4]).unwrap();
            let mut vcpu = vm.new_vcpu();
            vcpu.set_reg(Reg::Rip, 0x1000);
            assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
            let block = vm
                .cache
                .get(BlockKey::new(0x1000, CpuMode::Long64))
                .unwrap();
            assert_eq!(matches!(block, CachedBlock::Interpreted(_)), interpreted);
        }
    }

    #[test]
    fn precise_policy_survives_wrappers_and_region_invalidation() {
        use x86jit_core::{FaultPath, Knowledge};
        for flags in [
            XI_START_M3_WITNESS,
            XI_START_M3_WITNESS | XI_START_M3_REGION,
            XI_START_C1 | XI_START_C1_DIAGNOSTIC | XI_START_PUBLISH_FP,
        ] {
            let (backend, _) = backend(flags).unwrap();
            let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
            configure(&mut vm, flags);
            assert!(vm.precise_split_stores());
            vm.map(0x1000, 0x2000, Prot::RWX, RegionKind::Ram).unwrap();
            vm.write_bytes(0x1000, &[0x0f, 0x0b]).unwrap(); // own UD2
            let mut vcpu = vm.new_vcpu();
            if flags & XI_START_M3_REGION != 0 {
                vm.test_support_force_region(0x1000, M3_REGION_CAPS, vcpu.cpu.mxcsr)
                    .unwrap();
            }
            for entry in [0x1000, 0x2000] {
                // Later fixture code exercises the shared VM's single-block
                // fallback too, after invalidation of the initially forced unit.
                if entry == 0x2000 {
                    vm.write_bytes(entry, &[0x0f, 0x0b]).unwrap();
                    vm.cache
                        .invalidate_overlapping(0x1000, 0x2000, || vm.mem.clear_all_code_pages());
                }
                vcpu.set_reg(Reg::Rip, entry);
                let exit = vcpu.run(&vm, None);
                let memory = vm.memory_stats();
                assert!(memory.backend.compiled_units_live > 0);
                assert!(memory.backend.code_bytes_reserved >= memory.backend.code_bytes_emitted);
                let metadata = exit.fault_metadata().unwrap();
                assert_eq!(metadata.instruction_rip(), Knowledge::Known(entry));
                if flags & XI_START_M3_REGION != 0 {
                    assert!(
                        matches!(metadata.path(), FaultPath::Region { entry_rip, .. } if entry_rip == entry)
                    );
                } else {
                    assert!(matches!(metadata.path(), FaultPath::CompiledBlock { .. }));
                }
                let reports = crate::m3_witness::fault_path_reports(&exit).unwrap();
                assert_eq!(reports[0], (XI_REPORT_M3_PATH_SITE, entry, 0, 0));
                assert_eq!(
                    reports[1].1,
                    if flags & XI_START_M3_REGION != 0 {
                        3
                    } else {
                        2
                    }
                );
            }
        }
        assert!(!start_flags_valid(
            XI_START_M3_WITNESS | XI_START_M3_REGION | XI_START_M3_INTERPRETER
        ));
        assert!(!start_flags_valid(XI_START_M3_REGION));
    }

    #[test]
    fn vm_shutdown_destroys_shared_backend_while_metrics_remains_owned() {
        let (backend, metrics) = backend(XI_START_C1 | XI_START_C1_DIAGNOSTIC).unwrap();
        let metrics = metrics.unwrap();
        let vm = Vm::with_backend(VmConfig::flat(0x2000), backend);
        assert!(metrics.backend.read().unwrap().is_some());
        assert_eq!(
            vm.shutdown().unwrap(),
            x86jit_core::ShutdownReport::default()
        );
        assert!(metrics.backend.read().unwrap().is_none());
    }

    #[test]
    fn lock_telemetry_is_diagnostic_only_and_reports_completed_backend_samples() {
        for flags in [0, XI_START_PUBLISH_FP, XI_START_C1 | XI_START_PUBLISH_FP] {
            assert!(backend(flags).unwrap().1.is_none());
        }
        for observer in [0, XI_START_C1_OBSERVER] {
            let (backend, metrics) =
                backend(XI_START_C1 | XI_START_C1_DIAGNOSTIC | observer).unwrap();
            let metrics = metrics.unwrap();
            let weak_backend = Arc::downgrade(&metrics.backend);
            let mut vm = Vm::with_backend(
                VmConfig {
                    memory_model: MemoryModel::Flat { size: 0x2000 },
                    consistency: consistency(),
                },
                backend,
            );
            vm.map(0, 0x2000, Prot::RWX, RegionKind::Ram).unwrap();
            let mut vcpu = vm.new_vcpu();
            let empty = metrics.reports(&vm, &vcpu, 4, 1);
            assert_eq!(empty.len(), 109);
            assert_eq!(empty[3], (XI_REPORT_C1_LOCK, 0, 1, 1));
            assert_eq!(metrics.reports(&vm, &vcpu, 1, 1).len(), 3);

            // Own code exercises the same concrete backend retained by Metrics.
            vm.write_bytes(0x1000, &[0x90, 0xf4]).unwrap(); // nop; hlt
            vcpu.set_reg(Reg::Rip, 0x1000);
            assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
            let snapshot = metrics
                .backend
                .read()
                .unwrap()
                .as_ref()
                .unwrap()
                .lock_telemetry();
            assert!(snapshot.compile_serial.acquisitions > 0);
            assert!(snapshot.default_module.acquisitions > 0);
            let rows = metrics.reports(&vm, &vcpu, 4, 5);
            assert_eq!(rows[3], (XI_REPORT_C1_LOCK, 0, 1, 0));
            assert_eq!(rows[4].2, snapshot.compile_serial.acquisitions);
            assert_eq!(rows[5].2, snapshot.compile_serial.total_hold_ns);
            assert_eq!(rows[5].3, snapshot.compile_serial.total_wait_ns);
            // Invalidation also records module access, including the unbuilt one.
            vm.backend.invalidate_links();
            assert!(
                metrics
                    .backend
                    .read()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .lock_telemetry()
                    .nondefault_module
                    .acquisitions
                    > 0
            );
            drop(vcpu);
            drop(vm);
            drop(metrics);
            assert!(
                weak_backend.upgrade().is_none(),
                "observer must not retain Metrics/backend in a cycle"
            );
        }
    }

    #[test]
    fn flags_match_portable_plans() {
        assert!(config(0).unwrap().is_none());
        for (bits, mode) in [(0, Mode::E0), (16, Mode::E1), (48, Mode::T), (112, Mode::R)] {
            let c = config(8 | 4 | bits | XI_START_RET_IRET | XI_START_SERVICE_WORD)
                .unwrap()
                .unwrap();
            assert_eq!(c.mode, mode);
            assert!(c.primary && !c.count && !c.observer);
        }
        for flags in [8, 8 | 4 | 128, 8 | 4 | 64, 8 | 2 | 512] {
            assert!(config(flags).is_err());
        }
    }
}
