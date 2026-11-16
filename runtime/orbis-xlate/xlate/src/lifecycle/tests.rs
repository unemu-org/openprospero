// SPDX-License-Identifier: BSD-2-Clause
//! Host-only ownership/ordering models. They do not witness FreeBSD libthr,
//! FreeBSD scheduling or live acceptance. Adapter tests exercise pinned APIs.
use super::adapter::{JoinReport, RuntimeAdapter, Unavailable};
use super::transaction::{self, Host, Side};
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use x86jit_core::{CpuidOverrides, InterpreterBackend, Prot, Reg, RegionKind, VmConfig};
use xi_abi::*;

#[test]
fn mapping_provenance_and_inflight_calls_survive_parent_engine_rebuild() {
    use crate::coherence::Invalidation;
    let process = Process::new(generation());
    let args = [0x4000, 0x4000, 3, 0x1012, u64::MAX, 0];
    // The mapping starts on one engine generation and returns on another.
    let call = process.mapping_begin(477, args);
    process.close();
    process.dispose(&mut adapter::Pinned4995c39).unwrap();
    process
        .rebuild(generation(), &mut adapter::Pinned4995c39)
        .unwrap();
    process.reopen();
    assert_eq!(
        process.mapping_complete(477, args, 0x4000, false, call),
        Invalidation::Range(0x4000, 0x8000, false) // untouched startup backing is private
    );
    let protect = [0x4000, 1, 1, 0, 0, 0];
    // A peer uses the same process-owned provenance, independent of fetch state.
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let call = process.mapping_begin(74, protect);
                assert_eq!(
                    process.mapping_complete(74, protect, 0, false, call),
                    Invalidation::Range(0x4000, 0x8000, false)
                );
            })
            .join()
            .unwrap();
    });
    let shared = [0x4000, 0x4000, 5, 0x11, 3, 0];
    let call = process.mapping_begin(477, shared);
    process.mapping_complete(477, shared, 0x4000, false, call);
    let call = process.mapping_begin(74, protect);
    assert_eq!(
        process.mapping_complete(74, protect, 0, false, call),
        Invalidation::Full(crate::coherence::FullReason::SharedMapping)
    );
}

#[test]
fn copying_child_discards_sibling_mapping_calls_and_starts_with_unknown_provenance() {
    use crate::coherence::Invalidation;
    let (process, slots, dropped) = populated(2);
    let args = [0x4000, 0x4000, 3, 0x1012, u64::MAX, 0];
    let call = process.mapping_begin(477, args);
    process.mapping_complete(477, args, 0x4000, false, call);
    process.mapping_begin(477, args); // absent sibling call in copying child
    process.close();
    process.dispose(&mut adapter::Pinned4995c39).unwrap();
    process.child_survivor(slots[0], 501, resources(&dropped));
    process
        .rebuild(generation(), &mut adapter::Pinned4995c39)
        .unwrap();
    process.reopen();
    let protect = [0x4000, 1, 1, 0, 0, 0];
    let call = process.mapping_begin(74, protect);
    assert_eq!(
        process.mapping_complete(74, protect, 0, false, call),
        Invalidation::Full(crate::coherence::FullReason::UnknownMapping)
    );
    // No vanished sibling remains active: a fresh private map proves privacy.
    let call = process.mapping_begin(477, args);
    process.mapping_complete(477, args, 0x4000, false, call);
    let call = process.mapping_begin(74, protect);
    assert_eq!(
        process.mapping_complete(74, protect, 0, false, call),
        Invalidation::Range(0x4000, 0x8000, false)
    );
}

#[test]
fn copying_child_inherits_clear_and_set_exec_history_and_exec_reclassifies() {
    use crate::coherence::Invalidation;
    use x86jit_core::FetchVerdict;
    for executable in [false, true] {
        let (process, slots, dropped) = populated(1);
        let args = [0x4000, 0x4000, if executable { 5 } else { 3 }, 1, 9, 0];
        let call = process.mapping_begin(477, args);
        process.mapping_complete(477, args, 0x4000, false, call);
        assert_eq!(process.shared_exec_ever(), executable);
        process.close();
        process.dispose(&mut adapter::Pinned4995c39).unwrap();
        process.child_survivor(slots[0], 501, resources(&dropped));
        process
            .rebuild(generation(), &mut adapter::Pinned4995c39)
            .unwrap();
        process.reopen();
        assert_eq!(process.shared_exec_ever(), executable);
        let call = process.mapping_begin(480, [0; 6]);
        assert_eq!(
            process.mapping_complete(480, [0; 6], 0, false, call),
            if executable {
                Invalidation::Full(crate::coherence::FullReason::Ftruncate)
            } else {
                Invalidation::None
            }
        );
        // Denials are not executable exposure, even on shared backing.
        process.query_fetch(0x4000, |_| FetchVerdict::DenyProtection);
        assert_eq!(process.shared_exec_ever(), executable);
        process.query_fetch(0x4000, |_| FetchVerdict::Allow);
        assert!(process.shared_exec_ever());
        // Guest exec replaces the native image, including Process::new.
        let new_image = Process::new(generation());
        assert!(!new_image.shared_exec_ever());
    }
}

#[test]
fn fetch_tracker_approval_of_unknown_memory_latches_and_mutation_window_fails_closed() {
    use x86jit_core::{Exit, FetchVerdict};
    let process = Arc::new(Process::new(generation()));
    // Supply an explicit unknown interval with a clear history latch to
    // isolate approval classification from history-loss fallbacks.
    process.lock().mappings = crate::coherence::Mappings::unknown_fetch_fixture();
    let mut vm = Vm::with_backend(VmConfig::flat(0x4000), Box::new(InterpreterBackend));
    vm.map(0x1000, 0x1000, Prot::RWX, RegionKind::Ram).unwrap();
    vm.write_bytes(0x1000, &[0xf4]).unwrap();
    let observed = Arc::clone(&process);
    let pages = FetchPages::install(&mut vm, move |page| {
        observed.query_fetch(page, |_| FetchVerdict::Allow)
    });
    let mut cpu = vm.new_vcpu();
    cpu.set_reg(Reg::Rip, 0x1000);
    assert!(matches!(cpu.run(&vm, None), Exit::Hlt));
    assert!(process.shared_exec_ever());
    assert_eq!(pages.child_code_pages(), [0x1000]);
    let call = process.mapping_begin(480, [0; 6]);
    assert_eq!(
        process.mapping_complete(480, [0; 6], 0, false, call),
        crate::coherence::Invalidation::Full(crate::coherence::FullReason::Ftruncate)
    );
    pages.invalidate(&vm);
    assert!(process.shared_exec_ever());
    let process = Process::new(generation());
    process.mapping_begin(477, [0, 0x4000, 3, 1, 9, 0]);
    process.query_fetch(0x1000, |_| FetchVerdict::Allow);
    assert!(process.shared_exec_ever());
}

#[test]
fn native_shared_startup_classification_latches_the_new_image() {
    let process = Process::new(generation());
    assert!(!process.shared_exec_ever());
    process.startup_shared_code();
    assert!(process.shared_exec_ever());
}

#[test]
fn live_profile_driver_binds_three_real_products_to_consuming_shutdown() {
    for mode in [0, XI_START_M3_REGION, XI_START_M3_BACKGROUND] {
        let flags = XI_START_M3_WITNESS | XI_START_M3_COMPILE_HOLD | XI_START_SERVICE_WORD | mode;
        let (backend, metrics) = crate::c1_embed::backend(flags).unwrap();
        let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
        crate::c1_embed::configure(&mut vm, flags);
        vm.map(0x1000, 4096, Prot::RWX, RegionKind::Ram).unwrap();
        vm.write_bytes(0x1000, &[0xeb, 0xfe]).unwrap();
        let mut cpu = vm.new_vcpu();
        cpu.set_reg(Reg::Rip, 0x1000);
        assert!(matches!(
            cpu.run(&vm, Some(64)),
            x86jit_core::Exit::BudgetExhausted
        ));
        drop(cpu);
        let fetch = FetchPages::install(&mut vm, |_| x86jit_core::FetchVerdict::Allow);
        let process = Process::new(Generation {
            vm: Arc::new(vm),
            fetch,
            metrics,
        });
        process.close();
        let (report, rows) =
            witness::capture(|| process.dispose(&mut adapter::Pinned4995c39).unwrap());
        assert_eq!(
            (
                report.workers_joined,
                report.jobs_cancelled,
                report.outstanding_handles
            ),
            (1, 1, 0)
        );
        let product = rows
            .iter()
            .position(|r| *r == (witness::PRODUCTS, 0, 0, 7))
            .unwrap();
        for stage in [
            witness::SHUTDOWN_WORKERS,
            witness::SHUTDOWN_CANCELLED,
            witness::SHUTDOWN_HANDLES,
            witness::DISPOSED,
        ] {
            assert!(rows.iter().position(|r| r.0 == stage).unwrap() > product);
        }
        assert!(process.is_disposed());
    }
    // No profile means no synthetic jobs and no worker spawned by teardown.
    let (backend, metrics) = crate::c1_embed::backend(0).unwrap();
    let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
    let fetch = FetchPages::install(&mut vm, |_| x86jit_core::FetchVerdict::Allow);
    let process = Process::new(Generation {
        vm: Arc::new(vm),
        fetch,
        metrics,
    });
    process.close();
    let (report, rows) = witness::capture(|| process.dispose(&mut adapter::Pinned4995c39).unwrap());
    assert_eq!(report, JoinReport::default());
    assert!(!rows.iter().any(|r| r.0 == witness::PRODUCTS));
}

