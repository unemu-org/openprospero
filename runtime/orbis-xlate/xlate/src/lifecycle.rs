// SPDX-License-Identifier: BSD-2-Clause
//! Process-owned engine generations and engine-free sleeping dispatchers.
//! This module owns runtime policy, not native fork authority or guest results.
mod snapshot;
pub use snapshot::CpuSnapshot;
pub mod adapter;
pub mod transaction;
pub mod witness;

use crate::{c1_embed::Metrics, fetch::FetchPages};
use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex, MutexGuard,
};
use x86jit_core::{Vcpu, Vm};
use xi_abi::XiCtx;

pub const SCHEMA_VERSION: u32 = 4;
pub const XI_LIFECYCLE_PROTOCOL: u64 = 0x5231_0001;
pub const XI_LIFECYCLE_CHILD_REBUILD: u64 = 0x5231_0003;
pub const XI_LIFECYCLE_PARENT_REBUILD: u64 = 0x5231_0004;
pub const XI_LIFECYCLE_SHUTDOWN: u64 = xi_abi::XI_LIFECYCLE_SHUTDOWN as u64;

/// The closure's result must own no engine objects. Production uses only scalar
/// actions and CpuSnapshot. Borrowed portable dispatch is not fork authority.
pub trait EngineAccess {
    fn with<T>(&mut self, f: impl FnOnce(&Vm, &mut Vcpu) -> T) -> T;
    fn begin_call(&mut self, _number: u64, _args: [u64; 6]) {}
    fn complete_call(&mut self) {}
    fn consume_completion(&mut self) {}
    fn clear_pending_trap(&mut self) {}
    fn event_cursor(&self) -> Option<u64> {
        None
    }
    fn set_event_cursor(&mut self, _cursor: u64) {}
    fn context_override(&self) -> Option<*mut XiCtx> {
        None
    }
    fn pending_trap(
        &mut self,
        _rip: u64,
        _form: u32,
        _detail: u32,
        _addr: u64,
        _error: u64,
        _n2: bool,
    ) {
    }
}

/// Stable process-owned allocations. Only the owning host thread binds/clears
/// callbacks; absent child slots are reclaimed without touching their TLS.
pub trait Resources: Send {
    fn context(&self) -> u64;
    /// Publish callback handles and transfer attention received while unbound
    /// into the new exit request before any engine execution can start.
    fn bind(&mut self, cpu: &Vcpu);
    fn clear_handles(&mut self);
    fn take_pending(&self) -> bool;
    fn service_pending(&self) -> bool {
        true // conservative for resources without the kernel-published word
    }
    fn registration(&self) -> &xi_abi::XiRegistration;
    fn attach_current(&self);
    fn detach_current(&self);
    fn tokens_drained(&self) -> bool;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DispatcherPhase {
    Ready,
    ActiveCall {
        number: u64,
        args: [u64; 6],
    },
    CompletionReady,
    Held,
    PendingTrap {
        rip: u64,
        form: u32,
        detail: u32,
        addr: u64,
        error: u64,
        n2: bool,
    },
}

pub struct Slot {
    pub id: u64,
    pub tid: u64,
    pub registration_generation: u64,
    pub continuation: CpuSnapshot,
    pub phase: DispatcherPhase,
    pub event_cursor: u64,
    cpu: Option<Vcpu>,
    resources: Option<Box<dyn Resources>>,
}

#[derive(Clone)]
pub struct Member {
    pub id: u64,
    pub tid: u64,
    pub generation: u64,
    pub phase: DispatcherPhase,
    pub independent: bool,
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(resources) = &mut self.resources {
            resources.clear_handles();
        }
    }
}

pub struct Generation {
    pub vm: Arc<Vm>,
    pub fetch: Arc<FetchPages>,
    pub metrics: Option<Arc<Metrics>>,
}

struct Inventory {
    mappings: crate::coherence::Mappings,
    generation: Option<Generation>,
    slots: BTreeMap<u64, Slot>,
    next_slot: u64,
    pub next_source_id: u64,
    leases: usize,
    prepares: usize,
    closed: bool,
    serial: u64,
}