#[test]
fn pinned_disposal_cancels_queued_joins_inflight_and_drops_completed_products() {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    use x86jit_core::vm::{TierUpRequest, TierUpSubmit, TierUpUnit};
    use x86jit_core::{CpuMode, MemConsistency};
    use x86jit_cranelift::JitBackend;
    const TIMEOUT: Duration = Duration::from_secs(5);
    // Actual authored compiler input. This test does not certify a live guest
    // product phase at BEGIN: H still needs that per-cell rendezvous/evidence.
    let code = [0xb8, 42, 0, 0, 0, 0xeb, 0xf9];
    for phase in ["queued", "inflight", "completed"] {
        let mut backend = JitBackend::new();
        let handle = backend.tier_up_handle();
        let pause = (phase == "queued").then(|| handle.pause_compiler());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        if phase == "inflight" {
            let release_rx = Mutex::new(release_rx);
            backend.set_compiled_code_observer(move |_| {
                entered_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv_timeout(TIMEOUT).unwrap();
            });
        }
        let mut vm = Vm::with_backend(VmConfig::flat(0x8000), Box::new(backend));
        vm.map(0x1000, 0x4000, Prot::RWX, RegionKind::Ram).unwrap();
        vm.write_bytes(0x1000, &code).unwrap();
        let ir = x86jit_core::lift::lift_block(
            &vm.mem,
            x86jit_core::lift::FetchAddr::flat(0x1000),
            CpuMode::Long64,
        )
        .unwrap();
        assert_eq!(
            vm.backend.tier_up_async(TierUpRequest {
                precise_split_stores: true,
                mxcsr_mode: 0,
                pc: 0x1000,
                unit: TierUpUnit::Block(Arc::new(ir)),
                consistency: MemConsistency::Fast,
                mmio: None,
                guest_base: 0,
                spans: vec![(0x1000, code.len() as u32)],
                epoch: 0,
            }),
            TierUpSubmit::Queued
        );
        if phase == "inflight" {
            entered_rx.recv_timeout(TIMEOUT).unwrap();
        }
        if phase == "completed" {
            handle.wait_idle();
        } // product stays in done
        let fetch = FetchPages::install(&mut vm, |_| x86jit_core::FetchVerdict::Allow);
        let process = Process::new(Generation {
            vm: Arc::new(vm),
            fetch,
            metrics: None,
        });
        process.close();
        let report = std::thread::scope(|scope| {
            if phase == "inflight" {
                let process = &process;
                scope.spawn(move || {
                    let deadline = Instant::now() + TIMEOUT;
                    while !process.is_disposed() {
                        assert!(Instant::now() < deadline);
                        std::thread::yield_now();
                    }
                    release_tx.send(()).unwrap();
                });
            }
            process.dispose(&mut adapter::Pinned4995c39).unwrap()
        });
        assert_eq!(report.workers_joined, 1);
        assert_eq!(report.jobs_cancelled, usize::from(phase == "queued"));
        assert_eq!(report.outstanding_handles, 0);
        drop(pause); // weak coordination guards/handles leave before copy
        handle.wait_idle(); // inert after backend destruction, never respawns
        assert!(process.is_disposed());
    }
}

#[test]
fn first_source_lease_is_saved_and_released_before_engine_free_call() {
    let (process, ids, _) = populated(1);
    let id = ids[0];
    let (_, rows) = witness::capture(|| {
        process.access(id).with(|_, cpu| {
            assert_eq!(process.leases(), 1);
            assert_eq!(cpu.cpu.source_id, 0);
            cpu.cpu.gs_base = 0x3000;
        });
        // This is the same boundary begin_call uses before the forwarder can
        // block or BEGIN can close admission. No Vm Arc remains on this stack.
        assert_eq!(process.leases(), 0);
        process.access(id).begin_call(3, [0; 6]);
        let inv = process.lock();
        assert_eq!(inv.slots[&id].continuation.gs_base, 0x3000);
        assert!(inv.slots[&id].cpu.is_some());
        assert_eq!(Arc::strong_count(&inv.generation.as_ref().unwrap().vm), 1);
    });
    assert_eq!(
        &rows[..3],
        &[
            (witness::SNAPSHOT, 1, id, 0),
            (witness::LEASE_RELEASED, 1, id, 0),
            (witness::LEASES, 1, 0, 0),
        ]
    );
}

#[test]
fn rebuilt_segment_loads_preserve_bases_and_unset_gs_reproduces_read_fault() {
    // Authored FS:0 -> RAX, GS:0 -> RBX, syscall. No Sony instructions/data.
    let code = [
        0x64, 0x48, 0x8b, 0x04, 0x25, 0, 0, 0, 0, 0x65, 0x48, 0x8b, 0x1c, 0x25, 0, 0, 0, 0, 0x0f,
        0x05,
    ];
    for unset_gs in [false, true] {
        let (process, ids, _) = populated(1);
        let id = ids[0];
        process.access(id).with(|vm, cpu| {
            vm.write_bytes(0x1000, &code).unwrap();
            vm.write_bytes(0x3000, &17u64.to_le_bytes()).unwrap();
            vm.write_bytes(0x4000, &23u64.to_le_bytes()).unwrap();
            cpu.cpu.rip = 0x1000;
            cpu.cpu.fs_base = 0x3000;
            cpu.cpu.gs_base = if unset_gs { 0 } else { 0x4000 };
        });
        process.close();
        process.dispose(&mut adapter::Pinned4995c39).unwrap();
        let fresh = generation();
        fresh.vm.write_bytes(0x1000, &code).unwrap();
        fresh.vm.write_bytes(0x3000, &17u64.to_le_bytes()).unwrap();
        fresh.vm.write_bytes(0x4000, &23u64.to_le_bytes()).unwrap();
        process.rebuild(fresh, &mut adapter::Pinned4995c39).unwrap();
        process.reopen();
        process.access(id).with(|vm, cpu| {
            let exit = cpu.run(vm, Some(8));
            assert_eq!(cpu.reg(Reg::Rax), 17); // FS load succeeded in both cases.
            if unset_gs {
                assert!(matches!(
                    exit,
                    x86jit_core::Exit::UnmappedMemory {
                        addr: 0,
                        access: x86jit_core::AccessKind::Read,
                        ..
                    }
                ));
                assert_eq!(cpu.reg(Reg::Rip), 0x1009);
            } else {
                assert!(matches!(exit, x86jit_core::Exit::Syscall));
                assert_eq!(cpu.reg(Reg::Rbx), 23);
            }
        });
    }
}

#[test]
fn terminal_exec_retains_generation_and_has_no_returning_finish() {
    for signal_retry in [false, true] {
        let (process, _, _) = populated(1);
        let calls = std::cell::RefCell::new(Vec::new());
        let result = transaction::terminal_exec(
            &process,
            [1, 2, 3, 4, 5, 6],
            |op, d| {
                calls.borrow_mut().push(op);
                match op {
                    XI_CTL_LIFECYCLE_QUIESCE => d.xl_image_epoch = 17,
                    XI_CTL_LIFECYCLE_BEGIN => {
                        assert_eq!(d.xl_kind, XI_LIFECYCLE_KIND_EXEC);
                        assert_eq!(d.xl_guest_number, 59);
                        assert_eq!(d.xl_guest_args, [1, 2, 3, 4, 5, 6]);
                        d.xl_phase = XI_LIFECYCLE_PHASE_PREPARING;
                        if signal_retry {
                            d.xl_outcome = XI_LIFECYCLE_OUTCOME_SIGNAL_RETRY;
                        }
                    }
                    XI_CTL_LIFECYCLE_ARM => {
                        assert_eq!(d.xl_flags, XI_LIFECYCLE_F_EXEC_TERMINAL);
                        assert_eq!(d.xl_phase, XI_LIFECYCLE_PHASE_PREPARING);
                    }
                    _ => panic!("returning terminal exec must not FINISH"),
                }
                assert!(!process.is_disposed());
                Ok(())
            },
            || panic!("uncontended BEGIN must not service a peer"),
            || {
                calls.borrow_mut().push(59);
                (0, 0, false)
            },
        )
        .unwrap();
        assert_eq!(result.is_none(), signal_retry);
        assert_eq!(
            *calls.borrow(),
            if signal_retry {
                vec![10, 9]
            } else {
                vec![10, 9, 11, 59]
            }
        );
        assert!(!process.is_disposed());
    }
}

#[test]
fn terminal_arm_failure_queries_durable_abort_before_rollback() {
    let (process, _, _) = populated(1);
    let mut ops = Vec::new();
    let mut queries = 0;
    let result = transaction::terminal_exec(
        &process,
        [0; 6],
        |op, d| {
            ops.push(op);
            match op {
                XI_CTL_LIFECYCLE_QUIESCE => {
                    queries += 1;
                    d.xl_image_epoch = 8;
                    if queries == 2 {
                        d.xl_phase = XI_LIFECYCLE_PHASE_ABORTING;
                    }
                }
                XI_CTL_LIFECYCLE_BEGIN => d.xl_phase = XI_LIFECYCLE_PHASE_PREPARING,
                XI_CTL_LIFECYCLE_ARM | XI_CTL_LIFECYCLE_ABORT => return Err(14),
                XI_CTL_LIFECYCLE_FINISH => {
                    assert_eq!(d.xl_phase, XI_LIFECYCLE_PHASE_ABORTING);
                    assert_eq!(d.xl_command, XI_LIFECYCLE_FINISH_ROLLBACK);
                }
                _ => unreachable!(),
            }
            Ok(())
        },
        || panic!("uncontended BEGIN must not service a peer"),
        || panic!("failed ARM must not invoke guest59"),
    )
    .unwrap();
    assert!(result.is_none());
    assert_eq!(ops, [10, 9, 11, 13, 10, 12]);
}

struct MemoryResources {
    ctx: Box<XiCtx>,
    registration: XiRegistration,
    dropped: Arc<AtomicUsize>,
    bound: bool,
}
impl Drop for MemoryResources {
    fn drop(&mut self) {
        assert!(!self.bound);
        self.dropped.fetch_add(1, Ordering::SeqCst);
    }
}
impl Resources for MemoryResources {
    fn tokens_drained(&self) -> bool {
        true
    }
    fn context(&self) -> u64 {
        core::ptr::from_ref(self.ctx.as_ref()) as u64
    }
    fn bind(&mut self, _: &Vcpu) {
        assert!(!self.bound);
        self.bound = true;
    }
    fn clear_handles(&mut self) {
        self.bound = false;
    }
    fn take_pending(&self) -> bool {
        false
    }
    fn registration(&self) -> &XiRegistration {
        &self.registration
    }
    fn attach_current(&self) {}
    fn detach_current(&self) {}
}
fn resources(dropped: &Arc<AtomicUsize>) -> Box<dyn Resources> {
    Box::new(MemoryResources {
        ctx: Box::new(crate::run::new_context()),
        registration: XiRegistration::default(),
        dropped: dropped.clone(),
        bound: false,
    })
}
fn generation() -> Generation {
    let mut vm = Vm::with_backend(VmConfig::flat(0x8000), Box::new(InterpreterBackend));
    vm.map(0x1000, 0x4000, Prot::RWX, RegionKind::Ram).unwrap();
    let fetch = FetchPages::install(&mut vm, |_| x86jit_core::FetchVerdict::Allow);
    Generation {
        vm: Arc::new(vm),
        fetch,
        metrics: None,
    }
}
fn populated(count: usize) -> (Process, Vec<u64>, Arc<AtomicUsize>) {
    let process = Process::new(generation());
    let dropped = Arc::new(AtomicUsize::new(0));
    let mut ids = Vec::new();
    for n in 0..count {
        let cpu = process
            .inventory
            .lock()
            .unwrap()
            .generation
            .as_ref()
            .unwrap()
            .vm
            .new_vcpu();
        ids.push(
            process
                .insert(100 + n as u64, cpu, resources(&dropped))
                .unwrap(),
        );
    }
    (process, ids, dropped)
}

/// Pause the real disposal/rebuild outside the inventory lock, with an idle
/// service word that must never be read while the inventory is closed.
struct PausedIdleResources {
    registration: XiRegistration,
    pause_on_bind: bool,
    entered: Option<std::sync::mpsc::Sender<()>>,
    release: std::sync::mpsc::Receiver<()>,
    reads: Arc<AtomicUsize>,
}
impl PausedIdleResources {
    fn pause(&mut self) {
        if let Some(entered) = self.entered.take() {
            entered.send(()).unwrap();
            self.release
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
        }
    }
}
impl Resources for PausedIdleResources {
    fn context(&self) -> u64 {
        unreachable!("predicate test never accesses the completion mailbox")
    }
    fn bind(&mut self, _: &Vcpu) {
        if self.pause_on_bind {
            self.pause();
        }
    }
    fn clear_handles(&mut self) {
        if !self.pause_on_bind {
            self.pause();
        }
    }
    fn take_pending(&self) -> bool {
        false
    }
    fn service_pending(&self) -> bool {
        self.reads.fetch_add(1, Ordering::SeqCst);
        false
    }
    fn registration(&self) -> &XiRegistration {
        &self.registration
    }
    fn attach_current(&self) {}
    fn detach_current(&self) {}
    fn tokens_drained(&self) -> bool {
        true
    }
}

fn service_predicate_during_resource_gap(rebuilding: bool) {
    let process = Process::new(generation());
    // Missing registrations also conservatively enter service.
    assert!(process.service_pending(1));
    let reads = Arc::new(AtomicUsize::new(0));
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let cpu = process.lock().generation.as_ref().unwrap().vm.new_vcpu();
    let id = process
        .insert(
            100,
            cpu,
            Box::new(PausedIdleResources {
                registration: XiRegistration::default(),
                pause_on_bind: rebuilding,
                entered: Some(entered_tx),
                release: release_rx,
                reads: reads.clone(),
            }),
        )
        .unwrap();
    assert!(process.service_pending(id)); // unbound, without reading idle
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    process.bind_identity(id, 100, 77).unwrap();
    assert!(!process.service_pending(id)); // bound/open/idle takes fast path
    assert_eq!(reads.load(Ordering::SeqCst), 1);

    // Even absent resources in an open inventory must force service.
    let resources = process.lock().slots.get_mut(&id).unwrap().resources.take();
    assert!(process.service_pending(id));
    process.lock().slots.get_mut(&id).unwrap().resources = resources;
    process.access(id).begin_call(3, [0; 6]);
    process.close();
    assert!(process.service_pending(id)); // closed, resources still present
    if rebuilding {
        process.dispose(&mut adapter::Pinned4995c39).unwrap();
    }
    std::thread::scope(|scope| {
        let process = &process;
        let coordinator = scope.spawn(move || {
            if rebuilding {
                process
                    .rebuild(generation(), &mut adapter::Pinned4995c39)
                    .unwrap();
            } else {
                process.dispose(&mut adapter::Pinned4995c39).unwrap();
            }
        });
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        {
            let inv = process.lock();
            assert!(inv.closed);
            let slot = &inv.slots[&id];
            assert_eq!(slot.registration_generation, 77);
            assert!(slot.resources.is_none());
            assert!(matches!(slot.phase, DispatcherPhase::ActiveCall { .. }));
        }
        // Original guest call returns while C holds its resources in
        // clear_handles (disposal) or bind (rebuild). Use the production
        // completion predicate, never a modeled/substituted service boolean.
        assert!(process.service_pending(id));
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        release_tx.send(()).unwrap();
        coordinator.join().unwrap();
    });
    assert!(process.service_pending(id)); // restored resources, still closed
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    if rebuilding {
        process.reopen();
        assert!(!process.service_pending(id));
        assert_eq!(reads.load(Ordering::SeqCst), 2);
    }
}

#[test]
fn production_service_predicate_forces_slow_path_during_disposal_resource_gap() {
    service_predicate_during_resource_gap(false);
}

#[test]
fn production_service_predicate_forces_slow_path_during_rebuild_resource_gap() {
    service_predicate_during_resource_gap(true);
}

/// Count disposal calls while exercising the real pinned adapter.
#[derive(Default)]
struct CountingAdapter {
    joins: usize,
}
impl RuntimeAdapter for CountingAdapter {
    fn available(&self) -> Result<(), Unavailable> {
        Ok(())
    }
    fn shutdown(&mut self, vm: Vm) -> Result<JoinReport, Unavailable> {
        self.joins += 1;
        adapter::Pinned4995c39.shutdown(vm)
    }
    fn reserve_source_ids(&mut self, vm: &Vm, next: u64) -> Result<(), Unavailable> {
        adapter::Pinned4995c39.reserve_source_ids(vm, next)
    }
    fn new_vcpu_with_source_id(
        &mut self,
        vm: &Vm,
        source: u64,
        overrides: CpuidOverrides,
    ) -> Result<Vcpu, Unavailable> {
        adapter::Pinned4995c39.new_vcpu_with_source_id(vm, source, overrides)
    }
}

#[test]
fn pinned_adapter_consumes_vm_and_reports_live_vcpu_as_failure() {
    let vm = Vm::new(VmConfig::flat(0x8000));
    let cpu = vm.new_vcpu();
    assert!(matches!(adapter::Pinned4995c39.shutdown(vm),
        Err(Unavailable::Shutdown(x86jit_core::ShutdownError::LiveResources { report, .. }))
            if report.outstanding_handles == 1));
    drop(cpu);
    let (process, _, dropped) = populated(2);
    process.close();
    let report = process.dispose(&mut adapter::Pinned4995c39).unwrap();
    assert_eq!(report, JoinReport::default());
    assert!(process.is_disposed());
    assert_eq!(dropped.load(Ordering::SeqCst), 0);
}

#[test]
fn external_vm_owner_refuses_without_partial_disposal() {
    let (process, ids, _) = populated(1);
    let owner = process
        .inventory
        .lock()
        .unwrap()
        .generation
        .as_ref()
        .unwrap()
        .vm
        .clone();
    process.close();
    assert!(matches!(
        process.dispose(&mut CountingAdapter::default()),
        Err(Unavailable::OwnersRemain)
    ));
    assert!(process.inventory.lock().unwrap().slots[&ids[0]]
        .cpu
        .is_some());
    drop(owner);
    process.dispose(&mut CountingAdapter::default()).unwrap();
}