/// No thread owns an Arc<Process>: install this in one process-global OnceLock.
/// A host stack keeps only a non-owning process reference and scalar slot ID.
pub struct Process {
    inventory: Mutex<Inventory>,
    host_gate: AtomicUsize,
}

impl Process {
    fn enter(&self) -> HostOperation<'_> {
        loop {
            let count = self.host_gate.load(Ordering::Acquire);
            if count & COPY_WINDOW != 0 {
                std::hint::spin_loop();
                continue;
            }
            assert!(count < COPY_WINDOW - 1);
            if self
                .host_gate
                .compare_exchange_weak(count, count + 1, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return HostOperation(&self.host_gate);
            }
        }
    }
    fn lock(&self) -> InventoryGuard<'_> {
        let operation = self.enter();
        InventoryGuard {
            guard: Some(self.inventory.lock().unwrap()),
            _operation: operation,
        }
    }
    /// Block new inventory access and drain ALL in-flight operations, including
    /// mutex waiters, before native copying. No Rust mutex/condvar is inherited
    /// locked or with an absent sibling waiter. Fatal native progress is intact.
    pub fn freeze_copy_window(&self) {
        {
            let inv = self.lock();
            assert!(inv.closed && inv.leases == 0 && inv.prepares == 0 && inv.generation.is_none());
        }
        let previous = self.host_gate.fetch_or(COPY_WINDOW, Ordering::AcqRel);
        assert_eq!(previous & COPY_WINDOW, 0);
        while self.host_gate.load(Ordering::Acquire) != COPY_WINDOW {
            std::hint::spin_loop();
        }
        witness::record(witness::COPY_WINDOW_FROZEN, 0, 0, 0);
    }
    /// First runtime operation on BOTH libthr returns, before any lock/rebuild.
    pub fn thaw_copy_window(&self) {
        self.host_gate.store(0, Ordering::Release);
        witness::record(witness::COPY_WINDOW_THAWED, 0, 0, 0);
    }

    pub fn new(generation: Generation) -> Self {
        Self {
            inventory: Mutex::new(Inventory {
                mappings: crate::coherence::Mappings::startup(),
                generation: Some(generation),
                slots: BTreeMap::new(),
                next_slot: 1,
                next_source_id: 1,
                leases: 0,
                prepares: 0,
                closed: false,
                serial: 1,
            }),
            host_gate: AtomicUsize::new(0),
        }
    }

    pub fn insert(&self, tid: u64, cpu: Vcpu, resources: Box<dyn Resources>) -> Result<u64, u64> {
        let mut inv = self.lock();
        if inv.closed && inv.prepares == 0 {
            return Err(16);
        }
        let id = inv.next_slot;
        inv.next_slot = id.checked_add(1).ok_or(92u64)?;
        inv.next_source_id = inv
            .next_source_id
            .max(cpu.cpu.source_id.checked_add(1).ok_or(92u64)?);
        let continuation = CpuSnapshot::save(&cpu.cpu);
        inv.slots.insert(
            id,
            Slot {
                id,
                tid,
                registration_generation: 0,
                continuation,
                phase: DispatcherPhase::Ready,
                event_cursor: 0,
                cpu: Some(cpu),
                resources: Some(resources),
            },
        );
        Ok(id)
    }

    pub fn context(&self, id: u64) -> *mut XiCtx {
        self.lock().slots[&id].resources.as_ref().unwrap().context() as *mut XiCtx
    }

    pub fn access(&self, id: u64) -> Access<'_> {
        Access {
            process: self,
            id,
            service: None,
        }
    }

    pub fn access_serviced(
        &self,
        id: u64,
        service: fn(&Process, u64) -> Result<(), u64>,
    ) -> Access<'_> {
        Access {
            process: self,
            id,
            service: Some(service),
        }
    }
    pub fn members(&self) -> Vec<Member> {
        self.lock()
            .slots
            .values()
            .map(|s| Member {
                id: s.id,
                tid: s.tid,
                generation: s.registration_generation,
                phase: s.phase.clone(),
                independent: s.cpu.is_some()
                    && s.resources.as_ref().is_some_and(|r| r.tokens_drained()),
            })
            .collect()
    }
    pub fn bind_identity(&self, id: u64, tid: u64, generation: u64) -> Result<(), u64> {
        let mut inv = self.lock();
        let s = inv.slots.get_mut(&id).ok_or(3u64)?;
        if s.tid != tid
            || generation == 0
            || (s.registration_generation != 0 && s.registration_generation != generation)
        {
            return Err(92);
        }
        s.registration_generation = generation;
        Ok(())
    }
    pub fn registration_ptr(&self, id: u64) -> u64 {
        core::ptr::from_ref(
            self.lock().slots[&id]
                .resources
                .as_ref()
                .unwrap()
                .registration(),
        ) as u64
    }

    pub fn attach_current(&self, id: u64) {
        self.lock().slots[&id]
            .resources
            .as_ref()
            .unwrap()
            .attach_current();
    }

    pub fn take_pending(&self, id: u64) -> bool {
        self.lock().slots[&id]
            .resources
            .as_ref()
            .unwrap()
            .take_pending()
    }

    pub fn service_pending(&self, id: u64) -> bool {
        let inv = self.lock();
        // A returning ACTIVE_CALL can race disposal/rebuild while resources
        // are outside the inventory. Enter lifecycle service without touching
        // them whenever admission is closed or the slot/resources are absent.
        if inv.closed {
            return true;
        }
        let Some(slot) = inv.slots.get(&id) else {
            return true;
        };
        // The first QUIESCE learns K's registration generation. It must run
        // even if REGISTER/child FINISH already published an idle word.
        slot.registration_generation == 0
            || slot.resources.as_ref().is_none_or(|r| r.service_pending())
    }

    pub fn registration(&self, id: u64) -> xi_abi::XiRegistration {
        *self.lock().slots[&id]
            .resources
            .as_ref()
            .unwrap()
            .registration()
    }

    pub fn remove_current(&self, id: u64) {
        let _operation = self.enter();
        let slot = self.inventory.lock().unwrap().slots.remove(&id).unwrap();
        slot.resources.as_ref().unwrap().detach_current();
        drop(slot); // kernel guest431/PREPARE failure must already revoke eligibility
    }

    pub fn reports(
        &self,
        vm: &Vm,
        cpu: &Vcpu,
        phase: u64,
        calls: u64,
    ) -> Vec<(u32, u64, u64, u64)> {
        let metrics = self.lock().generation.as_ref().unwrap().metrics.clone();
        metrics
            .map(|m| m.reports(vm, cpu, phase, calls))
            .unwrap_or_default()
    }

    pub fn startup_shared_code(&self) {
        self.lock().mappings.startup_shared_code();
    }

    pub fn shared_exec_ever(&self) -> bool {
        self.lock().mappings.shared_exec_ever()
    }

    /// Serialize approval classification with provenance changes. The native
    /// permission query does not borrow an engine or acquire fetch/cache locks.
    pub fn query_fetch(
        &self,
        page: u64,
        query: impl FnOnce(u64) -> x86jit_core::FetchVerdict,
    ) -> x86jit_core::FetchVerdict {
        let mut inv = self.lock();
        let verdict = query(page);
        if verdict == x86jit_core::FetchVerdict::Allow {
            inv.mappings.fetch_approved(page);
        }
        verdict
    }

    pub fn mapping_begin(&self, code: u64, args: [u64; 6]) -> Option<u64> {
        self.lock().mappings.begin(code, args)
    }

    pub fn mapping_complete(
        &self,
        code: u64,
        args: [u64; 6],
        result: u64,
        failed: bool,
        call: Option<u64>,
    ) -> crate::coherence::Invalidation {
        self.lock()
            .mappings
            .complete(code, args, result, failed, call)
    }

    pub fn invalidate(&self, vm: &Vm) {
        self.invalidate_range(vm, 0, u64::MAX, false);
    }

    pub fn mapping_dynlib_complete(
        &self,
        code: u64,
        record: Option<&xi_abi::XiDynlibRecord>,
        sequence: u64,
        failed: bool,
        restarted: bool,
        call: Option<u64>,
    ) -> crate::coherence::Invalidation {
        self.lock()
            .mappings
            .dynlib_complete(code, record, sequence, failed, restarted, call)
    }

    pub fn mapping_release_complete(
        &self,
        range: Option<(u64, u64)>,
        checked: bool,
        failed: bool,
        call: Option<u64>,
    ) -> crate::coherence::Invalidation {
        self.lock()
            .mappings
            .release_complete(range, checked, failed, call)
    }

    pub fn invalidate_range(&self, vm: &Vm, start: u64, end: u64, only_if_tracked: bool) {
        // No generation reset can pass zero leases while this scope is active.
        let fetch = Arc::clone(&self.lock().generation.as_ref().unwrap().fetch);
        fetch.invalidate_range(vm, start, end, only_if_tracked);
    }

    pub fn retain_vm(&self) -> Arc<Vm> {
        Arc::clone(&self.lock().generation.as_ref().unwrap().vm)
    }

    pub fn child_code_pages(&self) -> Vec<u64> {
        let fetch = Arc::clone(&self.lock().generation.as_ref().unwrap().fetch);
        fetch.child_code_pages()
    }

    pub fn new_thread(&self, seed: CpuSnapshot, start: &xi_abi::XiStart) -> Result<Vcpu, u64> {
        let inv = self.lock();
        if inv.closed && inv.prepares == 0 {
            return Err(16);
        }
        let vm = &inv.generation.as_ref().unwrap().vm;
        let mut cpu = x86jit_core::CpuState::default();
        seed.restore(&mut cpu);
        // start_thread retains fresh VM identity/configuration for a NEW thread.
        Ok(crate::run::start_thread(vm, cpu, start))
    }

    pub fn begin_prepare(&self) -> Result<(), u64> {
        let mut inv = self.lock();
        if inv.closed {
            return Err(16);
        }
        inv.prepares += 1;
        Ok(())
    }
    pub fn end_prepare(&self) {
        let mut inv = self.lock();
        assert!(inv.prepares != 0);
        inv.prepares -= 1;
    }
    pub fn is_disposed(&self) -> bool {
        self.lock().generation.is_none()
    }

    pub fn leases(&self) -> usize {
        self.lock().leases
    }

    /// Close admission first; never wait for a blocked guest call to complete.
    /// The caller arranges durable kernel attention and member ACKs separately.
    pub fn close(&self) {
        self.lock().closed = true;
    }

    pub fn reopen(&self) {
        let mut inv = self.lock();
        assert!(inv.generation.is_some());
        assert_eq!(
            inv.slots.values().filter(|s| s.cpu.is_some()).count() + inv.leases,
            inv.slots.len()
        );
        inv.closed = false;
    }

    /// Called only after accepted kernel membership/token freeze. Adapter
    /// availability is checked BEFORE any destructive step. No destructor/join
    /// runs under the inventory mutex. No Arc count is forged or forgotten.
    pub fn dispose(
        &self,
        adapter: &mut impl adapter::RuntimeAdapter,
    ) -> Result<adapter::JoinReport, adapter::Unavailable> {
        adapter.available()?;
        let (generation, cpus, mut resources) = {
            let mut inv = self.lock();
            if !inv.closed || inv.leases != 0 || inv.prepares != 0 {
                return Err(adapter::Unavailable::OwnersRemain);
            }
            if !inv
                .slots
                .values()
                .all(|s| s.resources.as_ref().is_some_and(|r| r.tokens_drained()))
            {
                return Err(adapter::Unavailable::OwnersRemain);
            }
            // get_mut excludes external strong AND weak VM owners. Failure
            // leaves the live generation intact for rollback, not default Drop.
            if Arc::get_mut(
                &mut inv
                    .generation
                    .as_mut()
                    .ok_or(adapter::Unavailable::OwnersRemain)?
                    .vm,
            )
            .is_none()
            {
                return Err(adapter::Unavailable::OwnersRemain);
            }
            // Creation is now quiescent, including failed/prepared/dropped
            // vCPUs. Surviving slots alone cannot describe this high-water mark.
            inv.next_source_id = inv
                .generation
                .as_ref()
                .unwrap()
                .vm
                .next_source_id()
                .ok_or(adapter::Unavailable::IdentityExhausted)?;
            // Snapshot rows describe the retained fieldwise state at zero leases,
            // including active/completed/held peers; no XI pointers are reported.
            witness::record(witness::MEMBERS, inv.serial, 0, inv.slots.len() as u64);
            witness::record(witness::LEASES, inv.serial, 0, inv.leases as u64);
            for slot in inv.slots.values() {
                witness::record(
                    witness::SNAPSHOT,
                    inv.serial,
                    slot.id,
                    slot.continuation.source_id,
                );
                witness::record(witness::LEASE_RELEASED, inv.serial, slot.id, 0);
            }
            let resources = inv
                .slots
                .values_mut()
                .map(|s| (s.id, s.resources.take().unwrap()))
                .collect::<Vec<_>>();
            let cpus = inv
                .slots
                .values_mut()
                .filter_map(|s| s.cpu.take())
                .collect::<Vec<_>>();
            (
                inv.generation
                    .take()
                    .ok_or(adapter::Unavailable::OwnersRemain)?,
                cpus,
                resources,
            )
        };
        // These retained callbacks are process-owned, never sleeping-stack
        // owners. The kernel has frozen tokens/builds before this clearing.
        for (_, resource) in &mut resources {
            resource.clear_handles();
        }
        {
            let mut inv = self.lock();
            for (id, resource) in resources {
                inv.slots.get_mut(&id).unwrap().resources = Some(resource);
            }
        }
        drop(cpus);
        let Generation { vm, fetch, metrics } = generation;
        drop(metrics); // includes concrete backend/observer owners
        drop(fetch); // the VM policy's final fetch owner dies during shutdown
        let vm = Arc::try_unwrap(vm)
            .unwrap_or_else(|_| unreachable!("exclusive VM checked under closed admission"));
        let report = adapter.shutdown(vm)?;
        if report.outstanding_handles != 0 {
            return Err(adapter::Unavailable::InvalidShutdownReport);
        }
        witness::record(
            witness::SHUTDOWN_WORKERS,
            self.lock().serial,
            0,
            report.workers_joined as u64,
        );
        witness::record(
            witness::SHUTDOWN_CANCELLED,
            self.lock().serial,
            0,
            report.jobs_cancelled as u64,
        );
        witness::record(
            witness::SHUTDOWN_HANDLES,
            self.lock().serial,
            0,
            report.outstanding_handles as u64,
        );
        witness::record(
            witness::DISPOSED,
            self.lock().serial,
            0,
            report.workers_joined as u64,
        );
        Ok(report)
    }

    /// Rebuild while closed. Restores all parent rows, including active calls
    /// and held peers; their kernel operations/632 requests are untouched.
    pub fn rebuild(
        &self,
        generation: Generation,
        adapter: &mut impl adapter::RuntimeAdapter,
    ) -> Result<(), adapter::Unavailable> {
        adapter.available()?;
        let (records, next) = {
            let inv = self.lock();
            if !inv.closed || inv.leases != 0 || inv.generation.is_some() {
                return Err(adapter::Unavailable::OwnersRemain);
            }
            (
                inv.slots
                    .values()
                    .map(|s| (s.id, s.continuation.clone()))
                    .collect::<Vec<_>>(),
                inv.next_source_id,
            )
        };
        adapter.reserve_source_ids(&generation.vm, next)?;
        let mut cpus = Vec::with_capacity(records.len());
        for (id, record) in records {
            let mut cpu = adapter.new_vcpu_with_source_id(
                &generation.vm,
                record.source_id,
                record.cpuid_overrides.clone(),
            )?;
            record.restore(&mut cpu.cpu);
            if crate::m3_witness::enabled() || cfg!(test) {
                witness::record(
                    witness::RESTORED_SOURCE,
                    self.lock().serial + 1,
                    id,
                    cpu.cpu.source_id,
                );
                witness::record(
                    witness::RESTORED_CONFIG,
                    self.lock().serial + 1,
                    id,
                    u64::from(cpu.cpu.cpuid_overrides == record.cpuid_overrides)
                        | (u64::from(cpu.cpu.cpu_source.as_ref().is_some_and(|s| {
                            s.read_tsc(cpu.cpu.source_id).aux
                                == crate::cpu::processor_slot(record.source_id)
                        })) << 1)
                        | (u64::from(
                            cpu.cpu.cpuid_table.is_some()
                                && cpu.cpu.cpuid(1, 0).ebx >> 24
                                    == crate::cpu::processor_slot(record.source_id),
                        ) << 2),
                );
                witness::record(
                    witness::RESTORED_POLICY,
                    self.lock().serial + 1,
                    id,
                    u64::from(generation.vm.precise_split_stores())
                        | (u64::from(
                            generation.vm.x87_pointer_model() == x86jit_core::X87PointerModel::Amd,
                        ) << 1)
                        | (u64::from(
                            cpu.cpu.x87_pointer_model == x86jit_core::X87PointerModel::Amd,
                        ) << 2),
                );
            }
            cpus.push((id, cpu));
        }
        for (id, cpu) in &cpus {
            let mut resource = self
                .lock()
                .slots
                .get_mut(id)
                .unwrap()
                .resources
                .take()
                .unwrap();
            resource.bind(cpu);
            self.lock().slots.get_mut(id).unwrap().resources = Some(resource);
        }
        let mut inv = self.lock();
        for (id, cpu) in cpus {
            inv.slots.get_mut(&id).unwrap().cpu = Some(cpu);
        }
        inv.generation = Some(generation);
        inv.serial = inv
            .serial
            .checked_add(1)
            .ok_or(adapter::Unavailable::IdentityExhausted)?;
        let (serial, count) = (inv.serial, inv.slots.len() as u64);
        drop(inv);
        witness::record(witness::REBUILT, serial, 0, count);
        Ok(())
    }

    /// After libthr child repair, with no inventory lock held over fork. Drop
    /// absent project rows, never copied pthread handles/stacks/TLS/destructors.
    /// Fresh caller resources are mandatory; parent registrations are not copied.
    pub fn child_survivor(&self, caller: u64, tid: u64, resources: Box<dyn Resources>) {
        let removed = {
            let mut inv = self.lock();
            assert!(inv.closed && inv.leases == 0 && inv.generation.is_none());
            // Sibling mapping calls do not survive in this copying child.
            // Parent provenance/call accounting remains intact across rebuilds.
            inv.mappings.copying_child();
            let mut survivor = inv.slots.remove(&caller).unwrap();
            let mut removed = std::mem::take(&mut inv.slots);
            survivor.tid = tid;
            survivor.registration_generation = 0;
            survivor.phase = DispatcherPhase::Ready;
            survivor.event_cursor = 0;
            // Save the old caller allocation with absent rows for explicit Drop.
            let old = survivor.resources.replace(resources);
            inv.slots.insert(caller, survivor);
            (std::mem::take(&mut removed), old)
        };
        drop(removed); // Resources::Drop must not mutate current-thread TLS
        self.attach_current(caller);
    }
}