#[test]
fn fieldwise_snapshot_preserves_latent_fp_rep_tls_and_configuration_values() {
    let mut cpu = x86jit_core::CpuState::default();
    cpu.gpr = std::array::from_fn(|i| 0x1000 + i as u64);
    cpu.rip = 0x2222;
    cpu.fs_base = 0x3333;
    cpu.gs_base = 0x4444;
    cpu.flags.pf_src = 0xe7;
    cpu.flags.af_src = 0xff;
    cpu.flags.df = true;
    cpu.x87_pointer_model = x86jit_core::X87PointerModel::Amd;
    cpu.fpu_sw = 0; // ES clear: canonical XI loses these latent fields
    cpu.fpu_fip = 0x1234;
    cpu.fpu_fdp = 0x5678;
    cpu.fpu_fop = 0x321;
    cpu.fpu_fcs = 0x45;
    cpu.fpu_fds = 0x56;
    cpu.fpu_empty = 0xa5;
    cpu.fpu_top = 5;
    cpu.fpu_cw = 0x123;
    cpu.fpu_pad = 0xffff;
    cpu.fpr = std::array::from_fn(|i| [i as u8 + 0x50; 10]);
    cpu.xmm = std::array::from_fn(|i| i as u128 + (1 << 120));
    cpu.ymm_hi = [u128::MAX; 32];
    cpu.zmm_hi = [[17, 19]; 32];
    cpu.kmask = [23; 8];
    cpu.mxcsr = 0x3f80;
    cpu.fs = 7;
    cpu.gs = 9;
    cpu.rflags_system = 0x10000;
    cpu.pending_mmio = Some(99);
    cpu.pending_mmio_write = true;
    cpu.pending_port_in = Some(4);
    cpu.port_string_in = Some(x86jit_core::state::PortStringIn {
        rip: 0x1000,
        next_ip: 0x1002,
        instruction_end: 0x1002,
        base: 0x2000,
        offset: 8,
        next_index: 12,
        next_count: 3,
        addr_bits: 64,
        elem: 4,
        rep: true,
        value: Some(0x12345678),
    });
    cpu.mmio_parts[63] = (101, 102);
    cpu.mmio_parts_len = 64;
    cpu.mmio_parts_rip = 0x2222;
    cpu.mmio_retry_active = true;
    cpu.mmio_retry_cs = 13;
    cpu.random_state = 0x9876;
    cpu.source_id = 41;
    cpu.fpu_model = x86jit_core::FpuModel::None;
    cpu.fpu_emulation = true;
    cpu.legacy.cr0 = 0x60000010;
    cpu.legacy.cr2 = 0x1234;
    cpu.legacy.segments[0].base = 0x5678;
    cpu.legacy.a20_enabled = 1;
    cpu.cpuid_overrides.xcr0 = Some(7);
    let record = CpuSnapshot::save(&cpu);
    let mut fresh = x86jit_core::CpuState::default();
    record.restore(&mut fresh);
    cpu.fpu_pad = 0;
    assert_eq!(format!("{cpu:?}"), format!("{fresh:?}"));
    assert!(fresh.cpu_source.is_none() && fresh.cpuid_table.is_none());
    assert_eq!(SCHEMA_VERSION, 4);
}

#[test]
fn blocked_real_call_is_engine_free_reset_does_not_replay_or_complete_it() {
    let (process, ids, _) = populated(1);
    let id = ids[0];
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    process.access(id).with(|vm, cpu| {
        vm.write_bytes(0x1000, &[0x0f, 0x05, 0x48, 0x8b, 0x07])
            .unwrap();
        cpu.set_reg(Reg::Rip, 0x1000);
        cpu.set_reg(Reg::Rax, 3);
        cpu.set_reg(Reg::Rdi, 0x9000);
    });
    std::thread::scope(|scope| {
        let process = &process;
        scope.spawn(move || {
            struct Blocked<'a> {
                process: &'a Process,
                entered: std::sync::mpsc::Sender<()>,
                release: std::sync::mpsc::Receiver<()>,
                calls: usize,
            }
            impl crate::run::Forwarder for Blocked<'_> {
                fn checkpoint(&mut self, _: *mut XiCtx) -> Result<(), u64> {
                    assert_eq!(self.process.leases(), 0);
                    Ok(())
                }
                fn native_exit(&mut self, _: u64) -> ! {
                    unreachable!()
                }
                fn forward(
                    &mut self,
                    number: u64,
                    _: [u64; 6],
                    ctx: *mut XiCtx,
                ) -> (u64, u64, bool) {
                    assert_eq!(number as u32, 3); // authored indefinite read
                    assert_eq!(self.process.leases(), 0);
                    self.calls += 1;
                    self.entered.send(()).unwrap();
                    self.release.recv().unwrap(); // controlled kernel-call stand-in, no engine owner
                    unsafe {
                        (*ctx).xc_gpr[0] = 17;
                        (*ctx).xc_ret = XI_RET_CONTEXT;
                    }
                    (123, 456, false) // host registers must not be imported
                }
                fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                    Err(22)
                }
                fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
            }
            let mut forwarder = Blocked {
                process,
                entered: entered_tx,
                release: release_rx,
                calls: 0,
            };
            let ctx = process.context(id);
            let stop = unsafe {
                crate::run::dispatch_owned(&mut process.access(id), ctx, 0, &mut forwarder)
            };
            assert_eq!(forwarder.calls, 1);
            assert_eq!(stop.kind, XI_EXIT_UNMAPPED); // next authored instruction faults
            process
                .access(id)
                .with(|_, cpu| assert_eq!(cpu.reg(Reg::Rax), 17));
        });
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        process.close();
        assert_eq!(process.leases(), 0);
        assert!(matches!(
            process.inventory.lock().unwrap().slots[&id].phase,
            DispatcherPhase::ActiveCall { .. }
        ));
        let mut adapter = CountingAdapter::default();
        process.dispose(&mut adapter).unwrap();
        release_tx.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while process.inventory.lock().unwrap().slots[&id].phase != DispatcherPhase::CompletionReady
        {
            assert!(
                std::time::Instant::now() < deadline,
                "completion never reached engine-free mailbox"
            );
            std::thread::yield_now();
        }
        assert_eq!(unsafe { (*process.context(id)).xc_gpr[0] }, 17);
        assert_eq!(
            process.inventory.lock().unwrap().slots[&id]
                .continuation
                .gpr[0],
            3
        );
        let next = generation();
        // Host test's flat RAM is freshly allocated; native identity RAM instead
        // inherits mappings through FreeBSD fork. Copy only authored instruction.
        next.vm
            .write_bytes(0x1000, &[0x0f, 0x05, 0x48, 0x8b, 0x07])
            .unwrap();
        process.rebuild(next, &mut adapter).unwrap();
        assert_eq!(adapter.joins, 1);
        process.reopen();
    });
}

#[test]
fn secondary_child_discards_all_old_resources_and_resets_only_delivery_cursor() {
    let (process, ids, dropped) = populated(3);
    let caller = ids[1];
    process.access(caller).with(|_, cpu| {
        cpu.cpu.fs_base = 0xabc;
        cpu.cpu.fpu_fcs = 0x33;
    });
    process.access(caller).set_event_cursor(17);
    process.close();
    let mut adapter = CountingAdapter::default();
    process.dispose(&mut adapter).unwrap();
    process.child_survivor(caller, 501, resources(&dropped));
    assert_eq!(dropped.load(Ordering::SeqCst), 3);
    assert_eq!(process.inventory.lock().unwrap().slots.len(), 1);
    process.rebuild(generation(), &mut adapter).unwrap();
    process.reopen();
    assert_eq!(process.access(caller).event_cursor(), Some(0));
    process.access(caller).with(|_, cpu| {
        assert_eq!(cpu.cpu.fs_base, 0xabc);
        assert_eq!(cpu.cpu.fpu_fcs, 0x33);
    });
}

#[test]
fn repeated_rebuild_retains_logical_ids_and_future_creation_is_unique() {
    let (process, ids, _) = populated(2);
    let original = process.inventory.lock().unwrap().slots[&ids[1]]
        .continuation
        .source_id;
    let mut adapter = CountingAdapter::default();
    for _ in 0..5 {
        process.close();
        process.dispose(&mut adapter).unwrap();
        process.rebuild(generation(), &mut adapter).unwrap();
        process.reopen();
        process.access(ids[1]).with(|vm, cpu| {
            assert_eq!(cpu.cpu.source_id, original);
            let new = vm.new_vcpu();
            assert!(new.cpu.source_id > original);
        });
    }
    assert_eq!(adapter.joins, 5);
}

struct ModelHost {
    events: Vec<&'static str>,
    fail_arm: bool,
    side: Side,
    aborted: bool,
    fail_child: bool,
    begin_busy: usize,
}
impl Host for ModelHost {
    fn control(&mut self, op: u32, d: &mut XiLifecycle) -> Result<(), u64> {
        assert_eq!((d.xl_size, d.xl_version, d.xl_reserved), (256, 5, [0; 7]));
        assert_eq!((d.xl_child_pid, d.xl_native_error, d.xl_outcome), (0, 0, 0));
        match op {
            XI_CTL_LIFECYCLE_QUIESCE => {
                self.events.push("query");
                d.xl_image_epoch = 1;
                d.xl_lifecycle_epoch = 2;
                d.xl_phase = if self.aborted {
                    XI_LIFECYCLE_PHASE_ABORTING
                } else {
                    XI_LIFECYCLE_PHASE_REBUILDING
                };
            }
            XI_CTL_LIFECYCLE_BEGIN => {
                self.events.push("begin");
                if self.begin_busy != 0 {
                    self.begin_busy -= 1;
                    return Err(16);
                }
                d.xl_phase = XI_LIFECYCLE_PHASE_QUIESCING;
            }
            XI_CTL_LIFECYCLE_ARM => {
                self.events.push("arm");
                assert_eq!(d.xl_flags, 15);
                if self.fail_arm {
                    return Err(14);
                }
            }
            XI_CTL_LIFECYCLE_ABORT => {
                self.events.push("abort");
                self.aborted = true;
                return Err(14);
            } // lost copyout, revocation durable
            XI_CTL_LIFECYCLE_FINISH => {
                self.events.push(if d.xl_command == 1 {
                    "rollback"
                } else {
                    "finish"
                });
                assert_eq!(d.xl_flags, 20);
            }
            _ => unreachable!(),
        }
        Ok(())
    }
    fn service(&mut self, process: &Process) -> Result<(), u64> {
        assert_eq!(process.leases(), 0);
        let inv = process.lock();
        assert!(!inv.closed && inv.generation.is_some());
        self.events.push("service");
        Ok(())
    }
    fn quiesce(&mut self, _: &Process, d: &mut XiLifecycle) -> Result<(), u64> {
        self.events.push("quiesce");
        d.xl_phase = XI_LIFECYCLE_PHASE_FROZEN;
        Ok(())
    }
    fn libthr_fork_once(&mut self) -> Side {
        self.events.push("fork");
        self.side
    }
    fn new_generation(&mut self, side: Side) -> Result<Generation, u64> {
        self.events.push("rebuild");
        if self.fail_child && side == Side::Child {
            Err(12)
        } else {
            Ok(generation())
        }
    }
    fn child_resources(
        &mut self,
        process: &Process,
        caller: u64,
        _: &mut XiLifecycle,
    ) -> Result<(), u64> {
        self.events.push("child-resources");
        process.child_survivor(caller, 700, resources(&Arc::new(AtomicUsize::new(0))));
        Ok(())
    }
    fn rebound(&mut self, process: &Process, _: Side, _: &mut XiLifecycle) -> Result<(), u64> {
        self.events.push("rebound");
        assert_eq!(process.leases(), 0);
        assert!(process.inventory.lock().unwrap().closed);
        Ok(())
    }
}
fn host(side: Side) -> ModelHost {
    ModelHost {
        events: vec![],
        fail_arm: false,
        side,
        aborted: false,
        fail_child: false,
        begin_busy: 0,
    }
}

#[test]
fn copying_begin_contention_services_peers_before_disposal_or_one_native_call() {
    for code in [2, 251] {
        let (process, ids, _) = populated(2);
        let mut host = host(Side::Parent);
        host.begin_busy = 3; // competing lifecycle, PREPARE, raising interval
        let mut adapter = CountingAdapter::default();
        transaction::copying_fork(&process, ids[0], code, [0; 6], &mut adapter, &mut host).unwrap();
        assert_eq!(
            &host.events[..11],
            [
                "query", "begin", "service", "query", "begin", "service", "query", "begin",
                "service", "query", "begin"
            ]
        );
        assert_eq!(adapter.joins, 1);
        assert_eq!(host.events.iter().filter(|e| **e == "fork").count(), 1);
        assert!(!process.lock().closed);
    }
}

#[test]
fn exec_begin_contention_retries_the_saved_entry_without_invoking_or_closing_early() {
    for signal_retry in [false, true] {
        let (process, _, _) = populated(1);
        let ops = std::cell::RefCell::new(Vec::new());
        let mut attempts = 0;
        let result = transaction::terminal_exec(
            &process,
            [1, 2, 3, 4, 5, 6],
            |op, d| {
                ops.borrow_mut().push(op);
                match op {
                    XI_CTL_LIFECYCLE_QUIESCE => {
                        // Each retry must discover fresh selectors.
                        assert_eq!(d.xl_lifecycle_epoch, 0);
                        d.xl_image_epoch = 17;
                    }
                    XI_CTL_LIFECYCLE_BEGIN => {
                        assert_eq!(d.xl_guest_number, 59);
                        assert_eq!(d.xl_guest_args, [1, 2, 3, 4, 5, 6]);
                        assert!(!process.lock().closed);
                        attempts += 1;
                        if attempts <= 3 {
                            return Err(16);
                        }
                        d.xl_phase = XI_LIFECYCLE_PHASE_PREPARING;
                        if signal_retry {
                            d.xl_outcome = XI_LIFECYCLE_OUTCOME_SIGNAL_RETRY;
                        }
                    }
                    XI_CTL_LIFECYCLE_ARM => assert!(process.lock().closed),
                    _ => panic!("unexpected control"),
                }
                Ok(())
            },
            || {
                assert_eq!(process.leases(), 0);
                assert!(!process.lock().closed);
                ops.borrow_mut().push(100); // host-only lifecycle service
                Ok(())
            },
            || {
                assert!(!signal_retry);
                ops.borrow_mut().push(59);
                (2, 0, true) // actual failed exec retains the process
            },
        )
        .unwrap();
        assert_eq!(attempts, 4);
        assert_eq!(
            result,
            if signal_retry {
                None
            } else {
                Some((2, 0, true))
            }
        );
        assert_eq!(
            &ops.borrow()[..11],
            [10, 9, 100, 10, 9, 100, 10, 9, 100, 10, 9]
        );
        assert!(!process.lock().closed);
    }
}

#[test]
fn transaction_order_and_two_stage_rollback_with_lost_abort_copyout() {
    for fail_arm in [false, true] {
        let (process, ids, _) = populated(2);
        let mut host = host(Side::Parent);
        host.fail_arm = fail_arm;
        let mut adapter = CountingAdapter::default();
        transaction::copying_fork(&process, ids[1], 2, [0; 6], &mut adapter, &mut host).unwrap();
        assert_eq!(adapter.joins, 1);
        if fail_arm {
            assert_eq!(
                host.events,
                [
                    "query", "begin", "quiesce", "arm", "abort", "query", "rebuild", "rebound",
                    "rollback"
                ]
            );
        } else {
            assert_eq!(
                host.events,
                [
                    "query", "begin", "quiesce", "arm", "fork", "query", "rebuild", "rebound",
                    "finish"
                ]
            );
        }
        assert!(!process.inventory.lock().unwrap().closed);
    }
}
#[test]
fn postcommit_child_failure_never_aborts_or_invents_fork_errno() {
    let (process, ids, _) = populated(2);
    let mut host = host(Side::Child);
    host.fail_child = true;
    let result = transaction::copying_fork(
        &process,
        ids[1],
        251,
        [0x14, 0, 0, 0, 0, 0],
        &mut CountingAdapter::default(),
        &mut host,
    );
    assert_eq!(result, Err(transaction::Failure::ChildRebuild));
    assert!(!host.events.contains(&"abort") && !host.events.contains(&"finish"));
    assert_eq!(host.events.iter().filter(|e| **e == "fork").count(), 1);
}

#[test]
fn rebuilt_parent_and_child_continue_after_the_saved_fork_once() {
    // Authored syscall; mov rax,rdi; mov $1,eax; syscall. Neither side may
    // replay the saved syscall or enter the original process startup path.
    let code = [0x0f, 0x05, 0x48, 0x89, 0xc7, 0xb8, 1, 0, 0, 0, 0x0f, 0x05];
    for side in [Side::Parent, Side::Child] {
        let (process, ids, _) = populated(2);
        let caller = ids[1];
        let mut entry = crate::run::new_context();
        process.access(caller).with(|vm, cpu| {
            vm.write_bytes(0x1000, &code).unwrap();
            cpu.set_reg(Reg::Rip, 0x1000);
            cpu.set_reg(Reg::Rax, 2);
            cpu.set_reg(Reg::Rsp, 0x4000);
            cpu.cpu.fpu_fip = 0x12345678;
            cpu.cpu.fpu_fcs = 0x23;
            assert!(matches!(cpu.run(vm, Some(8)), x86jit_core::Exit::Syscall));
            assert_eq!(cpu.reg(Reg::Rip), 0x1002);
            unsafe { crate::run::publication::publish(&mut entry, cpu, 0, 0x1002, true) };
        });
        process.access(caller).begin_call(2, [0; 6]);
        let mut host = host(side);
        let mut adapter = CountingAdapter::default();
        transaction::copying_fork(&process, caller, 2, [0; 6], &mut adapter, &mut host).unwrap();
        assert_eq!(adapter.joins, 1);
        assert_eq!(host.events.iter().filter(|e| **e == "fork").count(), 1);
        assert_eq!(host.events.iter().filter(|e| **e == "rebuild").count(), 1);
        assert_eq!(
            process.members().len(),
            if side == Side::Child { 1 } else { 2 }
        );
        // Model K's FINISH mailbox (not the native wrapper return). Import it
        // through the production publication path into the rebuilt vCPU.
        let child = side == Side::Child;
        entry.xc_ret = XI_RET_CONTEXT;
        entry.xc_gpr[0] = if child { 0 } else { 123 };
        entry.xc_gpr[2] = u64::from(child);
        entry.xc_rflags &= !1;
        let ctx = process.context(caller);
        unsafe { *ctx = entry };
        process.access(caller).with(|vm, cpu| {
            assert_eq!(cpu.reg(Reg::Rip), 0x1002);
            assert_eq!((cpu.cpu.fpu_fip, cpu.cpu.fpu_fcs), (0x12345678, 0x23));
            unsafe {
                crate::run::publication::import(
                    ctx,
                    cpu,
                    crate::run::publication::ImportReason::SyscallReturn,
                )
                .unwrap();
            }
            // The host model reconstructs RAM separately; actual copying fork
            // inherits guest RAM. Restore only this authored instruction buffer.
            vm.write_bytes(0x1000, &code).unwrap();
            assert!(matches!(cpu.run(vm, Some(8)), x86jit_core::Exit::Syscall));
            assert_eq!(cpu.reg(Reg::Rax), 1); // _exit, never another fork
            assert_eq!(cpu.reg(Reg::Rdi), if child { 0 } else { 123 });
            assert_eq!(cpu.reg(Reg::Rip), 0x100c);
        });
        process.access(caller).consume_completion();
    }
}