const COPY_WINDOW: usize = 1 << (usize::BITS - 1);
struct HostOperation<'a>(&'a AtomicUsize);
impl Drop for HostOperation<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}
struct InventoryGuard<'a> {
    guard: Option<MutexGuard<'a, Inventory>>,
    _operation: HostOperation<'a>,
}
impl Deref for InventoryGuard<'_> {
    type Target = Inventory;
    fn deref(&self) -> &Inventory {
        self.guard.as_ref().unwrap()
    }
}
impl DerefMut for InventoryGuard<'_> {
    fn deref_mut(&mut self) -> &mut Inventory {
        self.guard.as_mut().unwrap()
    }
}
impl Drop for InventoryGuard<'_> {
    fn drop(&mut self) {
        drop(self.guard.take()); /* then the operation leaves the gate */
    }
}

pub struct Access<'a> {
    process: &'a Process,
    id: u64,
    service: Option<fn(&Process, u64) -> Result<(), u64>>,
}
impl EngineAccess for Access<'_> {
    fn with<T>(&mut self, f: impl FnOnce(&Vm, &mut Vcpu) -> T) -> T {
        let (vm, mut cpu, mut resources) = {
            let mut inv = self.process.lock();
            while inv.closed {
                if let Some(service) = self.service {
                    drop(inv);
                    service(self.process, self.id).expect("host-only lifecycle service");
                    inv = self.process.lock();
                } else {
                    drop(inv);
                    std::thread::yield_now();
                    inv = self.process.lock();
                }
            }
            let vm = Arc::clone(&inv.generation.as_ref().unwrap().vm);
            let slot = inv.slots.get_mut(&self.id).unwrap();
            let cpu = slot.cpu.take().expect("one dispatcher per slot");
            let resources = slot.resources.take().unwrap();
            inv.leases += 1;
            (vm, cpu, resources)
        };
        resources.clear_handles();
        resources.bind(&cpu);
        let result = f(&vm, &mut cpu);
        // Retained handles return to the process-owned slot. Disposal clears
        // them before vCPU destruction; the sleeping host stack owns none.
        let continuation = CpuSnapshot::save(&cpu.cpu);
        drop(vm);
        let mut inv = self.process.lock();
        let slot = inv.slots.get_mut(&self.id).unwrap();
        slot.continuation = continuation;
        slot.cpu = Some(cpu);
        slot.resources = Some(resources);
        inv.leases -= 1;
        let (serial, leases, source) = (
            inv.serial,
            inv.leases,
            inv.slots[&self.id].continuation.source_id,
        );
        drop(inv);
        witness::record(witness::SNAPSHOT, serial, self.id, source);
        witness::record(witness::LEASE_RELEASED, serial, self.id, 0);
        witness::record(witness::LEASES, serial, 0, leases as u64);
        result
    }

    fn context_override(&self) -> Option<*mut XiCtx> {
        Some(self.process.context(self.id))
    }
    fn event_cursor(&self) -> Option<u64> {
        Some(self.process.lock().slots[&self.id].event_cursor)
    }
    fn set_event_cursor(&mut self, cursor: u64) {
        self.process
            .lock()
            .slots
            .get_mut(&self.id)
            .unwrap()
            .event_cursor = cursor;
    }
    fn pending_trap(&mut self, rip: u64, form: u32, detail: u32, addr: u64, error: u64, n2: bool) {
        self.process.lock().slots.get_mut(&self.id).unwrap().phase = DispatcherPhase::PendingTrap {
            rip,
            form,
            detail,
            addr,
            error,
            n2,
        };
    }
    fn clear_pending_trap(&mut self) {
        self.process.lock().slots.get_mut(&self.id).unwrap().phase = DispatcherPhase::Ready;
    }
    fn consume_completion(&mut self) {
        let mut inv = self.process.lock();
        inv.slots.get_mut(&self.id).unwrap().phase = DispatcherPhase::Ready;
        let serial = inv.serial;
        drop(inv);
        witness::record(witness::COMPLETION_IMPORTED, serial, self.id, 0);
    }
    fn begin_call(&mut self, number: u64, args: [u64; 6]) {
        let mut inv = self.process.lock();
        let slot = inv.slots.get_mut(&self.id).unwrap();
        assert!(slot.cpu.is_some());
        slot.phase = DispatcherPhase::ActiveCall { number, args };
        let serial = inv.serial;
        drop(inv);
        witness::record(witness::CALL_ENTER, serial, self.id, number as u32 as u64);
    }
    fn complete_call(&mut self) {
        let mut inv = self.process.lock();
        inv.slots.get_mut(&self.id).unwrap().phase = DispatcherPhase::CompletionReady;
        let serial = inv.serial;
        drop(inv);
        witness::record(witness::COMPLETION_READY, serial, self.id, 0);
    }
}

#[cfg(test)]
mod tests;