#[test]
fn copying_transaction_preserves_tls_from_startup_and_set_sources() {
    use crate::run::{publication, start_process, start_thread, thread_seed};
    // SYSCALL; MOV RBX,FS:[0x10]; MOV RBP,GS:[8]; UD2.
    let code = [
        0x0f, 0x05, 0x64, 0x48, 0x8b, 0x1c, 0x25, 0x10, 0, 0, 0, 0x65, 0x48, 0x8b, 0x2c, 0x25, 8,
        0, 0, 0, 0x0f, 0x0b,
    ];
    for source in ["exec", "thr_new", "sysarch", "sysarch-clear"] {
        for side in [Side::Parent, Side::Child] {
            for number in [2, 251] {
                let (process, ids, _) = populated(2);
                let caller = ids[1]; // a peer's startup image cannot supply TLS
                let fs: u64 = if matches!(source, "exec" | "sysarch-clear") {
                    0
                } else {
                    0x3000
                };
                let ctx = process.context(caller);
                let mut entry = crate::run::new_context();
                process.access(caller).with(|vm, cpu| {
                    let start = XiStart {
                        xs_rip: 0x1000,
                        xs_rsp: 0x4800,
                        xs_rflags: 0x202,
                        xs_fsbase: if source == "exec" { 0 } else { 0x3000 },
                        xs_mxcsr: 0x1f80,
                        xs_fpucw: 0x37f,
                        ..XiStart::default()
                    };
                    if source == "thr_new" {
                        cpu.set_reg(Reg::FsBase, 0x2000);
                        *cpu = start_thread(vm, thread_seed(cpu), &start);
                    } else {
                        start_process(cpu, &start);
                    }
                    cpu.set_reg(Reg::GsBase, 0x4000);
                    if source.starts_with("sysarch") {
                        unsafe {
                            publication::publish(ctx, cpu, 0, 0x1000, true);
                            // Model K's SET completion after actual startup,
                            // then exercise the production completion importer.
                            (*ctx).xc_fsbase = fs;
                            (*ctx).xc_ret = XI_RET_CONTEXT;
                            publication::import(ctx, cpu, publication::ImportReason::SyscallReturn)
                                .unwrap();
                        }
                    }
                    vm.write_bytes(0x1000, &code).unwrap();
                    cpu.set_reg(Reg::Rax, number);
                    cpu.set_reg(Reg::Rdi, if number == 251 { 0x10 } else { 0 });
                    assert!(matches!(cpu.run(vm, Some(8)), x86jit_core::Exit::Syscall));
                    unsafe { publication::publish(&mut entry, cpu, 0, cpu.cpu.rip, true) };
                    assert_eq!((entry.xc_fsbase, entry.xc_gsbase), (fs, 0x4000));
                });
                process.access(caller).begin_call(number, [0; 6]);
                transaction::copying_fork(
                    &process,
                    caller,
                    number,
                    [0; 6],
                    &mut CountingAdapter::default(),
                    &mut host(side),
                )
                .unwrap();
                let ctx = process.context(caller); // fresh child transport after rebuild
                process.access(caller).with(|vm, cpu| {
                    // Full disposal/rebuild must preserve these before import.
                    assert_eq!((cpu.cpu.fs_base, cpu.cpu.gs_base), (fs, 0x4000));
                    assert_eq!(cpu.cpu.rip, 0x1002);
                    entry.xc_gpr[0] = if side == Side::Child { 0 } else { 123 };
                    entry.xc_gpr[2] = u64::from(side == Side::Child);
                    entry.xc_rflags &= !1;
                    entry.xc_ret = XI_RET_CONTEXT;
                    unsafe {
                        *ctx = entry;
                        publication::import(ctx, cpu, publication::ImportReason::SyscallReturn)
                            .unwrap();
                    }
                    assert_eq!((cpu.cpu.fs_base, cpu.cpu.gs_base), (fs, 0x4000));
                    // The host generation model creates fresh RAM; a native
                    // copying fork inherits it. Restore only authored bytes.
                    vm.write_bytes(0x1000, &code).unwrap();
                    vm.write_bytes(0x4008, &0x12345678u64.to_le_bytes())
                        .unwrap();
                    if fs == 0 {
                        assert!(matches!(
                            cpu.run(vm, Some(8)),
                            x86jit_core::Exit::UnmappedMemory { addr: 0x10, .. }
                        ));
                    } else {
                        vm.write_bytes(fs + 0x10, &0xabcdef00u64.to_le_bytes())
                            .unwrap();
                        assert!(matches!(
                            cpu.run(vm, Some(8)),
                            x86jit_core::Exit::Exception { .. }
                        ));
                        assert_eq!((cpu.cpu.gpr[3], cpu.cpu.gpr[5]), (0xabcdef00, 0x12345678));
                    }
                });
            }
        }
    }
}

#[test]
fn copy_window_has_no_inventory_mutex_owner_or_waiter_and_thaws_both_sides() {
    let (process, _, _) = populated(1);
    process.close();
    process.dispose(&mut CountingAdapter::default()).unwrap();
    process.freeze_copy_window();
    assert_eq!(process.host_gate.load(Ordering::Acquire), COPY_WINDOW);
    assert!(process.inventory.try_lock().is_ok());
    std::thread::scope(|scope| {
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let process = &process;
        scope.spawn(move || {
            started_tx.send(()).unwrap();
            process.members();
            done_tx.send(()).unwrap();
        });
        started_rx.recv().unwrap();
        assert!(done_rx.try_recv().is_err());
        assert!(process.inventory.try_lock().is_ok());
        process.thaw_copy_window();
        done_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
    });
    assert_eq!(process.host_gate.load(Ordering::Acquire), 0);
}

#[test]
fn unresolved_thread_prepare_prevents_disposal_and_closed_admission_refuses_new_prepare() {
    let (process, _, _) = populated(1);
    process.begin_prepare().unwrap();
    process.close();
    assert_eq!(process.begin_prepare(), Err(16));
    assert!(matches!(
        process.dispose(&mut CountingAdapter::default()),
        Err(Unavailable::OwnersRemain)
    ));
    process.end_prepare();
    process.dispose(&mut CountingAdapter::default()).unwrap();
}

#[test]
fn held_read_completion_waits_for633_across_engine_rebuild_and_imports_once() {
    let (process, ids, _) = populated(1);
    let id = ids[0];
    process.access(id).with(|vm, cpu| {
        vm.write_bytes(0x1000, &[0x0f, 0x05, 0xfa]).unwrap(); // read; CLI
        cpu.set_reg(Reg::Rip, 0x1000);
        cpu.set_reg(Reg::Rax, 3);
        cpu.cpu.fpu_fip = 0x123456;
        cpu.cpu.fpu_fcs = 0x88;
    });
    struct HeldRead<'a> {
        process: &'a Process,
        id: u64,
        calls: usize,
        waits: usize,
        rebuilt: bool,
        resumed: bool,
    }
    impl crate::run::Forwarder for HeldRead<'_> {
        fn service_pending(&self) -> bool {
            self.calls == 1 && !self.resumed
        }
        fn lifecycle_service(&mut self, ctx: *mut XiCtx) -> Result<(), u64> {
            assert_eq!(self.process.leases(), 0);
            if self.calls == 1 && self.waits == 1 && !self.rebuilt {
                assert!(matches!(
                    self.process.members()[0].phase,
                    DispatcherPhase::ActiveCall { .. }
                ));
                let mailbox = unsafe { core::ptr::read_volatile(ctx) };
                self.process.close();
                let mut adapter = CountingAdapter::default();
                self.process.dispose(&mut adapter).unwrap();
                let next = generation();
                next.vm.write_bytes(0x1000, &[0x0f, 0x05, 0xfa]).unwrap();
                self.process.rebuild(next, &mut adapter).unwrap();
                self.process.reopen();
                assert_eq!(adapter.joins, 1);
                assert_eq!(unsafe { (*ctx).xc_ret }, mailbox.xc_ret);
                assert_eq!(unsafe { (*ctx).xc_gpr }, mailbox.xc_gpr);
                self.rebuilt = true;
            }
            Ok(())
        }
        fn checkpoint(&mut self, ctx: *mut XiCtx) -> Result<(), u64> {
            assert_eq!(self.process.leases(), 0);
            if self.calls == 1 && !self.resumed {
                unsafe {
                    assert_eq!((*ctx).xc_ret, XI_RET_CONTEXT);
                    assert_eq!((*ctx).xc_gpr[0], 1);
                    assert_eq!((*ctx).xc_state_kind, XI_STATE_SYSCALL);
                }
                self.process.access(self.id).with(|_, cpu| {
                    assert_eq!(cpu.reg(Reg::Rax), 3); // still not imported
                    assert_eq!(cpu.reg(Reg::Rip), 0x1002);
                });
                self.waits += 1;
                if self.waits == 1 {
                    return Err(4); // lifecycle attention while632 remains owned
                }
                assert!(self.rebuilt);
                self.resumed = true; // modeled633, only now may R import
            }
            Ok(())
        }
        fn forward(&mut self, number: u64, _: [u64; 6], ctx: *mut XiCtx) -> (u64, u64, bool) {
            assert_eq!(self.process.leases(), 0);
            assert_eq!(number as u32, 3);
            self.calls += 1;
            assert_eq!(self.calls, 1);
            unsafe {
                (*ctx).xc_gpr[0] = 1;
                (*ctx).xc_ret = XI_RET_CONTEXT;
            }
            (999, 999, false) // native returns never substitute for K's image
        }
        fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
            assert!(self.resumed);
            Err(22)
        }
        fn native_exit(&mut self, _: u64) -> ! {
            unreachable!()
        }
        fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
    }
    let mut forwarder = HeldRead {
        process: &process,
        id,
        calls: 0,
        waits: 0,
        rebuilt: false,
        resumed: false,
    };
    let (_, rows) = witness::capture(|| unsafe {
        crate::run::dispatch_owned(
            &mut process.access(id),
            process.context(id),
            0,
            &mut forwarder,
        )
    });
    assert_eq!((forwarder.calls, forwarder.waits), (1, 2));
    let completion: Vec<_> = rows
        .iter()
        .filter(|r| {
            matches!(
                r.0,
                witness::COMPLETION_READY | witness::COMPLETION_IMPORTED
            )
        })
        .collect();
    assert_eq!(completion.len(), 2);
    assert_eq!(*completion[0], (witness::COMPLETION_READY, 2, id, 0));
    assert_eq!(*completion[1], (witness::COMPLETION_IMPORTED, 2, id, 0));
    assert!(
        rows.iter().position(|r| r.0 == witness::REBUILT).unwrap()
            < rows
                .iter()
                .position(|r| r.0 == witness::COMPLETION_READY)
                .unwrap()
    );
    process.access(id).with(|_, cpu| {
        assert_eq!(cpu.reg(Reg::Rax), 1);
        assert_eq!(cpu.cpu.fpu_fip, 0x123456);
        assert_eq!(cpu.cpu.fpu_fcs, 0x88);
    });
}

#[test]
fn checkpoint_eintr_services_lifecycle_engine_free_before_retry_and_keeps_latent_state() {
    let (process, ids, _) = populated(1);
    let id = ids[0];
    process.access(id).with(|vm, cpu| {
        vm.write_bytes(0x1000, &[0xf4]).unwrap();
        cpu.set_reg(Reg::Rip, 0x1000);
        cpu.cpu.fpu_fip = 0x123456;
        cpu.cpu.fpu_fcs = 0x88;
    });
    struct Held<'a> {
        p: &'a Process,
        events: Vec<&'static str>,
        interrupted: bool,
    }
    impl crate::run::Forwarder for Held<'_> {
        fn lifecycle_service(&mut self, _: *mut XiCtx) -> Result<(), u64> {
            assert_eq!(self.p.leases(), 0);
            self.events.push("service");
            Ok(())
        }
        fn checkpoint(&mut self, ctx: *mut XiCtx) -> Result<(), u64> {
            assert_eq!(self.p.leases(), 0);
            self.events.push("checkpoint");
            if !self.interrupted {
                self.interrupted = true;
                unsafe {
                    (*ctx).xc_gpr[0] = u64::MAX;
                }
                Err(4)
            } else {
                Ok(())
            }
        }
        fn native_exit(&mut self, _: u64) -> ! {
            unreachable!()
        }
        fn forward(&mut self, _: u64, _: [u64; 6], _: *mut XiCtx) -> (u64, u64, bool) {
            unreachable!()
        }
        fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
            assert_eq!(self.p.leases(), 0);
            Err(22)
        }
        fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
    }
    let mut held = Held {
        p: &process,
        events: vec![],
        interrupted: false,
    };
    unsafe {
        crate::run::dispatch_owned(&mut process.access(id), process.context(id), 0, &mut held);
    }
    assert_eq!(
        &held.events[..4],
        ["service", "checkpoint", "service", "checkpoint"]
    );
    process.access(id).with(|_, cpu| {
        assert_ne!(cpu.cpu.gpr[0], u64::MAX);
        assert_eq!(cpu.cpu.fpu_fip, 0x123456);
        assert_eq!(cpu.cpu.fpu_fcs, 0x88);
    });
}

#[test]
fn busy_signal_delivery_services_lifecycle_then_imports_one_event_before_running() {
    let (process, ids, _) = populated(1);
    let id = ids[0];
    process.access(id).with(|vm, cpu| {
        vm.write_bytes(0x1000, &[0x48, 0xff, 0xc0, 0xfa]).unwrap(); // INC RAX; CLI
        vm.write_bytes(0x2000, &[0x48, 0xff, 0xc3, 0xfa]).unwrap(); // INC RBX; CLI
        cpu.set_reg(Reg::Rip, 0x1000);
        cpu.set_reg(Reg::Rax, 17);
        cpu.cpu.fpu_fip = 0x123456;
    });
    struct Delivery<'a> {
        process: &'a Process,
        events: Vec<&'static str>,
        deliveries: usize,
    }
    impl crate::run::Forwarder for Delivery<'_> {
        fn lifecycle_service(&mut self, _: *mut XiCtx) -> Result<(), u64> {
            assert_eq!(self.process.leases(), 0);
            self.events.push("service");
            Ok(())
        }
        fn checkpoint(&mut self, _: *mut XiCtx) -> Result<(), u64> {
            assert_eq!(self.process.leases(), 0);
            self.events.push("checkpoint");
            Ok(())
        }
        fn sig_deliver(&mut self, _: u64, ctx: *mut XiCtx) -> Result<(), u64> {
            assert_eq!(self.process.leases(), 0);
            self.events.push("deliver");
            self.deliveries += 1;
            unsafe {
                assert_eq!((*ctx).xc_gpr[0], 17); // no guest execution on retry
                assert_eq!((*ctx).xc_ret, 0); // republished, no stale import
                match self.deliveries {
                    1 => return Err(16), // sibling admitted EXEC after CTL8
                    2 => {
                        (*ctx).xc_rip = 0x2000;
                        (*ctx).xc_ret = XI_RET_CONTEXT;
                        (*ctx).xc_event_seq = 1;
                    }
                    3 => {}
                    _ => panic!("delivery replayed"),
                }
            }
            Ok(())
        }
        fn native_exit(&mut self, _: u64) -> ! {
            unreachable!()
        }
        fn forward(&mut self, _: u64, _: [u64; 6], _: *mut XiCtx) -> (u64, u64, bool) {
            unreachable!()
        }
        fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
            unreachable!()
        }
        fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
    }
    let mut forwarder = Delivery {
        process: &process,
        events: vec![],
        deliveries: 0,
    };
    let stop = unsafe {
        crate::run::dispatch_owned(
            &mut process.access(id),
            process.context(id),
            0,
            &mut forwarder,
        )
    };
    assert_eq!(stop.kind, XI_EXIT_UNKNOWN_INSN);
    assert_eq!(
        forwarder.events,
        [
            "service",
            "checkpoint",
            "deliver",
            "service",
            "checkpoint",
            "deliver",
            "service",
            "checkpoint",
            "deliver",
            "service",
            "checkpoint"
        ]
    );
    assert_eq!(process.access(id).event_cursor(), Some(1));
    process.access(id).with(|_, cpu| {
        assert_eq!(cpu.reg(Reg::Rax), 17);
        assert_eq!(cpu.reg(Reg::Rbx), 1);
        assert_eq!(cpu.cpu.fpu_fip, 0x123456);
    });
}

#[test]
fn rebuild_seeds_actual_allocator_in_parent_and_secondary_child_and_restores_identity() {
    use x86jit_core::{CpuSource, RandomKind, TscSample};
    #[derive(Debug)]
    struct LogicalSource;
    impl CpuSource for LogicalSource {
        fn read_tsc(&self, id: u64) -> TscSample {
            TscSample {
                counter: 17,
                aux: crate::cpu::processor_slot(id),
            }
        }
        fn read_random(&self, _: u64, _: RandomKind, _: u8) -> Option<u64> {
            None
        }
    }
    fn configured() -> Generation {
        let mut generation = generation();
        let vm = Arc::get_mut(&mut generation.vm).unwrap();
        crate::c1_embed::configure(vm, 0);
        let reference = crate::cpu::ReferenceCpu::embedded().unwrap();
        vm.set_cpuid_table(Some(reference.table));
        vm.set_cpu_source(Some(Arc::new(LogicalSource)));
        generation
    }
    for child in [false, true] {
        let initial = configured();
        initial.vm.set_next_source_id(41).unwrap();
        let process = Process::new(initial);
        let dropped = Arc::new(AtomicUsize::new(0));
        let mut slots = Vec::new();
        for tid in 100..103 {
            let mut cpu = process.lock().generation.as_ref().unwrap().vm.new_vcpu();
            cpu.cpu.cpuid_overrides.xcr0 = Some(7);
            crate::cpu::assign_context(&mut cpu.cpu);
            slots.push(process.insert(tid, cpu, resources(&dropped)).unwrap());
        }
        let caller = slots[1];
        let expected = process.lock().slots[&caller].continuation.clone();
        let old_source = {
            let inv = process.lock();
            // Consume IDs that never enter the process inventory (failed or
            // dropped thread creations). These must stay reserved after reset.
            let vm = &inv.generation.as_ref().unwrap().vm;
            for _ in 0..7 {
                drop(vm.new_vcpu());
            }
            inv.slots[&caller]
                .cpu
                .as_ref()
                .unwrap()
                .cpu
                .cpu_source
                .clone()
                .unwrap()
        };
        let mut next = 51;
        for round in 0..3 {
            let (_, reports) = witness::capture(|| {
                process.close();
                process.dispose(&mut adapter::Pinned4995c39).unwrap();
                if child && round == 0 {
                    process.child_survivor(caller, 501, resources(&dropped));
                }
                process
                    .rebuild(configured(), &mut adapter::Pinned4995c39)
                    .unwrap();
                process.reopen();
            });
            let position = |stage| reports.iter().position(|r| r.0 == stage).unwrap();
            assert!(position(witness::SHUTDOWN_WORKERS) < position(witness::DISPOSED));
            assert!(position(witness::SHUTDOWN_CANCELLED) < position(witness::DISPOSED));
            assert!(position(witness::SHUTDOWN_HANDLES) < position(witness::DISPOSED));
            assert!(position(witness::DISPOSED) < position(witness::REBUILT));
            assert!(reports
                .iter()
                .any(|r| r.0 == witness::SHUTDOWN_HANDLES && r.3 == 0));
            assert!(reports.iter().any(|r| r.0 == witness::RESTORED_SOURCE
                && r.2 == caller
                && r.3 == expected.source_id));
            for stage in [witness::RESTORED_POLICY, witness::RESTORED_CONFIG] {
                assert!(reports.iter().filter(|r| r.0 == stage).all(|r| r.3 == 7));
                assert_eq!(
                    reports.iter().filter(|r| r.0 == stage).count(),
                    if child { 1 } else { 3 }
                );
            }
            process.access(caller).with(|vm, cpu| {
                assert_eq!(cpu.cpu.source_id, expected.source_id);
                assert_eq!(cpu.cpu.cpuid_overrides, expected.cpuid_overrides);
                assert_eq!(
                    cpu.cpu.cpuid(1, 0).ebx >> 24,
                    crate::cpu::processor_slot(expected.source_id)
                );
                let source = cpu.cpu.cpu_source.as_ref().unwrap();
                assert!(!Arc::ptr_eq(source, &old_source));
                assert_eq!(
                    source.read_tsc(cpu.cpu.source_id).aux,
                    crate::cpu::processor_slot(expected.source_id)
                );
                assert!(vm.precise_split_stores());
                assert_eq!(vm.x87_pointer_model(), x86jit_core::X87PointerModel::Amd);
                assert_eq!(cpu.cpu.x87_pointer_model, x86jit_core::X87PointerModel::Amd);
                let fresh = vm.new_vcpu();
                assert_eq!(fresh.cpu.source_id, next);
                next += 1;
                assert_eq!(vm.next_source_id(), Some(next));
            });
        }
    }
}

#[test]
fn shutdown_error_is_named_fatal_and_never_arms_or_calls_host_fork() {
    struct FailedShutdown;
    impl RuntimeAdapter for FailedShutdown {
        fn available(&self) -> Result<(), Unavailable> {
            Ok(())
        }
        fn shutdown(&mut self, vm: Vm) -> Result<JoinReport, Unavailable> {
            let report = vm.shutdown().unwrap();
            Err(Unavailable::Shutdown(
                x86jit_core::ShutdownError::WorkerPanicked { report },
            ))
        }
        fn reserve_source_ids(&mut self, _: &Vm, _: u64) -> Result<(), Unavailable> {
            unreachable!()
        }
        fn new_vcpu_with_source_id(
            &mut self,
            _: &Vm,
            _: u64,
            _: CpuidOverrides,
        ) -> Result<Vcpu, Unavailable> {
            unreachable!()
        }
    }
    let (process, ids, _) = populated(2);
    let mut host = host(Side::Parent);
    assert_eq!(
        transaction::copying_fork(&process, ids[0], 2, [0; 6], &mut FailedShutdown, &mut host),
        Err(transaction::Failure::Shutdown)
    );
    assert_eq!(host.events, ["query", "begin", "quiesce"]);
    assert!(process.is_disposed() && process.lock().closed);
}

#[test]
fn pinned_adapter_reports_real_worker_join_products_and_panic() {
    use x86jit_core::{CpuMode, MemConsistency, TierUpRequest, TierUpSubmit, TierUpUnit};
    use x86jit_cranelift::JitBackend;
    for panic_worker in [false, true] {
        let mut jit = JitBackend::new();
        if panic_worker {
            jit.set_worker_spawner(|task| {
                std::thread::Builder::new().spawn(move || {
                    drop(task);
                    panic!("authored compiler worker failure");
                })
            });
        } else {
            jit.set_worker_spawner(crate::worker::spawn);
        }
        let mut vm = Vm::with_backend(VmConfig::flat(0x8000), Box::new(jit));
        vm.mem
            .map(0x1000, 0x1000, Prot::RX, RegionKind::Ram)
            .unwrap();
        vm.write_bytes(0x1000, &[0xb8, 42, 0, 0, 0, 0xeb, 0xf9])
            .unwrap();
        let ir = x86jit_core::lift::lift_block(
            &vm.mem,
            x86jit_core::lift::FetchAddr::flat(0x1000),
            CpuMode::Long64,
        )
        .unwrap();
        assert_eq!(
            vm.backend.tier_up_async(TierUpRequest {
                precise_split_stores: true,
                mxcsr_mode: 0,
                pc: 0x1000,
                unit: TierUpUnit::Block(Arc::new(ir)),
                consistency: MemConsistency::Fast,
                mmio: None,
                guest_base: vm.mem.guest_base(),
                spans: vec![(0x1000, 7)],
                epoch: 0,
            }),
            TierUpSubmit::Queued
        );
        // The panicked worker never enters its queue. Normal completion is
        // exercised below by the upstream shutdown tests as well as this path.
        if !panic_worker {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                if !vm.backend.tier_up_finished().is_empty() {
                    break;
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
        }
        let report = adapter::Pinned4995c39.shutdown(vm);
        if panic_worker {
            assert!(matches!(report,
                Err(Unavailable::Shutdown(x86jit_core::ShutdownError::WorkerPanicked { report }))
                if report.workers_joined == 1 && report.jobs_cancelled == 1 && report.outstanding_handles == 0));
        } else {
            assert_eq!(
                report.unwrap(),
                JoinReport {
                    workers_joined: 1,
                    jobs_cancelled: 0,
                    outstanding_handles: 0,
                }
            );
        }
    }
}

#[test]
fn idle_translated_syscalls_remove_seven_service_crossings_per_call() {
    const CALLS: usize = 100;
    struct Idle {
        fast: bool,
        initialized: bool,
        calls: usize,
        crossings: usize,
    }
    impl crate::run::Forwarder for Idle {
        fn service_pending(&self) -> bool {
            !self.fast || !self.initialized
        }
        fn lifecycle_service(&mut self, _: *mut XiCtx) -> Result<(), u64> {
            self.crossings += 1; // QUIESCE; first pass binds registration identity
            self.initialized = true;
            Ok(())
        }
        fn checkpoint(&mut self, _: *mut XiCtx) -> Result<(), u64> {
            self.crossings += 1; // CTL8
            Ok(())
        }
        fn sig_deliver(&mut self, _: u64, _: *mut XiCtx) -> Result<(), u64> {
            self.crossings += 1; // empty CTL6
            Ok(())
        }
        fn forward(&mut self, _: u64, _: [u64; 6], ctx: *mut XiCtx) -> (u64, u64, bool) {
            self.crossings += 1; // actual GUEST syscall
            self.calls += 1;
            unsafe {
                (*ctx).xc_ret = XI_RET_CONTEXT;
                (*ctx).xc_gpr[0] = 42;
            }
            (0, 0, false)
        }
        fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
            Err(22) // stop at final CLI, outside the measured syscall loop
        }
        fn native_exit(&mut self, _: u64) -> ! {
            unreachable!()
        }
        fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
    }
    for fast in [false, true] {
        let (process, ids, _) = populated(1);
        let id = ids[0];
        process.access(id).with(|vm, cpu| {
            let mut code = [0xb8, 20, 0, 0, 0, 0x0f, 0x05].repeat(CALLS);
            code.push(0xfa);
            vm.write_bytes(0x1000, &code).unwrap();
            cpu.set_reg(Reg::Rip, 0x1000);
        });
        let mut f = Idle {
            fast,
            initialized: false,
            calls: 0,
            crossings: 0,
        };
        unsafe {
            crate::run::dispatch_owned(&mut process.access(id), process.context(id), 0, &mut f);
        }
        assert_eq!(f.calls, CALLS);
        // Original protocol: 5 startup crossings, then GUEST + completion
        // QUIESCE/CTL8 + execution QUIESCE/CTL8/CTL6/QUIESCE/CTL8 per call.
        assert_eq!(f.crossings, 5 + if fast { CALLS } else { 8 * CALLS });
        process
            .access(id)
            .with(|_, cpu| assert_eq!(cpu.reg(Reg::Rax), 42));
    }
}
