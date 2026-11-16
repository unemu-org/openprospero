// SPDX-License-Identifier: BSD-2-Clause
//! Portable dispatch; all process effects are supplied by the forwarder.
use crate::lifecycle::{CpuSnapshot, EngineAccess};
use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};
use publication::ImportReason;
use x86jit_core::{
    AccessKind, AddressPrecision, AddressSpace, CpuState, Exit, FaultAccess, FaultOrigin,
    HostFaultPlatform, Knowledge, Reg, Vcpu, Vm,
};
use xi_abi::*;

#[path = "publication.rs"]
pub mod publication;
pub(crate) use publication::{new_context, publish};

// A dispatcher stop with kind 0 is a successful non-last guest thread exit.
// It is consumed locally and never sent as XI_REPORT_EXIT.
pub const THREAD_EXIT: u32 = 0;

#[derive(Debug, PartialEq, Eq)]
pub enum PageErrorFailure {
    InvalidGuestMap,
    DivergenceN2,
}

pub trait Forwarder {
    // Embedder policy: identity_vm maps every guest-accessible host range.
    // GuestMap performs no host access: outside the low-canonical view P=0;
    // inside its mapped span it violates that invariant (including later mmap).
    // Hole/band are explicitly refused under N2, not inferred natively absent.
    fn has_fetch_policy(&self) -> bool {
        false
    }
    // Verdict is map permission, not hardware P. Embedders without a PTE query
    // conservatively use P=0; the FreeBSD forwarder queries current valid PTEs.
    fn fetch_page_present(&mut self, _page: u64, _verdict: u32) -> Result<bool, PageErrorFailure> {
        Ok(false)
    }
    fn page_error(
        &mut self,
        vm: &Vm,
        exit: &Exit,
        is_fetch: bool,
    ) -> Result<Option<u64>, PageErrorFailure> {
        let Some(meta) = exit.fault_metadata() else {
            return Ok(None);
        };
        if meta.origin() == FaultOrigin::GuestMap {
            let Exit::UnmappedMemory { addr, access, .. } = exit else {
                return Err(PageErrorFailure::InvalidGuestMap);
            };
            let Knowledge::Known(linear) = meta.linear_address() else {
                return Err(PageErrorFailure::InvalidGuestMap);
            };
            if linear.space() != AddressSpace::Linear
                || linear.precision() != AddressPrecision::ExactByte
                || linear.value() != *addr
                || meta.raw_host_fault().is_some()
                || is_fetch != (*access == AccessKind::Execute)
            {
                return Err(PageErrorFailure::InvalidGuestMap);
            }
            let addr = linear.value();
            // High-half kernel addresses are not covered by the user-view
            // absence invariant. Noncanonical references use #GP, not #PF.
            if addr >= 1 << 47 {
                return Ok(None);
            }
            if (XI_HOST_HOLE_LO..XI_HOST_HOLE_HI).contains(&addr)
                || (XI_HOST_BAND_LO..XI_HOST_BAND_HI).contains(&addr)
            {
                return Err(PageErrorFailure::DivergenceN2);
            }
            if (vm.mem.guest_base()..vm.mem.size()).contains(&addr) {
                // U3: policy refusals have GuestMap origin but carry an explicit
                // denial verdict. This is fetch evidence only, never data access.
                if is_fetch && self.has_fetch_policy() {
                    if let Some(verdict) = fetch_policy_refusal(vm, exit) {
                        let present = self.fetch_page_present(addr & !4095, verdict)?;
                        if present && verdict == XI_FETCH_NOT_PRESENT {
                            return Err(PageErrorFailure::InvalidGuestMap);
                        }
                        return Ok(Some(20 | u64::from(present)));
                    }
                }
                return Err(PageErrorFailure::InvalidGuestMap);
            }
            // P/RSVD/PK=0; W/R from the faulting access; guest U/S=1;
            // I/D from fetch intent. No partial engine projection is promoted.
            return Ok(Some(
                4 | if *access == AccessKind::Write { 2 } else { 0 }
                    | if is_fetch { 16 } else { 0 },
            ));
        }
        let Some(raw) = meta.raw_host_fault() else {
            return Ok(None);
        };
        if raw.platform == HostFaultPlatform::FreeBsdAarch64 {
            return Ok(project_arm64_page_error(
                raw,
                meta.origin(),
                match meta.transfer_access() {
                    Knowledge::Known(access) => Some(access),
                    _ => None,
                },
                is_fetch,
            ));
        }
        if raw.platform != HostFaultPlatform::FreeBsdX86_64 || raw.trap_number != Some(12) {
            return Ok(None);
        }
        Ok(raw.error_code.map(|error| {
            let transfer = match meta.transfer_access() {
                Knowledge::Known(access) => Some(access),
                _ => None,
            };
            project_host_page_error(error, meta.origin(), transfer, is_fetch)
        }))
    }
    // Default to the original always-service protocol for embedders that do
    // not implement the return-published word plus durable ASYNC notification.
    fn service_pending(&self) -> bool {
        true
    }
    // ASYNC can mean suspension with an empty guest signal queue. Hints never
    // authorize execution; always checkpoint and poll the durable queue.
    fn take_signal_hint(&mut self) -> bool {
        false
    }
    // Portable embedders have no kernel suspension requests. Every live XI
    // forwarder must override this with CTL8, even without guest signal delivery.
    fn checkpoint(&mut self, _ctx: *mut XiCtx) -> Result<(), u64> {
        Ok(())
    }
    fn sig_deliver(&mut self, _expected: u64, _ctx: *mut XiCtx) -> Result<(), u64> {
        Ok(())
    }
    fn invalidate_code(&mut self, vm: &Vm) {
        invalidate_code(vm, || {});
    }
    // Fresh/exclusive placements can skip ranges without tracked code. Portable
    // embedders without that tracker conservatively issue a victim-free range call.
    fn invalidate_code_range(&mut self, vm: &Vm, start: u64, end: u64, _only_if_tracked: bool) {
        invalidate_code_range(vm, start, end, || {});
    }
    // Portable embedders without a process tracker keep unknown provenance.
    fn shared_exec_ever(&self) -> bool {
        true // Portable embedders have no process-owned executable history.
    }
    fn mapping_begin(&mut self, _code: u64, _args: [u64; 6]) -> Option<u64> {
        None
    }
    fn mapping_complete(
        &mut self,
        code: u64,
        args: [u64; 6],
        result: u64,
        failed: bool,
        _call: Option<u64>,
    ) -> crate::coherence::Invalidation {
        crate::coherence::Mappings::default().complete(code, args, result, failed, None)
    }
    // Called outside the engine scope, after the completion checkpoint. Old
    // kernels/portable embedders return no record and keep the full fallback.
    fn dynlib_record(&mut self, _sequence: u64) -> Option<XiDynlibRecord> {
        None
    }
    fn mapping_dynlib_complete(
        &mut self,
        code: u64,
        record: Option<&XiDynlibRecord>,
        sequence: u64,
        failed: bool,
        restarted: bool,
        _call: Option<u64>,
    ) -> crate::coherence::Invalidation {
        // A portable embedder may implement mapping_begin but omit this new
        // method. Its call token belongs to its own inventory, never a fresh one.
        crate::coherence::Mappings::default()
            .dynlib_complete(code, record, sequence, failed, restarted, None)
    }
    fn mapping_release_complete(
        &mut self,
        _range: Option<(u64, u64)>,
        _checked: bool,
        failed: bool,
        _call: Option<u64>,
    ) -> crate::coherence::Invalidation {
        crate::coherence::Mappings::default().release_complete(None, _checked, failed, None)
    }
    fn native_exit(&mut self, status: u64) -> !;
    // Err must leave no prepared kernel waiter; finish_thread reaps any host owner.
    fn prepare_thread(&mut self, _seed: CpuSnapshot) -> Result<u64, u64> {
        Err(78)
    }
    fn finish_thread(&mut self, _failed: bool) {}
    // Host-only service, including between CHECKPOINT EINTR and retry. This
    // never releases a guest632 hold and runs with no engine lease/borrow.
    fn lifecycle_service(&mut self, _ctx: *mut XiCtx) -> Result<(), u64> {
        Ok(())
    }
    fn shared_fork(
        &mut self,
        _flags: u64,
        _seed: CpuSnapshot,
        _ctx: *mut XiCtx,
    ) -> Result<(), u64> {
        Err(crate::lifecycle::XI_LIFECYCLE_PROTOCOL)
    }
    fn copying_fork(&mut self, _code: u64, _args: [u64; 6], _ctx: *mut XiCtx) -> Result<(), u64> {
        Err(crate::lifecycle::XI_LIFECYCLE_PROTOCOL)
    }
    fn terminal_exec(&mut self, args: [u64; 6], ctx: *mut XiCtx) -> Result<bool, u64> {
        Ok(self
            .forward((u64::from(XI_TAG_GUEST) << XI_TAG_SHIFT) | 59, args, ctx)
            .2)
    }
    fn forward(&mut self, number: u64, args: [u64; 6], ctx: *mut XiCtx) -> (u64, u64, bool);
    fn raise_trap(&mut self, form: u32, detail: u32, addr: u64, ctx: *mut XiCtx)
        -> Result<(), u64>;
    fn report(&mut self, kind: u32, a: u64, b: u64, c: u64);
    fn c1_reports(&mut self, _vm: &Vm, _vcpu: &Vcpu, _phase: u64, _calls: u64) {}
}

/// Inside the identity span, the engine's provisional P bit encodes its denial
/// verdict, not hardware PTE validity. A GuestMap fetch-byte exit with this marker
/// comes from the installed policy. Never qualify a data/host/unknown exit.
pub(crate) fn fetch_policy_refusal(vm: &Vm, exit: &Exit) -> Option<u32> {
    let Exit::UnmappedMemory {
        addr,
        access: AccessKind::Execute,
        ..
    } = exit
    else {
        return None;
    };
    let meta = exit.fault_metadata()?;
    let Knowledge::Known(linear) = meta.linear_address() else {
        return None;
    };
    if meta.origin() != FaultOrigin::GuestMap
        || meta.raw_host_fault().is_some()
        || linear.space() != AddressSpace::Linear
        || linear.precision() != AddressPrecision::ExactByte
        || linear.value() != *addr
        || !(vm.mem.guest_base()..vm.mem.size()).contains(addr)
        || meta.access() != Knowledge::Known(FaultAccess::Execute)
        || meta.transfer_access() != Knowledge::Known(FaultAccess::Execute)
        || meta.transfer_size() != Knowledge::Known(1)
        || meta.transfer_unit() != x86jit_core::TransferUnit::FetchByte
        || !matches!(meta.instruction_rip(), Knowledge::Known(_))
    {
        return None;
    }
    let projection = meta.page_fault_projection()?;
    if !projection.is_fetch() {
        return None;
    }
    Some(if projection.error_code().bit(0)? {
        XI_FETCH_PROTECTION
    } else {
        XI_FETCH_NOT_PRESENT
    })
}

// Project only architecturally classified lower-EL aborts. ESR/FAR remain
// separately labelled host evidence. Alignment/external/debug aborts never
// acquire a made-up x86 #PF code.
fn project_arm64_page_error(
    raw: &x86jit_core::RawHostFault,
    origin: FaultOrigin,
    transfer: Option<FaultAccess>,
    is_fetch: bool,
) -> Option<u64> {
    let esr = raw.esr?;
    raw.fault_address?;
    let ec = (esr >> 26) & 63;
    if !matches!(ec, 0x20 | 0x24) || esr & (1 << 10) != 0 {
        return None;
    }
    let present = match esr & 63 {
        4..=7 => 0,   // translation fault, including PROT_NONE
        12..=15 => 1, // permission fault on a present mapping
        _ => return None,
    };
    let write = if ec == 0x24 && esr & (1 << 6) != 0 {
        2
    } else {
        0
    };
    Some(project_host_page_error(
        present | write,
        origin,
        transfer,
        is_fetch,
    ))
}

fn project_host_page_error(
    error: u64,
    origin: FaultOrigin,
    transfer: Option<FaultAccess>,
    is_fetch: bool,
) -> u64 {
    // Routed cross-page stores preflight with a read/CAS before writing.
    // Its raw W/R describes the probe, while the guest transfer is a write.
    // Keep raw P; qualify W/R from the engine's actual failing transfer only
    // for HostAccess. RMW read faults retain Read even though the operand is RW.
    let write = match (origin, transfer) {
        (FaultOrigin::HostAccess, Some(FaultAccess::Write)) => 2,
        (FaultOrigin::HostAccess, Some(FaultAccess::Read | FaultAccess::Execute)) => 0,
        _ => error & 2,
    };
    (error & 1) | write | 4 | if is_fetch { 16 } else { 0 }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Stop {
    pub kind: u32,
    pub rip: u64,
    pub detail: u64,
}

// Private protocol diagnostics carried in EXIT/EXCEPTION detail, not XI enums.
const XI_BAD_RETURN: u64 = 0x5230_0001;
const XI_BAD_CONTEXT: u64 = 0x5230_0002;
const XI_BAD_EVENT_ORDER: u64 = 0x5230_0003;
const XI_DELIVERY_FAILED: u64 = 0x5230_0004;
const XI_CHECKPOINT_FAILED: u64 = 0x5230_0005;
const XI_PAGE_ERROR_UNAVAILABLE: u64 = 0x5230_0006;
const XI_BAD_GUEST_MAP: u64 = 0x5230_0007;
const XI_GUEST_MAP_N2: u64 = 0x5230_0008;

fn protocol_stop(vcpu: &Vcpu, detail: u64) -> Stop {
    Stop {
        kind: XI_EXIT_EXCEPTION,
        rip: vcpu.reg(Reg::Rip),
        detail,
    }
}

unsafe fn import(ctx: *mut XiCtx, vcpu: &mut Vcpu, reason: ImportReason) -> Result<(), Stop> {
    publication::import(ctx, vcpu, reason).map_err(|_| protocol_stop(vcpu, XI_BAD_CONTEXT))
}

/// Call only after the current engine/forwarding transaction and all host
/// cleanup have returned normally. The shared image is observation-only: even
/// success must never import it into CpuState (notably AMD latent x87 state).
unsafe fn checkpoint(
    engine: &mut impl EngineAccess,
    ctx: *mut XiCtx,
    flags: u32,
    forwarder: &mut impl Forwarder,
) -> Result<(), Stop> {
    loop {
        forwarder
            .lifecycle_service(ctx)
            .map_err(|_| engine.with(|_, cpu| protocol_stop(cpu, XI_CHECKPOINT_FAILED)))?;
        engine.with(|_, vcpu| {
            publish(ctx, vcpu, flags, vcpu.reg(Reg::Rip), false);
            write_volatile(addr_of_mut!((*ctx).xc_pad0), 0);
        });
        crate::m3_witness::suspend_boundary(ctx);
        let result = forwarder.checkpoint(ctx);
        if read_volatile(addr_of!((*ctx).xc_ret)) != 0 {
            return Err(engine.with(|_, cpu| protocol_stop(cpu, XI_BAD_RETURN)));
        }
        match result {
            Ok(()) => return Ok(()),
            // Service a lifecycle before retrying a still-owned guest hold.
            Err(4) => continue,
            Err(_) => return Err(engine.with(|_, cpu| protocol_stop(cpu, XI_CHECKPOINT_FAILED))),
        }
    }
}

/// Gate a returned call before marking/importing its completion. Unlike the
/// ordinary execution checkpoint, CTL8 observes K's mailbox in place: publishing
/// the old vCPU here would destroy the only completion, including restart/417.
/// Lifecycle service may dispose/rebuild the engine while this thread waits;
/// neither an engine lease nor a borrowed engine object crosses the wait.
unsafe fn completion_checkpoint(
    ctx: *mut XiCtx,
    forwarder: &mut impl Forwarder,
) -> Result<(), u64> {
    // Committed417 retains its typed completion transaction for the M3t-2
    // import witness. Ordinary idle returns need no CTL8 or REPORT17.
    if !forwarder.service_pending()
        && read_volatile(addr_of!((*ctx).xc_aux[1])) != XI_SIGRETURN_COMMITTED
    {
        return Ok(());
    }
    loop {
        forwarder.lifecycle_service(ctx)?;
        crate::m3_witness::completion_boundary(ctx);
        match forwarder.checkpoint(ctx) {
            Err(4) => continue,
            result => return result,
        }
    }
}

unsafe fn drain(
    engine: &mut impl EngineAccess,
    ctx: *mut XiCtx,
    flags: u32,
    last: &mut u64,
    forwarder: &mut impl Forwarder,
) -> Result<(), Stop> {
    let hinted = forwarder.take_signal_hint();
    if !hinted && !forwarder.service_pending() {
        return Ok(());
    }
    loop {
        checkpoint(engine, ctx, flags, forwarder)?;
        engine.with(|_, vcpu| publish(ctx, vcpu, flags, vcpu.reg(Reg::Rip), false));
        match forwarder.sig_deliver(0, ctx) {
            Ok(()) => {}
            // A sibling may admit a lifecycle after CHECKPOINT. O4 rejects
            // this uncommitted delivery; service the gate and republish before
            // retrying, without importing a context or advancing the cursor.
            Err(16) => continue,
            Err(_) => return Err(engine.with(|_, cpu| protocol_stop(cpu, XI_DELIVERY_FAILED))),
        }
        match read_volatile(addr_of!((*ctx).xc_ret)) {
            0 => {
                checkpoint(engine, ctx, flags, forwarder)?;
                if forwarder.take_signal_hint() {
                    continue;
                }
                return Ok(());
            }
            XI_RET_CONTEXT => {
                engine.with(|_, vcpu| {
                    let sequence = read_volatile(addr_of!((*ctx).xc_event_seq));
                    if *last == u64::MAX || sequence != *last + 1 {
                        return Err(protocol_stop(vcpu, XI_BAD_EVENT_ORDER));
                    }
                    if read_volatile(addr_of!((*ctx).xc_state_kind)) != XI_STATE_ASYNC {
                        return Err(protocol_stop(vcpu, XI_BAD_CONTEXT));
                    }
                    import(ctx, vcpu, ImportReason::SignalContext)?;
                    if flags & XI_START_M3_WITNESS != 0 {
                        publish(ctx, vcpu, flags, vcpu.reg(Reg::Rip), false);
                        crate::m3_witness::delivered(ctx, sequence);
                    }
                    *last = sequence;
                    Ok(())
                })?;
            }
            _ => return Err(engine.with(|_, cpu| protocol_stop(cpu, XI_BAD_RETURN))),
        }
    }
}

/// Local address-space coherence after mapping/protection changes, including
/// those issued by a handler. Cross-process invalidation remains a later slice.
fn local_coherence(
    vm: &Vm,
    code: u64,
    args: [u64; 6],
    result: u64,
    failed: bool,
    mapping_call: Option<u64>,
    forwarder: &mut impl Forwarder,
) {
    // Successful exec never returns here; a returning 59 is a precommit
    // failure in the unchanged old image. Do not take cache/fetch locks for it.
    crate::coherence::apply(vm, code, args, result, failed, mapping_call, forwarder);
}

/// Clear approvals under the cache publication epoch, without scanning sparse tags.
pub(crate) fn invalidate_code(vm: &Vm, clear: impl FnOnce()) {
    invalidate_code_range(vm, 0, u64::MAX, clear);
}

pub(crate) fn invalidate_code_range(vm: &Vm, start: u64, end: u64, clear: impl FnOnce()) {
    crate::coherence::COUNTERS.record(start, end);
    let dropped = vm.cache.invalidate_overlapping(start, end, clear);
    // 00400e9: Backend::invalidate_links in x86jit-core/src/vm.rs requires
    // a global slot clear on victims; the JIT still has no reverse slot index.
    // TranslationCache::invalidate_overlapping cancels sources and advances publication.
    if !dropped.is_empty() {
        vm.backend.invalidate_links();
    }
}

/// Seed guest state only. x86jit owns host FP control transitions during execution.
pub fn seed_process_fp(cpu: &mut CpuState, start: &XiStart) {
    cpu.fpu_cw = start.xs_fpucw;
    cpu.mxcsr = start.xs_mxcsr;
}

/// Import the kernel's exec start image before the first guest instruction.
pub fn start_process(vcpu: &mut Vcpu, start: &XiStart) {
    vcpu.set_reg(Reg::Rip, start.xs_rip);
    vcpu.set_reg(Reg::Rsp, start.xs_rsp);
    vcpu.set_reg(Reg::Rdi, start.xs_rdi);
    let mut flags = x86jit_core::Flags::default();
    flags.set_flags16(start.xs_rflags as u16);
    vcpu.set_flags(flags);
    vcpu.set_reg(Reg::FsBase, start.xs_fsbase);
    seed_process_fp(&mut vcpu.cpu, start);
}

/// READ: FreeBSD vm_machdep.c:212,221,653-668. Snapshot the syscall-entry
/// image before the creator's return value/CF can change it. CpuState includes
/// all x87/MXCSR/XMM/YMM state and GS base; no lazy FP state lives outside it.
pub fn thread_seed(vcpu: &Vcpu) -> CpuState {
    let mut seed = vcpu.cpu.clone();
    seed.gpr[XI_GPR_RCX as usize] = vcpu.reg(Reg::R10);
    seed.gpr[XI_GPR_R11 as usize] = vcpu.cpu.rflags() | 0x200;
    seed
}

pub fn start_thread(vm: &Vm, seed: CpuState, start: &XiStart) -> Vcpu {
    let mut vcpu = vm.new_vcpu();
    let source_id = vcpu.cpu.source_id;
    let source = vcpu.cpu.cpu_source.clone();
    let table = vcpu.cpu.cpuid_table.clone();
    let mut overrides = vcpu.cpu.cpuid_overrides.clone();
    // XCR0 is process runtime state; processor-specific leaf overrides are new.
    overrides.xcr0 = seed.cpuid_overrides.xcr0;
    vcpu.cpu = seed;
    // Registers/FP state are inherited; execution-context identity is fresh.
    vcpu.cpu.source_id = source_id;
    vcpu.cpu.cpu_source = source;
    vcpu.cpu.cpuid_table = table;
    vcpu.cpu.cpuid_overrides = overrides;
    crate::cpu::assign_context(&mut vcpu.cpu);
    vcpu.set_reg(Reg::Rbp, 0);
    vcpu.set_reg(Reg::Rip, start.xs_rip);
    vcpu.set_reg(Reg::Rsp, start.xs_rsp);
    vcpu.set_reg(Reg::Rdi, start.xs_rdi);
    vcpu.set_reg(Reg::FsBase, start.xs_fsbase);
    vcpu
}

fn previous_byte(vm: &Vm, rip: u64) -> Option<u8> {
    let mut byte = [0];
    vm.read_bytes(rip.checked_sub(1)?, &mut byte).ok()?;
    Some(byte[0])
}

fn trap(vm: &Vm, exit: &Exit, rip: u64) -> Option<(u32, u32, u64, u64)> {
    match exit {
        Exit::Exception { addr, vector, .. } => {
            let software = exit
                .fault_metadata()
                .is_some_and(|metadata| metadata.origin() == FaultOrigin::SoftwareInterrupt);
            // INT n can name an exception vector without being that exception.
            // Provenance takes precedence over the numeric-vector fallback.
            let exc = !software
                && match vector {
                    1 => previous_byte(vm, *addr) == Some(0xf1),
                    3 => previous_byte(vm, *addr) == Some(0xcc),
                    0 | 6 | 12 | 13 | 16 => true,
                    _ => false,
                };
            // Rejected INT gates fault at instruction start, including prefixes.
            // Successful INT 3/4 and hardware traps keep the saved RIP.
            let trap_rip = if !exc && !matches!(*vector, 3 | 4) {
                match exit.fault_metadata()?.instruction_rip() {
                    Knowledge::Known(start) => start,
                    _ => return None, // No exact state: never guess an encoding length.
                }
            } else {
                *addr
            };
            Some((
                if exc { XI_TRAP_EXC } else { XI_TRAP_INTN },
                u32::from(*vector),
                trap_rip,
                trap_rip,
            ))
        }
        Exit::Hlt => {
            let fault_rip = rip.wrapping_sub(1);
            Some((XI_TRAP_PRIV, 0, fault_rip, fault_rip))
        }
        Exit::UnmappedMemory { addr, access, .. } => {
            let addr = match exit.fault_metadata() {
                Some(meta) if meta.origin() == FaultOrigin::GuestMap => {
                    match meta.linear_address() {
                        Knowledge::Known(linear) => linear.value(),
                        _ => *addr, // page_error rejects incomplete GuestMap evidence.
                    }
                }
                _ => *addr,
            };
            // Fetch/decode misses still use UnmappedMemory, even for a
            // non-canonical target (x86jit-core/src/vm.rs:1876-1879 at 69c0305).
            // Its RIP is the fetch target, not the preceding branch instruction.
            if (0x0000_8000_0000_0000..0xffff_8000_0000_0000).contains(&addr) {
                Some((XI_TRAP_NONCANON, 0, rip, rip))
            } else {
                let detail = match access {
                    AccessKind::Read => XI_ACC_READ,
                    AccessKind::Write => XI_ACC_WRITE,
                    AccessKind::Execute => XI_ACC_EXEC,
                };
                Some((XI_TRAP_PGFLT, detail, addr, rip))
            }
        }
        _ => None,
    }
}

// Only owned scalar/payload records leave an engine scope. Exit/recovery
// objects and CpuState configuration Arcs never cross a sleeping boundary.
enum Action {
    Call {
        rip: u64,
        code: u64,
        number: u64,
        args: [u64; 6],
        seed: Option<CpuSnapshot>,
        mapping_call: Option<u64>,
        release: Option<crate::coherence::ReleaseSnapshot>,
    },
    Trap {
        rip: u64,
        form: u32,
        detail: u32,
        addr: u64,
        error: u64,
        n2: bool,
    },
    Again,
    Stop(Stop),
}

/// Portable borrowed-engine entry for non-copying embedders and existing tests.
/// # Safety
/// ctx is the current thread's exclusive initialized registered XI block.
pub unsafe fn dispatch(
    vm: &Vm,
    vcpu: &mut Vcpu,
    ctx: *mut XiCtx,
    flags: u32,
    forwarder: &mut impl Forwarder,
) -> Stop {
    struct Borrowed<'a>(&'a Vm, &'a mut Vcpu);
    impl EngineAccess for Borrowed<'_> {
        fn with<T>(&mut self, f: impl FnOnce(&Vm, &mut Vcpu) -> T) -> T {
            f(self.0, self.1)
        }
    }
    dispatch_owned(&mut Borrowed(vm, vcpu), ctx, flags, forwarder)
}

/// Production entry: engine scopes end before guest calls, held CHECKPOINT,
/// thread preparation, trap admission, and lifecycle controls can sleep.
/// # Safety
/// ctx is stable process-owned storage for this thread; no other thread writes it.
pub unsafe fn dispatch_owned(
    engine: &mut impl EngineAccess,
    mut ctx: *mut XiCtx,
    flags: u32,
    forwarder: &mut impl Forwarder,
) -> Stop {
    let mut guest_calls = 0;
    let mut last_event = engine.event_cursor().unwrap_or(0);
    loop {
        if let Err(stop) = drain(engine, ctx, flags, &mut last_event, forwarder) {
            return stop;
        }
        engine.set_event_cursor(last_event);
        let action = engine.with(|vm, vcpu| {
            let exit = vcpu.run(vm, None);
            crate::lifecycle::witness::executed(vcpu, &exit, flags);
            let rip = vcpu.reg(Reg::Rip);
            match exit {
                Exit::Syscall => {
                    let mut bytes = [0; 2];
                    if rip
                        .checked_sub(2)
                        .is_none_or(|addr| vm.read_bytes(addr, &mut bytes).is_err())
                        || bytes != [0x0f, 0x05]
                    {
                        return Action::Stop(Stop {
                            kind: XI_EXIT_INT80,
                            rip,
                            detail: 0,
                        });
                    }
                    let args = [Reg::Rdi, Reg::Rsi, Reg::Rdx, Reg::R10, Reg::R8, Reg::R9]
                        .map(|reg| vcpu.reg(reg));
                    let code = vcpu.reg(Reg::Rax) & 0xffff_ffff;
                    crate::lifecycle::witness::syscall_exit(vm, vcpu, flags, code, rip);
                    let number = (u64::from(XI_TAG_GUEST) << XI_TAG_SHIFT) | code;
                    publish(ctx, vcpu, flags, rip, true);
                    if flags & XI_START_M3_WITNESS != 0 {
                        crate::m3_witness::orbis_xlate_m3_exit(vm, flags, ctx, 0);
                    }
                    guest_calls += 1;
                    if flags & (XI_START_C1 | XI_START_C1_DIAGNOSTIC)
                        == (XI_START_C1 | XI_START_C1_DIAGNOSTIC)
                    {
                        let phase = if code == 39 && args[0] == 0x31463143 {
                            args[1]
                        } else if code == 1 || code == 431 {
                            4
                        } else {
                            0
                        };
                        if phase != 0 {
                            forwarder.c1_reports(vm, vcpu, phase, guest_calls);
                        }
                    }
                    crate::memory_report::PROCESS.sample(
                        guest_calls,
                        code == 1,
                        crate::memory_report::monotonic_ns,
                        || (vm.memory_stats(), vm.time_stats()),
                        |kind, a, b, c| {
                            let value = if kind == XI_REPORT_MEM && a == XI_MEM_SHARED_EXEC_EVER {
                                u64::from(forwarder.shared_exec_ever())
                            } else {
                                b
                            };
                            forwarder.report(kind, a, value, c);
                        },
                    );
                    if code == 1 {
                        // READ: x86jit-core/src/vm.rs:125,295 exposes the compile counter.
                        forwarder.report(XI_REPORT_STATS, vm.backend.compile_ns(), guest_calls, 0);
                    }
                    let seed = if code == 455 {
                        Some(CpuSnapshot::save(&thread_seed(vcpu)))
                    } else if code == 251 && args[0] & 0x30 == 0x30 {
                        // Capture the calling CPU at this exact syscall exit.
                        // The mailbox is a transport, not a second TLS owner.
                        Some(CpuSnapshot::save(&vcpu.cpu))
                    } else {
                        None
                    };
                    let mapping_call = if crate::coherence::changes(code, args) {
                        forwarder.mapping_begin(code, args)
                    } else {
                        None
                    };
                    let release = if crate::coherence::release_ioctl(code, args) {
                        crate::coherence::ReleaseSnapshot::read(vm, args[2])
                    } else {
                        None
                    };
                    Action::Call {
                        rip,
                        code,
                        number,
                        args,
                        seed,
                        mapping_call,
                        release,
                    }
                }
                Exit::CodeSpaceExhausted { .. } | Exit::Interrupted => {
                    if flags & XI_START_M3_WITNESS != 0 && matches!(exit, Exit::Interrupted) {
                        if let Some(rows) = crate::m3_witness::interruption_path_reports(vcpu) {
                            for (kind, a, b, c) in rows {
                                forwarder.report(kind, a, b, c);
                            }
                        }
                        if let Some((kind, a, b, c)) = crate::m3_witness::interruption_report(vcpu)
                        {
                            forwarder.report(kind, a, b, c);
                        }
                    }
                    // Publish this actual engine return, never an older exit.
                    if flags & XI_START_M3_WITNESS != 0 {
                        publish(ctx, vcpu, flags, rip, false);
                        forwarder.report(
                            XI_REPORT_M3_POLICY,
                            u64::from(vm.precise_split_stores()),
                            0,
                            0,
                        );
                        forwarder.report(XI_REPORT_M3_EXIT, u64::from(flags), ctx as u64, 0);
                    }
                    Action::Again
                }
                _ => {
                    if let Some((form, detail, addr, trap_rip)) = trap(vm, &exit, rip) {
                        vcpu.set_reg(Reg::Rip, trap_rip);
                        publish(ctx, vcpu, flags, trap_rip, false);
                        write_volatile(addr_of_mut!((*ctx).xc_state_kind), XI_STATE_TRAP);
                        // Guest metadata only; never copy a raw host signal frame.
                        // FreeBSD's non-page trap entries clear tf_addr. Their
                        // si_addr names an instruction and travels separately in
                        // CTL3; it must not become the saved mcontext address.
                        write_volatile(
                            addr_of_mut!((*ctx).xc_fault_addr),
                            if form == XI_TRAP_PGFLT { addr } else { 0 },
                        );
                        let trapno = match (form, detail) {
                            (XI_TRAP_PGFLT, _) => 12,
                            (XI_TRAP_PRIV | XI_TRAP_NONCANON, _) => 9,
                            (XI_TRAP_EXC, 0) => 18,
                            (XI_TRAP_EXC, 1) => 10,
                            (XI_TRAP_EXC | XI_TRAP_INTN, 3) => 3,
                            (XI_TRAP_INTN, 4) => 20,
                            (XI_TRAP_EXC, 6) => 1,
                            (XI_TRAP_EXC, 12) => 27,
                            (XI_TRAP_EXC, 16) => 6, // Still refused by K without guest FSW.
                            _ => 9, // K maps INT gate policy and stamps final metadata.
                        };
                        write_volatile(addr_of_mut!((*ctx).xc_trapno), trapno);
                        let mut n2 = false;
                        let error = if form == XI_TRAP_PGFLT {
                            match forwarder.page_error(vm, &exit, detail == XI_ACC_EXEC) {
                                Ok(error) => error.unwrap_or(XI_PF_ERROR_UNAVAILABLE),
                                Err(PageErrorFailure::InvalidGuestMap) => {
                                    return Action::Stop(protocol_stop(vcpu, XI_BAD_GUEST_MAP));
                                }
                                Err(PageErrorFailure::DivergenceN2) => {
                                    // K owns the process-latched delivery mode.
                                    // In containment mode CTL3 keeps its original
                                    // excluded-range trap/report path. Delivery
                                    // refuses the unavailable error before admission.
                                    n2 = true;
                                    XI_PF_ERROR_UNAVAILABLE
                                }
                            }
                        } else if form == XI_TRAP_INTN && detail != 3 && detail != 4 {
                            (u64::from(detail) << 3) | 2
                        } else {
                            0
                        };
                        write_volatile(addr_of_mut!((*ctx).xc_err), error);
                        if flags & XI_START_M3_WITNESS != 0 {
                            crate::m3_witness::fault_path(&exit);
                            crate::m3_witness::orbis_xlate_m3_exit(
                                vm,
                                flags,
                                ctx,
                                crate::m3_witness::fault_provenance(
                                    vm,
                                    &exit,
                                    forwarder.has_fetch_policy(),
                                ),
                            );
                        }
                        return Action::Trap {
                            rip: trap_rip,
                            form,
                            detail,
                            addr,
                            error,
                            n2,
                        };
                    }
                    let (kind, detail) = match exit {
                        Exit::UnknownInstruction {
                            addr, bytes, len, ..
                        } => {
                            report_lift(forwarder, addr, bytes, len);
                            (XI_EXIT_UNKNOWN_INSN, addr)
                        }
                        Exit::PortIo { port, .. } => (XI_EXIT_PORTIO, u64::from(port)),
                        _ => (XI_EXIT_OTHER, 0),
                    };
                    Action::Stop(Stop { kind, rip, detail })
                }
            }
        });
        match action {
            Action::Again => continue,
            Action::Stop(stop) => return stop,
            Action::Call {
                rip,
                code,
                number,
                args,
                seed,
                mapping_call,
                release,
            } => {
                let mut seed = seed;
                let prepared = if code == 455 {
                    let seed = seed.take().expect("thr_new syscall-exit seed");
                    match forwarder.prepare_thread(seed) {
                        Ok(tid) => {
                            write_volatile(addr_of_mut!((*ctx).xc_aux[0]), tid);
                            true
                        }
                        Err(error) => {
                            forwarder.finish_thread(true);
                            forwarder.report(XI_REPORT_INIT, u64::from(XI_INIT_START), error, 0);
                            forwarder.native_exit(70);
                        }
                    }
                } else {
                    false
                };
                engine.begin_call(number, args);
                let cf = if code == 251 && args[0] & 0x30 == 0x30 {
                    if let Err(detail) = forwarder.shared_fork(
                        args[0],
                        seed.take().expect("rfork syscall-exit seed"),
                        ctx,
                    ) {
                        return Stop {
                            kind: XI_EXIT_EXCEPTION,
                            rip,
                            detail,
                        };
                    }
                    read_volatile(addr_of!((*ctx).xc_rflags)) & 1 != 0
                } else if matches!(code, 2 | 251) {
                    if let Err(detail) = forwarder.copying_fork(code, args, ctx) {
                        return Stop {
                            kind: XI_EXIT_EXCEPTION,
                            rip,
                            detail,
                        };
                    }
                    ctx = engine.context_override().unwrap_or(ctx);
                    false // host fork registers are never a guest completion
                } else if code == 59 {
                    match forwarder.terminal_exec(args, ctx) {
                        Ok(cf) => cf,
                        Err(detail) => {
                            return Stop {
                                kind: XI_EXIT_EXCEPTION,
                                rip,
                                detail,
                            }
                        }
                    }
                } else {
                    // Keep the owned snapshot at a stable native user address
                    // through ioctl's synchronous copyin. Guest stores (including
                    // ABA) cannot change the token range consumed by the kernel.
                    let forwarded = release.as_ref().map_or(args, |s| s.forward_args(args));
                    forwarder.forward(number, forwarded, ctx).2
                };
                if code == 431 && !cf && read_volatile(addr_of!((*ctx).xc_ret)) == XI_RET_THR_EXIT {
                    return Stop {
                        kind: THREAD_EXIT,
                        rip,
                        detail: 0,
                    };
                }
                if let Err(detail) = completion_checkpoint(ctx, forwarder) {
                    return Stop {
                        kind: XI_EXIT_EXCEPTION,
                        rip,
                        detail,
                    };
                }
                let dynlib_sequence = if matches!(code, 594 | 595) {
                    read_volatile(addr_of!((*ctx).xc_aux[0]))
                } else {
                    0
                };
                let dynlib_record = if matches!(code, 594 | 595) {
                    forwarder.dynlib_record(dynlib_sequence)
                } else {
                    None
                };
                engine.complete_call(); // suspension gate passed; ctx still owns K's completion
                let result = engine.with(|vm, vcpu| {
                    let ret = read_volatile(addr_of!((*ctx).xc_ret));
                    if code == 431 && !cf && ret == XI_RET_THR_EXIT {
                        return Err(Stop {
                            kind: THREAD_EXIT,
                            rip,
                            detail: 0,
                        });
                    }
                    // All returning GUEST calls, including errors and 417, have
                    // one completion owner: K. Host return registers never fix up
                    // this image. In particular RESTART rewinds only guest RIP.

                    if ret != XI_RET_CONTEXT && ret != (XI_RET_CONTEXT | XI_RET_RESTART) {
                        return Err(protocol_stop(vcpu, XI_BAD_RETURN));
                    }
                    // Replacement never returns here. A returning guest59 is
                    // E's error/restart completion in the retained generation;
                    // it needs no old-runtime FINISH or copying barrier.
                    if code == 59
                        && ret == XI_RET_CONTEXT
                        && read_volatile(addr_of!((*ctx).xc_rflags)) & 1 == 0
                    {
                        return Err(protocol_stop(vcpu, XI_BAD_RETURN));
                    }
                    let completion = read_volatile(addr_of!((*ctx).xc_aux[1]));
                    if completion != 0 && (code != 417 || completion != XI_SIGRETURN_COMMITTED) {
                        return Err(protocol_stop(vcpu, XI_BAD_CONTEXT));
                    }
                    // Guest CF can be set in the edited context; host CF describes
                    // transport only, including ordinary guest 417 rejections.
                    let sigreturn = completion == XI_SIGRETURN_COMMITTED;
                    if sigreturn
                        && (ret != XI_RET_CONTEXT
                            || read_volatile(addr_of!((*ctx).xc_state_kind)) != XI_STATE_ASYNC)
                    {
                        return Err(protocol_stop(vcpu, XI_BAD_CONTEXT));
                    }
                    let reason = if sigreturn {
                        ImportReason::SignalContext
                    } else {
                        ImportReason::SyscallReturn
                    };
                    if let Err(stop) = import(ctx, vcpu, reason) {
                        return Err(stop);
                    }
                    if sigreturn && flags & XI_START_M3_WITNESS != 0 {
                        // Re-export the actual imported CPU, before drain or run.
                        publish(ctx, vcpu, flags, vcpu.reg(Reg::Rip), false);
                        crate::m3_witness::orbis_xlate_m3_resume(ctx);
                    }
                    // A RESTART keeps the original CF: the call did not complete
                    // and will be retried, so coherence must treat it as failed.
                    let incomplete = vcpu.flags().cf || ret & XI_RET_RESTART != 0;
                    if matches!(code, 594 | 595) {
                        crate::coherence::apply_dynlib(
                            vm,
                            code,
                            dynlib_record.as_ref(),
                            dynlib_sequence,
                            vcpu.flags().cf,
                            ret & XI_RET_RESTART != 0,
                            mapping_call,
                            forwarder,
                        );
                    } else if crate::coherence::release_ioctl(code, args) {
                        crate::coherence::apply_release(
                            vm,
                            args,
                            release.as_ref(),
                            incomplete,
                            mapping_call,
                            forwarder,
                        );
                    } else {
                        local_coherence(
                            vm,
                            code,
                            args,
                            vcpu.reg(Reg::Rax),
                            incomplete,
                            mapping_call,
                            forwarder,
                        );
                    }
                    Ok(vcpu.flags().cf)
                });
                match result {
                    Ok(failed) => {
                        engine.consume_completion();
                        last_event = engine.event_cursor().unwrap_or(last_event);
                        if prepared {
                            forwarder.finish_thread(failed);
                        }
                    }
                    Err(stop) => return stop,
                }
            }
            Action::Trap {
                rip,
                form,
                detail,
                addr,
                error,
                n2,
            } => {
                engine.pending_trap(rip, form, detail, addr, error, n2);
                // EBUSY means the native trap transaction has not committed.
                // Keep the exact trap publication and retry only after service.
                let result = loop {
                    match forwarder.raise_trap(form, detail, addr, ctx) {
                        Err(16) => {
                            if forwarder.lifecycle_service(ctx).is_err() {
                                return Stop {
                                    kind: XI_EXIT_EXCEPTION,
                                    rip,
                                    detail: XI_CHECKPOINT_FAILED,
                                };
                            }
                        }
                        result => break result,
                    }
                };
                let kind = match result {
                    Ok(()) => {
                        if read_volatile(addr_of!((*ctx).xc_ret)) != 0 {
                            return Stop {
                                kind: XI_EXIT_EXCEPTION,
                                rip,
                                detail: XI_BAD_RETURN,
                            };
                        }
                        engine.clear_pending_trap();
                        continue;
                    }
                    Err(45) if form == XI_TRAP_PGFLT && error == XI_PF_ERROR_UNAVAILABLE => {
                        return Stop {
                            kind: XI_EXIT_EXCEPTION,
                            rip,
                            detail: if n2 {
                                XI_GUEST_MAP_N2
                            } else {
                                XI_PAGE_ERROR_UNAVAILABLE
                            },
                        };
                    }
                    Err(22) if form == XI_TRAP_PGFLT => XI_EXIT_UNMAPPED,
                    Err(_) => XI_EXIT_EXCEPTION,
                };
                return Stop {
                    kind,
                    rip,
                    detail: if matches!(form, XI_TRAP_PGFLT | XI_TRAP_NONCANON) {
                        addr
                    } else {
                        u64::from(detail)
                    },
                };
            }
        }
    }
}

fn report_lift(forwarder: &mut impl Forwarder, addr: u64, bytes: [u8; 15], len: u8) {
    let low = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    let mut high = [0; 8];
    high[..7].copy_from_slice(&bytes[8..]);
    high[7] = len;
    forwarder.report(XI_REPORT_LIFT, addr, low, u64::from_le_bytes(high));
}

pub(crate) fn in_band(start: &XiStart, addr: u64, len: usize) -> bool {
    addr >= start.xs_band_lo
        && addr
            .checked_add(len as u64)
            .is_some_and(|end| end <= start.xs_band_hi)
}

pub(crate) fn x86jit_commit() -> u64 {
    let pin = option_env!("XLATE_X86JIT_COMMIT").unwrap_or(include_str!("../../X86JIT_COMMIT"));
    u64::from_str_radix(&pin[..16], 16).expect("x86jit pin must start with 16 hex digits")
}

#[cfg(test)]
mod tests {
    use super::*;
    use x86jit_core::{Flags, HostRam, InterpreterBackend, PortDir, Prot, RegionKind, VmConfig};

    const CODE: u64 = 0x1000;

    #[derive(Debug, PartialEq, Eq)]
    enum Event {
        Call(u64, [u64; 6]),
        Trap(u32, u32, u64),
        Report(u32, u64, u64, u64),
    }

    #[derive(Default)]
    struct Mock {
        events: Vec<Event>,
        published: Vec<XiCtx>,
        checkpoints: Vec<XiCtx>,
        result: (u64, u64, bool),
        trap_result: Option<u64>,
        fsbase: Option<u64>,
        ret_override: Option<u32>,
        shared_exec: Option<bool>,
    }

    // Model K's complete v3 completion; never rely on host retval fixups.
    unsafe fn complete(ctx: *mut XiCtx, result: (u64, u64, bool)) {
        (*ctx).xc_gpr[0] = result.0;
        (*ctx).xc_gpr[2] = result.1;
        (*ctx).xc_rflags = ((*ctx).xc_rflags & !1) | u64::from(result.2);
        (*ctx).xc_state_kind = XI_STATE_ASYNC;
        (*ctx).xc_ret = XI_RET_CONTEXT;
    }

    impl Forwarder for Mock {
        fn shared_exec_ever(&self) -> bool {
            self.shared_exec.unwrap_or(true)
        }
        fn checkpoint(&mut self, ctx: *mut XiCtx) -> Result<(), u64> {
            self.checkpoints.push(unsafe { read_volatile(ctx) });
            Ok(())
        }
        fn page_error(
            &mut self,
            _: &Vm,
            exit: &Exit,
            is_fetch: bool,
        ) -> Result<Option<u64>, PageErrorFailure> {
            // Authored fixtures below use absent guest mappings, not host PTEs.
            Ok(Some(
                4 | if matches!(
                    exit,
                    Exit::UnmappedMemory {
                        access: AccessKind::Write,
                        ..
                    }
                ) {
                    2
                } else {
                    0
                } | if is_fetch { 16 } else { 0 },
            ))
        }
        fn native_exit(&mut self, status: u64) -> ! {
            panic!("unexpected native_exit({status})")
        }
        fn forward(&mut self, number: u64, args: [u64; 6], ctx: *mut XiCtx) -> (u64, u64, bool) {
            self.events.push(Event::Call(number, args));
            unsafe {
                self.published.push(read_volatile(ctx));
                complete(ctx, self.result);
                if let Some(ret) = self.ret_override {
                    (*ctx).xc_ret = ret;
                }
                if let Some(base) = self.fsbase {
                    write_volatile(addr_of_mut!((*ctx).xc_ret), XI_RET_CONTEXT);
                    write_volatile(addr_of_mut!((*ctx).xc_fsbase), base);
                }
            }
            self.result
        }

        fn raise_trap(
            &mut self,
            form: u32,
            detail: u32,
            addr: u64,
            ctx: *mut XiCtx,
        ) -> Result<(), u64> {
            self.events.push(Event::Trap(form, detail, addr));
            self.published.push(unsafe { read_volatile(ctx) });
            Err(self.trap_result.unwrap_or(92))
        }

        fn report(&mut self, kind: u32, a: u64, b: u64, c: u64) {
            self.events.push(Event::Report(kind, a, b, c));
        }
    }

    fn setup(code: &[u8]) -> (Vm, Vcpu) {
        let mut vm = Vm::with_backend(VmConfig::flat(0x4000), Box::new(InterpreterBackend));
        vm.map(CODE, 0x1000, Prot::RWX, RegionKind::Ram).unwrap();
        vm.write_bytes(CODE, code).unwrap();
        let mut vcpu = vm.new_vcpu();
        vcpu.set_reg(Reg::Rip, CODE);
        (vm, vcpu)
    }

    fn run(vm: &Vm, vcpu: &mut Vcpu, flags: u32, mock: &mut Mock) -> Stop {
        let mut ctx = new_context();
        unsafe { dispatch(vm, vcpu, &raw mut ctx, flags, mock) }
    }

    #[test]
    fn syscall_path_precedes_boundary_and_forwarding_in_both_tiers() {
        use crate::lifecycle::witness::{capture, EXECUTED, RUN_RETURN, SYSCALL_EXIT_PATH};
        for jit in [false, true] {
            for prefixed in [false, true] {
                let backend: Box<dyn x86jit_core::Backend> = if jit {
                    Box::new(x86jit_cranelift::JitBackend::new())
                } else {
                    Box::new(InterpreterBackend)
                };
                let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
                vm.set_precise_split_stores(true); // production translated profile
                vm.map(CODE, 4096, Prot::RX, RegionKind::Ram).unwrap();
                let mut bytes = vec![0xb8, 7, 0, 0, 0]; // authored wait4
                let instruction_rip = CODE + bytes.len() as u64;
                if prefixed {
                    bytes.push(0x66);
                }
                bytes.extend_from_slice(&[0x0f, 0x05, 0xfa]); // syscall; cli
                let saved_rip = CODE + bytes.len() as u64 - 1;
                vm.write_bytes(CODE, &bytes).unwrap();
                let mut cpu = vm.new_vcpu();
                cpu.set_reg(Reg::Rip, CODE);
                let mut mock = Mock::default();
                let (stop, rows) = capture(|| run(&vm, &mut cpu, XI_START_M3_WITNESS, &mut mock));
                assert_eq!(stop.kind, XI_EXIT_UNKNOWN_INSN);
                assert_eq!(
                    rows,
                    [
                        (
                            EXECUTED,
                            if jit { 2 } else { 1 },
                            SYSCALL_EXIT_PATH | 7,
                            instruction_rip
                        ),
                        (RUN_RETURN, 7, saved_rip, saved_rip - instruction_rip),
                    ]
                );
                assert_eq!(mock.published.len(), 1);
                assert_eq!(mock.published[0].xc_rip, saved_rip);
                assert_eq!(
                    mock.events
                        .iter()
                        .filter(|e| matches!(e, Event::Call(..)))
                        .count(),
                    1
                );
            }
        }
    }

    #[test]
    fn terminal_exec_path_is_published_before_forwarding_without_another_run() {
        use crate::lifecycle::witness::{
            capture, record, CALL_ENTER, EXECUTED, RUN_RETURN, SYSCALL_EXIT_PATH,
        };
        struct TerminalExec {
            saved_rip: u64,
        }
        impl Forwarder for TerminalExec {
            fn native_exit(&mut self, _: u64) -> ! {
                panic!("unexpected native exit")
            }
            fn forward(&mut self, _: u64, _: [u64; 6], _: *mut XiCtx) -> (u64, u64, bool) {
                panic!("terminal exec must use its dedicated forwarder")
            }
            fn terminal_exec(&mut self, _: [u64; 6], ctx: *mut XiCtx) -> Result<bool, u64> {
                assert_eq!(unsafe { (*ctx).xc_rip }, self.saved_rip);
                record(CALL_ENTER, 59, 0, 0);
                // Stop at the terminal boundary: no completion or next run can
                // provide a missing witness after the old image is replaced.
                Err(777)
            }
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                panic!("unexpected trap")
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
        }
        for jit in [false, true] {
            for prefixed in [false, true] {
                let backend: Box<dyn x86jit_core::Backend> = if jit {
                    Box::new(x86jit_cranelift::JitBackend::new())
                } else {
                    Box::new(InterpreterBackend)
                };
                // Fresh engine, as in a reconstructed fork child, with no
                // earlier syscall exit or warmed translation to borrow from.
                let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
                vm.set_precise_split_stores(true);
                vm.map(CODE, 4096, Prot::RX, RegionKind::Ram).unwrap();
                let mut bytes = vec![0xb8, 59, 0, 0, 0];
                let instruction_rip = CODE + bytes.len() as u64;
                if prefixed {
                    bytes.push(0x66);
                }
                bytes.extend_from_slice(&[0x0f, 0x05]);
                let saved_rip = CODE + bytes.len() as u64;
                vm.write_bytes(CODE, &bytes).unwrap();
                let mut cpu = vm.new_vcpu();
                cpu.set_reg(Reg::Rip, CODE);
                let mut ctx = new_context();
                let mut forwarder = TerminalExec { saved_rip };
                let (stop, rows) = capture(|| unsafe {
                    dispatch(
                        &vm,
                        &mut cpu,
                        &raw mut ctx,
                        XI_START_M3_WITNESS,
                        &mut forwarder,
                    )
                });
                assert_eq!(
                    stop,
                    Stop {
                        kind: XI_EXIT_EXCEPTION,
                        rip: saved_rip,
                        detail: 777
                    }
                );
                assert_eq!(
                    rows,
                    [
                        (
                            EXECUTED,
                            if jit { 2 } else { 1 },
                            SYSCALL_EXIT_PATH | 59,
                            instruction_rip
                        ),
                        (RUN_RETURN, 59, saved_rip, saved_rip - instruction_rip),
                        (CALL_ENTER, 59, 0, 0),
                    ]
                );
            }
        }
    }

    // Script control outcomes while executing authored code in the real engine.
    // This models K's synchronous gate, not real kernel suspension or lock proof.
    #[derive(Default)]
    struct GateProbe {
        mock: Mock,
        results: std::collections::VecDeque<Result<(), u64>>,
        order: Vec<&'static str>,
        hint_at: Option<usize>,
        hint: bool,
        replacement: bool,
    }

    impl Forwarder for GateProbe {
        fn checkpoint(&mut self, ctx: *mut XiCtx) -> Result<(), u64> {
            self.order.push("checkpoint");
            let image = unsafe { read_volatile(ctx) };
            assert_eq!(image.xc_flags, XI_CTX_FP);
            assert_eq!(image.xc_state_kind, XI_STATE_ASYNC);
            assert!(matches!(image.xc_ret, 0 | XI_RET_CONTEXT));
            assert_eq!(image.xc_pad0, 0);
            assert_eq!(image.xc_aux, [0; 2]);
            assert_eq!(image.xc_reserved, 0);
            self.mock.checkpoints.push(image);
            if self.hint_at == Some(self.mock.checkpoints.len()) {
                self.hint = true;
            }
            if self.replacement {
                unsafe { (*ctx).xc_ret = XI_RET_CONTEXT };
            }
            self.results.pop_front().unwrap_or(Ok(()))
        }
        fn take_signal_hint(&mut self) -> bool {
            std::mem::take(&mut self.hint)
        }
        fn sig_deliver(&mut self, _: u64, _: *mut XiCtx) -> Result<(), u64> {
            self.order.push("deliver");
            Ok(())
        }
        fn invalidate_code(&mut self, vm: &Vm) {
            self.order.push("coherence");
            invalidate_code(vm, || {});
        }
        fn forward(&mut self, number: u64, args: [u64; 6], ctx: *mut XiCtx) -> (u64, u64, bool) {
            self.order.push("call");
            self.mock.forward(number, args, ctx)
        }
        fn raise_trap(
            &mut self,
            form: u32,
            detail: u32,
            addr: u64,
            ctx: *mut XiCtx,
        ) -> Result<(), u64> {
            self.order.push("trap");
            self.mock.raise_trap(form, detail, addr, ctx)
        }
        fn report(&mut self, kind: u32, a: u64, b: u64, c: u64) {
            self.mock.report(kind, a, b, c);
        }
        fn native_exit(&mut self, status: u64) -> ! {
            panic!("unexpected native_exit({status})")
        }
    }

    #[test]
    fn checkpoint_startup_retries_before_delivery_or_guest_execution_in_both_tiers() {
        for (jit, es) in [(false, false), (false, true), (true, false), (true, true)] {
            let backend: Box<dyn x86jit_core::Backend> = if jit {
                Box::new(x86jit_cranelift::JitBackend::new())
            } else {
                Box::new(InterpreterBackend)
            };
            let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
            vm.map(CODE, 4096, Prot::RWX, RegionKind::Ram).unwrap();
            // INC RBX; CLI (explicit terminal unsupported instruction).
            vm.write_bytes(CODE, &[0x48, 0xff, 0xc3, 0xfa]).unwrap();
            let mut seed = vm.new_vcpu().cpu;
            seed.gpr[3] = 40;
            seed.gs_base = 0x2345;
            seed.x87_pointer_model = x86jit_core::X87PointerModel::Amd;
            seed.fpu_fip = 0x1357;
            seed.fpu_fdp = 0x2468;
            seed.fpu_fop = 0x123;
            seed.fpu_top = 5;
            seed.fpu_cw = 0xb7f;
            seed.fpu_sw = if es { 0xa1 } else { 0x21 };
            seed.fpu_empty = 0x5a;
            for i in 0..8 {
                seed.fpr[i] = [i as u8; 10];
            }
            seed.fpu_fcs = 0x37;
            seed.fpu_fds = 0x2f;
            seed.mxcsr = 0x3f80;
            for i in 0..16 {
                seed.xmm[i] = 0xabc + i as u128;
                seed.ymm_hi[i] = 0xdef + i as u128;
            }
            let start = XiStart {
                xs_rip: CODE,
                xs_rsp: 0x3000,
                xs_fsbase: 0x1234,
                ..XiStart::default()
            };
            let mut cpu = start_thread(&vm, seed, &start);
            let expected = cpu.cpu.clone();
            let mut gate = GateProbe {
                results: [Err(4), Err(4), Ok(())].into(),
                ..GateProbe::default()
            };
            let mut ctx = new_context();
            assert_eq!(
                unsafe { dispatch(&vm, &mut cpu, &raw mut ctx, 0, &mut gate) }.kind,
                XI_EXIT_UNKNOWN_INSN
            );
            assert_eq!(
                gate.order,
                [
                    "checkpoint",
                    "checkpoint",
                    "checkpoint",
                    "deliver",
                    "checkpoint"
                ]
            );
            for image in &gate.mock.checkpoints {
                assert_eq!(
                    (image.xc_rip, image.xc_gpr[3], image.xc_gpr[4]),
                    (CODE, 40, 0x3000)
                );
                assert_eq!((image.xc_fsbase, image.xc_gsbase), (0x1234, 0x2345));
                // Both canonical AMD images must preserve local continuation state.
                assert_eq!(
                    &image.xc_fx[8..16],
                    &(if es { expected.fpu_fip } else { 0 }).to_le_bytes()
                );
                assert_eq!(
                    &image.xc_fx[16..24],
                    &(if es { expected.fpu_fdp } else { 0 }).to_le_bytes()
                );
            }
            assert_eq!(cpu.reg(Reg::Rbx), 41);
            assert_eq!(
                (cpu.cpu.fpu_fip, cpu.cpu.fpu_fdp, cpu.cpu.fpu_fop),
                (0x1357, 0x2468, 0x123)
            );
            assert_eq!((cpu.cpu.fpu_fcs, cpu.cpu.fpu_fds), (0x37, 0x2f));
            assert_eq!(cpu.cpu.fpu_top, expected.fpu_top);
            assert_eq!(cpu.cpu.fpu_cw, expected.fpu_cw);
            assert_eq!(cpu.cpu.fpu_sw, expected.fpu_sw);
            assert_eq!(cpu.cpu.fpu_empty, expected.fpu_empty);
            assert_eq!(cpu.cpu.fpr, expected.fpr);
            assert_eq!(cpu.cpu.mxcsr, expected.mxcsr);
            assert_eq!(cpu.cpu.xmm, expected.xmm);
            assert_eq!(cpu.cpu.ymm_hi, expected.ymm_hi);
        }
    }

    #[test]
    fn portable_loader_default_falls_back_with_an_embedder_owned_mapping_token() {
        for code in [594, 595] {
            assert_eq!(
                Mock::default().mapping_dynlib_complete(code, None, 0, false, false, Some(1)),
                crate::coherence::Invalidation::Full(if code == 594 {
                    crate::coherence::FullReason::DynlibLoad
                } else {
                    crate::coherence::FullReason::DynlibUnload
                })
            );
        }
    }

    #[test]
    fn loader_dispatch_reads_once_after_gate_and_preserves_completion_aux1() {
        struct LoaderProbe {
            mock: Mock,
            forwarded: bool,
            gated: bool,
            reads: usize,
            completed: bool,
            expected_error: bool,
        }
        impl Forwarder for LoaderProbe {
            fn mapping_begin(&mut self, code: u64, _: [u64; 6]) -> Option<u64> {
                assert!(matches!(code, 594 | 595));
                Some(1)
            }
            fn checkpoint(&mut self, ctx: *mut XiCtx) -> Result<(), u64> {
                if self.forwarded && !self.completed {
                    self.gated = true;
                    assert_eq!(unsafe { (*ctx).xc_aux }, [9, 0]);
                }
                Ok(())
            }
            fn dynlib_record(&mut self, sequence: u64) -> Option<XiDynlibRecord> {
                assert!(self.forwarded && self.gated && !self.completed);
                assert_eq!(sequence, 9);
                self.reads += 1;
                Some(XiDynlibRecord {
                    sequence: 9,
                    ..Default::default()
                })
            }
            fn mapping_dynlib_complete(
                &mut self,
                code: u64,
                record: Option<&XiDynlibRecord>,
                sequence: u64,
                failed: bool,
                restarted: bool,
                call: Option<u64>,
            ) -> crate::coherence::Invalidation {
                assert!(matches!(code, 594 | 595) && !restarted);
                assert_eq!(failed, self.expected_error);
                assert_eq!(call, Some(1));
                assert_eq!(sequence, 9);
                assert_eq!(record.unwrap().sequence, 9);
                self.completed = true;
                crate::coherence::Invalidation::None
            }
            fn forward(
                &mut self,
                number: u64,
                args: [u64; 6],
                ctx: *mut XiCtx,
            ) -> (u64, u64, bool) {
                assert!(matches!(number as u32, 594 | 595));
                self.forwarded = true;
                let result = self.mock.forward(number, args, ctx);
                unsafe {
                    (*ctx).xc_aux[0] = 9;
                }
                result
            }
            fn native_exit(&mut self, _: u64) -> ! {
                unreachable!()
            }
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                Err(92)
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
        }
        for (code, failed) in [(594, false), (595, false), (594, true), (595, true)] {
            let (vm, mut cpu) = setup(&[0x0f, 0x05, 0x0f, 0x0b]);
            cpu.set_reg(Reg::Rax, code);
            let mut p = LoaderProbe {
                mock: Mock {
                    result: (if failed { 14 } else { 0 }, 0, failed),
                    ..Mock::default()
                },
                forwarded: false,
                gated: false,
                reads: 0,
                completed: false,
                expected_error: failed,
            };
            let mut ctx = new_context();
            unsafe {
                dispatch(&vm, &mut cpu, &raw mut ctx, 0, &mut p);
            }
            assert!(p.completed);
            assert_eq!(p.reads, 1);
        }
    }

    #[test]
    fn release_dispatch_forwards_owned_input_and_detects_changes_without_an_aba_hole() {
        struct ReleaseProbe<'a> {
            vm: &'a Vm,
            mock: Mock,
            mutation: u8,
            range: Option<(u64, u64)>,
            completed: bool,
        }
        impl Forwarder for ReleaseProbe<'_> {
            fn mapping_release_complete(
                &mut self,
                range: Option<(u64, u64)>,
                checked: bool,
                failed: bool,
                _: Option<u64>,
            ) -> crate::coherence::Invalidation {
                assert!(!checked && !failed);
                self.range = range;
                self.completed = true;
                crate::coherence::Invalidation::None
            }
            fn forward(
                &mut self,
                number: u64,
                args: [u64; 6],
                ctx: *mut XiCtx,
            ) -> (u64, u64, bool) {
                assert_eq!(number as u32, 54);
                let original = CODE + 0x100;
                assert_eq!(
                    unsafe { (*ctx).xc_gpr[2] },
                    if self.mutation == 3 { 0x5000 } else { original }
                );
                if self.mutation == 3 {
                    assert_eq!(args[2], 0x5000); // failed pre-read: original forwarding
                } else {
                    assert_ne!(args[2], original);
                    if self.mutation != 0 {
                        self.vm
                            .write_bytes(original, &0x84000u64.to_le_bytes())
                            .unwrap();
                    }
                    // Read after changing the guest, proving the forwarded copy
                    // is independent rather than relying on a lucky copyin order.
                    assert_eq!(unsafe { *(args[2] as *const [u64; 2]) }, [0x80000, 0x4000]);
                    if self.mutation != 1 {
                        self.vm
                            .write_bytes(original, &0x80000u64.to_le_bytes())
                            .unwrap();
                    }
                }
                self.mock.forward(number, args, ctx)
            }
            fn native_exit(&mut self, _: u64) -> ! {
                unreachable!()
            }
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                unreachable!()
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
        }
        for mutation in [0, 1, 2, 3] {
            let (vm, mut cpu) = setup(&[0x0f, 0x05, 0xfa]);
            let original = CODE + 0x100;
            vm.write_bytes(original, &0x80000u64.to_le_bytes()).unwrap();
            vm.write_bytes(original + 8, &0x4000u64.to_le_bytes())
                .unwrap();
            cpu.set_reg(Reg::Rax, 54);
            cpu.set_reg(Reg::Rdi, 3);
            cpu.set_reg(Reg::Rsi, 0x80108002);
            cpu.set_reg(Reg::Rdx, if mutation == 3 { 0x5000 } else { original });
            let mut probe = ReleaseProbe {
                vm: &vm,
                mock: Mock::default(),
                mutation,
                range: None,
                completed: false,
            };
            let mut ctx = new_context();
            assert_eq!(
                unsafe { dispatch(&vm, &mut cpu, &raw mut ctx, 0, &mut probe) }.kind,
                XI_EXIT_UNKNOWN_INSN
            );
            assert!(probe.completed);
            assert_eq!(
                probe.range,
                if matches!(mutation, 1 | 3) {
                    None
                } else {
                    Some((0x80000, 0x84000))
                }
            );
        }
    }

    #[test]
    fn checked_release_restart_with_cf_clear_flushes_and_keeps_alias_records() {
        use crate::coherence::{FullReason, Invalidation, Mappings};
        struct RestartRelease {
            maps: Mappings,
            completed: bool,
            full: usize,
        }
        impl Forwarder for RestartRelease {
            fn mapping_begin(&mut self, code: u64, args: [u64; 6]) -> Option<u64> {
                self.maps.begin(code, args)
            }
            fn mapping_release_complete(
                &mut self,
                range: Option<(u64, u64)>,
                checked: bool,
                failed: bool,
                call: Option<u64>,
            ) -> Invalidation {
                assert!(checked && failed); // CF was clear; RESTART supplied failure.
                assert_eq!(range, Some((0x80000, 0x84000)));
                let plan = self.maps.release_complete(range, checked, failed, call);
                assert_eq!(plan, Invalidation::Full(FullReason::DmemRelease));
                self.completed = true;
                plan
            }
            fn invalidate_code(&mut self, _: &Vm) {
                self.full += 1;
            }
            fn checkpoint(&mut self, _: *mut XiCtx) -> Result<(), u64> {
                if self.completed {
                    Err(92)
                } else {
                    Ok(())
                } // stop before replay
            }
            fn forward(&mut self, number: u64, _: [u64; 6], ctx: *mut XiCtx) -> (u64, u64, bool) {
                assert_eq!(number as u32, 54);
                unsafe {
                    assert_eq!((*ctx).xc_rflags & 1, 0);
                    (*ctx).xc_rip -= 2;
                    (*ctx).xc_state_kind = XI_STATE_ASYNC;
                    (*ctx).xc_ret = XI_RET_CONTEXT | XI_RET_RESTART;
                }
                (0, 0, false)
            }
            fn native_exit(&mut self, _: u64) -> ! {
                unreachable!()
            }
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                unreachable!()
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
        }
        let (vm, mut cpu) = setup(&[0x0f, 0x05, 0xfa]);
        let original = CODE + 0x100;
        vm.write_bytes(original, &0x80000u64.to_le_bytes()).unwrap();
        vm.write_bytes(original + 8, &0x4000u64.to_le_bytes())
            .unwrap();
        cpu.set_reg(Reg::Rax, 54);
        cpu.set_reg(Reg::Rdi, 3);
        cpu.set_reg(Reg::Rsi, 0x80108015);
        cpu.set_reg(Reg::Rdx, original);
        cpu.cpu.flags.set_flags16(2); // CF clear
        let mut probe = RestartRelease {
            maps: Mappings::startup(),
            completed: false,
            full: 0,
        };
        for va in [0x4000, 0x10000] {
            let args = [0, 0x4000, 0, 3, 0, 0x80000];
            let call = probe.maps.begin(628, args);
            probe.maps.complete(628, args, va, false, call);
        }
        let mut ctx = new_context();
        unsafe {
            dispatch(&vm, &mut cpu, &raw mut ctx, 0, &mut probe);
        }
        assert!(probe.completed);
        assert_eq!(probe.full, 1);
        let args = [0x4000, 0x4000, 1, 0, 0, 0];
        let call = probe.maps.begin(74, args);
        assert_eq!(
            probe.maps.complete(74, args, 0, false, call),
            Invalidation::Ranges(vec![(0x4000, 0x8000, false), (0x10000, 0x14000, false)])
        );
    }

    #[test]
    fn checkpoint_errors_and_replacement_bits_never_deliver_or_execute() {
        for error in [14, 22, 85, 92, 78, u64::MAX] {
            // Check both startup and the final empty-drain -> run gate.
            for last_gate in [false, true] {
                let (vm, mut cpu) = setup(&[0x48, 0xff, 0xc3, 0xfa]);
                let mut gate = GateProbe {
                    results: if last_gate {
                        [Ok(()), Err(error)].into()
                    } else {
                        [Err(error)].into()
                    },
                    ..GateProbe::default()
                };
                let mut ctx = new_context();
                let stop = unsafe { dispatch(&vm, &mut cpu, &raw mut ctx, 0, &mut gate) };
                assert_eq!(stop.detail, XI_CHECKPOINT_FAILED);
                assert_eq!(cpu.reg(Reg::Rbx), 0);
                assert_eq!(cpu.reg(Reg::Rip), CODE);
                assert_eq!(
                    gate.order,
                    if last_gate {
                        vec!["checkpoint", "deliver", "checkpoint"]
                    } else {
                        vec!["checkpoint"]
                    }
                );
            }
        }
        let (vm, mut cpu) = setup(&[0xfa]);
        let mut gate = GateProbe {
            replacement: true,
            ..GateProbe::default()
        };
        let mut ctx = new_context();
        assert_eq!(
            unsafe { dispatch(&vm, &mut cpu, &raw mut ctx, 0, &mut gate) }.detail,
            XI_BAD_RETURN
        );
        assert_eq!(gate.order, ["checkpoint"]);
    }

    #[test]
    fn checkpoint_closes_empty_drain_hint_race_and_preserves_engine_exit_request() {
        let (vm, mut cpu) = setup(&[0x48, 0xff, 0xc3, 0xfa]);
        let request = cpu.exit_request();
        request.request_exit(); // Includes a hint coalesced before first run.
        let mut gate = GateProbe {
            hint_at: Some(2),
            ..GateProbe::default()
        };
        let mut ctx = new_context();
        assert_eq!(
            unsafe { dispatch(&vm, &mut cpu, &raw mut ctx, 0, &mut gate) }.kind,
            XI_EXIT_UNKNOWN_INSN
        );
        // Two drains for the late hint, then a third for real Interrupted.
        assert_eq!(
            gate.order,
            [
                "checkpoint",
                "deliver",
                "checkpoint",
                "checkpoint",
                "deliver",
                "checkpoint",
                "checkpoint",
                "deliver",
                "checkpoint"
            ]
        );
        assert!(gate
            .mock
            .checkpoints
            .iter()
            .all(|c| c.xc_rip == CODE && c.xc_gpr[3] == 0));
        assert_eq!(cpu.reg(Reg::Rbx), 1);
    }

    #[test]
    fn interrupted_exit_reports_actual_cpu_before_checkpoint_without_import() {
        struct Witness {
            mock: Mock,
            returned: Option<XiCtx>,
            checked: bool,
        }
        impl Forwarder for Witness {
            fn checkpoint(&mut self, ctx: *mut XiCtx) -> Result<(), u64> {
                if let Some(image) = self.returned.as_ref() {
                    let now = unsafe { read_volatile(ctx) };
                    assert_eq!(now.xc_gpr, image.xc_gpr);
                    assert_eq!(now.xc_rip, image.xc_rip);
                    assert_eq!(now.xc_fx, image.xc_fx);
                    assert_eq!(now.xc_ymmh, image.xc_ymmh);
                    self.checked = true;
                }
                self.mock.checkpoint(ctx)
            }
            fn report(&mut self, kind: u32, flags: u64, ctx: u64, fault: u64) {
                if kind == XI_REPORT_M3_INTERRUPTION {
                    assert!(self.returned.is_none());
                    assert_eq!((flags, ctx, fault), (0, 0, 0));
                }
                self.mock.report(kind, flags, ctx, fault);
                if kind == XI_REPORT_M3_EXIT {
                    assert!(self
                        .mock
                        .events
                        .iter()
                        .any(|e| matches!(e, Event::Report(XI_REPORT_M3_INTERRUPTION, 0, 0, 0))));
                    assert_eq!(flags, u64::from(XI_START_M3_WITNESS));
                    assert_eq!(fault, 0);
                    let image = unsafe { read_volatile(ctx as *const XiCtx) };
                    assert_eq!(image.xc_state_kind, XI_STATE_ASYNC);
                    assert_eq!(image.xc_rip, CODE);
                    assert_eq!(image.xc_gpr[3], 40); // no guest INC before exit
                    self.returned = Some(image);
                }
            }
            fn forward(&mut self, _: u64, _: [u64; 6], _: *mut XiCtx) -> (u64, u64, bool) {
                panic!("unexpected guest syscall")
            }
            fn raise_trap(
                &mut self,
                form: u32,
                detail: u32,
                addr: u64,
                ctx: *mut XiCtx,
            ) -> Result<(), u64> {
                self.mock.raise_trap(form, detail, addr, ctx)
            }
            fn native_exit(&mut self, _: u64) -> ! {
                panic!("unexpected native exit")
            }
        }
        let (vm, mut cpu) = setup(&[0x48, 0xff, 0xc3, 0xfa]);
        cpu.set_reg(Reg::Rbx, 40);
        cpu.cpu.fpu_fip = 0x1234;
        cpu.cpu.fpu_fcs = 0x37;
        cpu.exit_request().request_exit();
        let mut ctx = new_context();
        let mut witness = Witness {
            mock: Mock::default(),
            returned: None,
            checked: false,
        };
        unsafe {
            dispatch(
                &vm,
                &mut cpu,
                &raw mut ctx,
                XI_START_M3_WITNESS,
                &mut witness,
            )
        };
        assert!(witness.checked);
        assert_eq!(cpu.reg(Reg::Rbx), 41);
        assert_eq!((cpu.cpu.fpu_fip, cpu.cpu.fpu_fcs), (0x1234, 0x37));
    }

    #[test]
    fn checkpoint_code_space_exhaustion_is_a_real_engine_boundary() {
        struct Exhausted;
        impl x86jit_core::Backend for Exhausted {
            fn code_space_exhausted(&self) -> bool {
                true
            }
            fn materialize(
                &self,
                ir: &x86jit_core::ir::IrBlock,
                _: x86jit_core::MemConsistency,
                _: Option<(u64, u64)>,
                _: u64,
            ) -> x86jit_core::cache::CachedBlock {
                x86jit_core::cache::CachedBlock::Interpreted(std::sync::Arc::new(ir.clone()))
            }
        }
        let mut vm = Vm::with_backend(VmConfig::flat(0x4000), Box::new(Exhausted));
        vm.map(CODE, 4096, Prot::RWX, RegionKind::Ram).unwrap();
        vm.write_bytes(CODE, &[0xfa]).unwrap();
        let mut cpu = vm.new_vcpu();
        cpu.set_reg(Reg::Rip, CODE);
        let mut gate = GateProbe::default();
        let mut ctx = new_context();
        assert_eq!(
            unsafe { dispatch(&vm, &mut cpu, &raw mut ctx, 0, &mut gate) }.kind,
            XI_EXIT_UNKNOWN_INSN
        );
        assert_eq!(
            gate.order,
            [
                "checkpoint",
                "deliver",
                "checkpoint",
                "checkpoint",
                "deliver",
                "checkpoint"
            ]
        );
    }

    #[test]
    fn exec_success_never_imports_or_runs_an_old_image_completion() {
        let (vm, mut cpu) = setup(&[0x0f, 0x05, 0x48, 0xff, 0xc5, 0xfa]);
        cpu.set_reg(Reg::Rax, 59);
        let mut gate = GateProbe::default();
        gate.mock.result = (0, 0, false); // invalid successful old guest59 result
        let mut ctx = new_context();
        let stop = unsafe { dispatch(&vm, &mut cpu, &raw mut ctx, 0, &mut gate) };
        assert_eq!(stop.detail, XI_BAD_RETURN);
        assert_eq!(cpu.reg(Reg::Rax), 59); // reject before import
        assert_eq!(cpu.reg(Reg::Rbp), 0); // no old continuation
        assert_eq!(
            gate.order,
            ["checkpoint", "deliver", "checkpoint", "call", "checkpoint"]
        );
        assert_eq!(gate.mock.published.len(), 1);
    }

    #[test]
    fn checkpoint_after_completion_retries_without_replaying_call_or_running_guest() {
        for code in [3, 59, 548, 632, 633, 634] {
            for failed in [false, true] {
                if code == 59 && !failed {
                    continue; // successful exec cannot return in the old image
                }
                let (vm, mut cpu) = setup(&[0x0f, 0x05, 0x48, 0xff, 0xc5, 0xfa]);
                cpu.set_reg(Reg::Rax, code);
                let mut gate = GateProbe {
                    results: [Ok(()), Ok(()), Err(4), Err(4), Ok(())].into(),
                    ..GateProbe::default()
                };
                gate.mock.result = (if failed { 22 } else { 123 }, 456, failed);
                let mut ctx = new_context();
                assert_eq!(
                    unsafe { dispatch(&vm, &mut cpu, &raw mut ctx, 0, &mut gate) }.kind,
                    XI_EXIT_UNKNOWN_INSN
                );
                assert_eq!(
                    gate.mock
                        .events
                        .iter()
                        .filter(|e| matches!(e, Event::Call(..)))
                        .count(),
                    1
                );
                assert!(
                    matches!(gate.mock.events[0], Event::Call(n, _) if n as u32 as u64 == code)
                );
                assert_eq!(cpu.reg(Reg::Rbp), 1); // one original continuation
                for image in &gate.mock.checkpoints[2..] {
                    assert_eq!(image.xc_rip, CODE + 2);
                    assert_eq!(image.xc_gpr[0], if failed { 22 } else { 123 });
                    assert_eq!(image.xc_gpr[2], 456);
                    assert_eq!(image.xc_gpr[5], 0); // INC cannot run on EINTR
                    assert_eq!(image.xc_rflags & 1, u64::from(failed));
                }
                let mut expected = vec!["checkpoint", "deliver", "checkpoint", "call"];
                expected.extend(["checkpoint", "checkpoint", "checkpoint"]);
                if code == 548 {
                    expected.push("coherence"); // including partial-error returns
                }
                expected.extend(["checkpoint", "deliver", "checkpoint"]);
                assert_eq!(gate.order, expected);
            }
        }
    }

    #[test]
    fn checkpoint_observes_fault_pc_only_after_trap_policy_and_before_handler_import() {
        struct Catch {
            fault: Option<XiCtx>,
            gates: Vec<XiCtx>,
            queued: bool,
        }
        impl Forwarder for Catch {
            fn checkpoint(&mut self, ctx: *mut XiCtx) -> Result<(), u64> {
                let image = unsafe { read_volatile(ctx) };
                assert_eq!(image.xc_state_kind, XI_STATE_ASYNC);
                if self.queued {
                    // The pending trap survived policy processing without a
                    // guessed resume PC or guest execution. C3 is read-only.
                    let fault = self.fault.as_ref().unwrap();
                    assert_eq!(image.xc_rip, fault.xc_rip);
                    assert_eq!(image.xc_gpr, fault.xc_gpr);
                    assert_eq!(context_metadata(&image), context_metadata(fault));
                }
                self.gates.push(image);
                Ok(())
            }
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, ctx: *mut XiCtx) -> Result<(), u64> {
                assert!(self.fault.is_none());
                assert_eq!(self.gates.len(), 2); // no checkpoint preempts CTL3
                let image = unsafe { read_volatile(ctx) };
                assert_eq!(image.xc_state_kind, XI_STATE_TRAP);
                self.fault = Some(image);
                self.queued = true;
                Ok(())
            }
            fn sig_deliver(&mut self, _: u64, ctx: *mut XiCtx) -> Result<(), u64> {
                if self.queued {
                    assert_eq!(self.gates.len(), 3); // gate before handler import
                    self.queued = false;
                    unsafe {
                        (*ctx).xc_rip = CODE + 32;
                        (*ctx).xc_gpr[4] = 0x3000;
                        (*ctx).xc_event_seq = 1;
                        (*ctx).xc_ret = XI_RET_CONTEXT;
                    }
                }
                Ok(())
            }
            fn forward(&mut self, _: u64, _: [u64; 6], _: *mut XiCtx) -> (u64, u64, bool) {
                panic!("unexpected GUEST call")
            }
            fn native_exit(&mut self, _: u64) -> ! {
                panic!("unexpected native exit")
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
        }
        for target in [0x5000u64, 0x0000_8000_0000_0000] {
            // Own jump to an unmapped/noncanonical fetch target.
            let mut code = vec![0x48, 0xb8];
            code.extend(target.to_le_bytes());
            code.extend([0xff, 0xe0]);
            let (vm, mut cpu) = setup(&code);
            vm.write_bytes(CODE + 32, &[0xfa]).unwrap();
            cpu.set_reg(Reg::Rsp, 0x0000_8000_0000_0000); // observation, not resume validation
            let mut catcher = Catch {
                fault: None,
                gates: vec![],
                queued: false,
            };
            let mut ctx = new_context();
            assert_eq!(
                unsafe { dispatch(&vm, &mut cpu, &raw mut ctx, 0, &mut catcher) }.kind,
                XI_EXIT_UNKNOWN_INSN
            );
            assert_eq!(catcher.gates.len(), 5);
            assert_eq!(catcher.gates[2].xc_rip, target);
            for gate in &catcher.gates[3..] {
                assert_eq!((gate.xc_rip, gate.xc_event_seq), (CODE + 32, 1));
            }
        }
    }

    fn host_fp_control() -> u64 {
        #[cfg(target_arch = "aarch64")]
        unsafe {
            let value;
            core::arch::asm!("mrs {}, fpcr", out(reg) value, options(nomem, nostack));
            value
        }
        #[cfg(target_arch = "x86_64")]
        unsafe {
            let mut value = 0u32;
            core::arch::asm!("stmxcsr [{}]", in(reg) &mut value, options(nostack));
            u64::from(value)
        }
    }

    #[test]
    fn process_fp_seed_and_guest_arithmetic_preserve_host_control() {
        for jit in [false, true] {
            let backend: Box<dyn x86jit_core::Backend> = if jit {
                Box::new(x86jit_cranelift::JitBackend::new())
            } else {
                Box::new(InterpreterBackend)
            };
            let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
            vm.map(CODE, 0x1000, Prot::RWX, RegionKind::Ram).unwrap();
            // Our own addss xmm0,xmm1; hlt, followed by mulss xmm0,xmm1; hlt.
            vm.write_bytes(CODE, &[0xf3, 0x0f, 0x58, 0xc1, 0xf4])
                .unwrap();
            vm.write_bytes(CODE + 16, &[0xf3, 0x0f, 0x59, 0xc1, 0xf4])
                .unwrap();
            let mut vcpu = vm.new_vcpu();
            let start = XiStart {
                xs_mxcsr: 0x5fbf,
                xs_fpucw: 0xb7f,
                ..XiStart::default()
            };
            let host = host_fp_control();
            seed_process_fp(&mut vcpu.cpu, &start);
            assert_eq!(vcpu.cpu.mxcsr, start.xs_mxcsr);
            assert_eq!(vcpu.cpu.fpu_cw, start.xs_fpucw);
            assert_eq!(host_fp_control(), host);
            // RC-up addition plus independent DAZ-input and FTZ-output
            // witnesses from xlate_mxcsr, including reusing code after a mode change.
            for (mode, rip, lhs, rhs, expected) in [
                (0x5fbf, CODE, 0x3f800000, 0x33800000, 0x3f800001),
                (0x5fbf, CODE + 16, 1, 0x4b000000, 0x00800000),
                (0x5fbf, CODE + 16, 0x00800000, 0x3f000000, 0x00400000),
                (0xdfff, CODE, 0x3f800000, 0x33800000, 0x3f800001),
                (0xdfff, CODE + 16, 1, 0x4b000000, 0),
                (0xdfff, CODE + 16, 0x00800000, 0x3f000000, 0),
            ] {
                vcpu.cpu.mxcsr = mode;
                vcpu.set_reg(Reg::Rip, rip);
                vcpu.set_xmm(0, lhs);
                vcpu.set_xmm(1, rhs);
                assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
                assert_eq!(host_fp_control(), host);
                assert_eq!(vcpu.xmm(0) as u32, expected, "jit={jit}, mode={mode:x}");
                assert_eq!(vcpu.cpu.mxcsr, mode);
            }
            let mut ctx = new_context();
            unsafe { publish(&raw mut ctx, &mut vcpu, XI_START_PUBLISH_FP, CODE, false) };
            assert_eq!(host_fp_control(), host);
            assert_eq!(&ctx.xc_fx[24..28], &0xdfffu32.to_le_bytes());
        }
    }

    #[test]
    fn guest_mxcsr_changes_reuse_double_sites_and_restore_host_control() {
        const DATA: u64 = CODE + 0x1000;
        for jit in [false, true] {
            let backend: Box<dyn x86jit_core::Backend> = if jit {
                Box::new(x86jit_cranelift::JitBackend::new())
            } else {
                Box::new(InterpreterBackend)
            };
            let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
            // Keep changing data off the code page so cache invalidation cannot
            // hide stale MXCSR specialization at the reused instruction sites.
            vm.map(CODE, 0x2000, Prot::RWX, RegionKind::Ram).unwrap();
            // Ordinary eager Cranelift, no warmup tier.
            vm.set_tier_up_after(None);
            // Own ldmxcsr [rdi]; mulsd xmm0,xmm1; stmxcsr [rsi]; hlt.
            vm.write_bytes(
                CODE,
                &[
                    0x0f, 0xae, 0x17, 0xf2, 0x0f, 0x59, 0xc1, 0x0f, 0xae, 0x1e, 0xf4,
                ],
            )
            .unwrap();
            let mut vcpu = vm.new_vcpu();
            let start = XiStart {
                xs_mxcsr: 0x9fc0,
                xs_fpucw: 0x037f,
                ..XiStart::default()
            };
            let host = host_fp_control();
            seed_process_fp(&mut vcpu.cpu, &start);
            // Entry/on, off, on, off again, then exact entry restoration. Unlike
            // the older injection test, the guest itself loads each new mode.
            for mode in [0x9fc0u32, 0x1f80, 0x9fc0, 0x1f80, start.xs_mxcsr] {
                for (lhs, rhs, gradual) in [
                    // DAZ input; FTZ output; smallest subnormal output.
                    (
                        0x000f_ffff_ffff_ffff,
                        0x3ff0_0000_0000_0000,
                        0x000f_ffff_ffff_ffff,
                    ),
                    (
                        0x0010_0000_0000_0000,
                        0x3fe0_0000_0000_0000,
                        0x0008_0000_0000_0000,
                    ),
                    (0x0010_0000_0000_0000, 0x3cb0_0000_0000_0000, 1),
                ] {
                    vm.write_bytes(DATA, &mode.to_le_bytes()).unwrap();
                    vcpu.set_reg(Reg::Rip, CODE);
                    vcpu.set_reg(Reg::Rdi, DATA);
                    vcpu.set_reg(Reg::Rsi, DATA + 4);
                    vcpu.set_xmm(0, lhs);
                    vcpu.set_xmm(1, rhs);
                    assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
                    assert_eq!(host_fp_control(), host, "jit={jit}, mode={mode:x}");
                    assert_eq!(
                        vcpu.xmm(0) as u64,
                        if mode == 0x1f80 { gradual } else { 0 },
                        "jit={jit}, mode={mode:x}, lhs={lhs:x}, rhs={rhs:x}"
                    );
                    let mut stored = [0; 4];
                    vm.read_bytes(DATA + 4, &mut stored).unwrap();
                    assert_eq!(u32::from_le_bytes(stored), vcpu.cpu.mxcsr);
                    // N1: fresh sticky generation remains outside this numeric
                    // controls test; no full arithmetic-status equivalence claim.
                    assert_eq!(vcpu.cpu.mxcsr & !0x3f, mode & !0x3f);
                    assert_eq!(vcpu.cpu.fpu_cw, start.xs_fpucw);
                }
            }
        }
    }

    #[test]
    fn default_main_and_child_fp_state_is_visible_to_guest_in_both_backends() {
        const DATA: u64 = CODE + 0x1000;
        for jit in [false, true] {
            let backend: Box<dyn x86jit_core::Backend> = if jit {
                Box::new(x86jit_cranelift::JitBackend::new())
            } else {
                Box::new(InterpreterBackend)
            };
            let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
            vm.map(CODE, 0x2000, Prot::RWX, RegionKind::Ram).unwrap();
            vm.set_tier_up_after(None);
            // Own stmxcsr [rdi]; fnstcw [rsi]; hlt.
            vm.write_bytes(CODE, &[0x0f, 0xae, 0x1f, 0xd9, 0x3e, 0xf4])
                .unwrap();
            let start = XiStart {
                xs_rip: CODE,
                xs_mxcsr: 0x9fc0,
                xs_fpucw: 0x037f,
                ..XiStart::default()
            };
            let host = host_fp_control();
            let mut main = vm.new_vcpu();
            seed_process_fp(&mut main.cpu, &start);
            let mut child = start_thread(&vm, thread_seed(&main), &start);
            for vcpu in [&mut main, &mut child] {
                vcpu.set_reg(Reg::Rip, CODE);
                vcpu.set_reg(Reg::Rdi, DATA);
                vcpu.set_reg(Reg::Rsi, DATA + 4);
                assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
                assert_eq!(host_fp_control(), host, "jit={jit}");
                let mut stored = [0; 6];
                vm.read_bytes(DATA, &mut stored).unwrap();
                assert_eq!(u32::from_le_bytes(stored[..4].try_into().unwrap()), 0x9fc0);
                assert_eq!(u16::from_le_bytes(stored[4..].try_into().unwrap()), 0x037f);
            }
            // Independent state after adoption; this must not change the child.
            main.cpu.mxcsr = 0x5fbf;
            main.cpu.fpu_cw = 0x0b7f;
            assert_eq!((child.cpu.mxcsr, child.cpu.fpu_cw), (0x9fc0, 0x037f));
        }
    }

    #[test]
    fn seed_clones_entry_gprs_flags_full_fp_and_guest_bases() {
        fn shared<T: Send + Sync>() {}
        shared::<Vm>();
        shared::<CpuState>();
        let (vm, mut creator) = setup(&[0xf4]);
        for i in 0..16 {
            creator.cpu.gpr[i] = 100 + i as u64;
            creator.set_xmm(i, 1000 + i as u128);
            creator.set_ymm_hi(i, 2000 + i as u128);
        }
        creator.cpu.fpu_cw = 0x37f;
        creator.cpu.mxcsr = 0x5fbf;
        creator.cpu.fpr[2] = [0xa5; 10];
        creator.set_reg(Reg::FsBase, 0x4321);
        creator.set_reg(Reg::GsBase, 0x9876);
        creator.set_flags(Flags {
            cf: true,
            df: true,
            ..Flags::default()
        });
        let original = creator.cpu.clone();
        let seed = thread_seed(&creator);
        assert_eq!(creator.cpu.gpr, original.gpr);
        let start = XiStart {
            xs_rip: CODE,
            xs_rsp: CODE + 0xff8,
            xs_rdi: 0x1234,
            xs_fsbase: 0x5678,
            // Adoption inherits the creator, not the process's initial FP mode.
            xs_mxcsr: 0x9fc0,
            ..XiStart::default()
        };
        let child = start_thread(&vm, seed, &start);
        for i in 0..16 {
            let expected = match i {
                1 => original.gpr[10],
                4 => start.xs_rsp,
                5 => 0,
                7 => start.xs_rdi,
                11 => original.flags.to_rflags() | 0x200,
                _ => original.gpr[i],
            };
            assert_eq!(child.cpu.gpr[i], expected, "register {i}");
        }
        assert_eq!(child.flags(), original.flags);
        assert_eq!(child.reg(Reg::Rip), CODE);
        assert_eq!(child.reg(Reg::FsBase), 0x5678);
        assert_eq!(child.reg(Reg::GsBase), 0x9876);
        assert_eq!(child.cpu.xmm, original.xmm);
        assert_eq!(child.cpu.ymm_hi, original.ymm_hi);
        assert_eq!(child.cpu.fpr, original.fpr);
        assert_eq!(child.cpu.fpu_cw, original.fpu_cw);
        assert_eq!(child.cpu.mxcsr, original.mxcsr);
        assert_ne!(child.cpu.source_id, original.source_id);
    }

    #[test]
    fn thread_context_identity_is_fresh_and_shared_source_survives_inheritance() {
        use std::sync::Arc;
        use x86jit_core::{CpuSource, RandomKind, TscSample};
        #[derive(Debug)]
        struct Source;
        impl CpuSource for Source {
            fn read_tsc(&self, id: u64) -> TscSample {
                TscSample {
                    counter: 100,
                    aux: crate::cpu::processor_slot(id),
                }
            }
            fn read_random(&self, _: u64, _: RandomKind, _: u8) -> Option<u64> {
                None
            }
        }
        let reference =
            crate::cpu::ReferenceCpu::parse(include_str!("../../profiles/reference.cpuid"))
                .unwrap();
        let mut vm = Vm::with_backend(VmConfig::flat(0x4000), Box::new(InterpreterBackend));
        vm.set_cpuid_table(Some(reference.table));
        vm.set_cpu_source(Some(Arc::new(Source)));
        let mut parent = vm.new_vcpu();
        parent.cpu.cpuid_overrides.xcr0 = Some(reference.xcr0);
        crate::cpu::assign_context(&mut parent.cpu);
        // A creator-only leaf override must not survive register inheritance.
        parent.cpu.cpuid_overrides.leaves.insert(
            (7, 0),
            x86jit_core::CpuidOverride {
                mask: x86jit_core::CpuidRegisters::new(0, 1, 0, 0),
                value: x86jit_core::CpuidRegisters::ZERO,
            },
        );
        let start = XiStart::default();
        // Keep all children live: IDs describe processors and repeat after 8,
        // while the engine source identity remains distinct for every context.
        let children: Vec<_> = (1..=16)
            .map(|_| start_thread(&vm, thread_seed(&parent), &start))
            .collect();
        for (i, child) in children.iter().enumerate() {
            let id = i as u64 + 1;
            let slot = crate::cpu::processor_slot(id);
            assert_eq!(child.cpu.source_id, id);
            assert_eq!(child.cpu.cpuid(1, 0).ebx >> 24, slot);
            for sub in [0, 1, 2, 3, 255] {
                assert_eq!(child.cpu.cpuid(0xb, sub).edx, slot);
            }
            assert_eq!(child.cpu.cpuid_overrides.xcr0, Some(reference.xcr0));
            assert!(!child.cpu.cpuid_overrides.leaves.contains_key(&(7, 0)));
            let source = child.cpu.cpu_source.as_ref().unwrap();
            assert!(Arc::ptr_eq(source, parent.cpu.cpu_source.as_ref().unwrap()));
            assert_eq!(source.read_tsc(child.cpu.source_id).aux, slot);
        }
    }

    #[test]
    fn cpuid_and_rdtscp_execute_with_distinct_parent_child_ids_in_both_backends() {
        use std::sync::Arc;
        use x86jit_core::{CpuSource, RandomKind, TscSample};
        #[derive(Debug)]
        struct Source;
        impl CpuSource for Source {
            fn read_tsc(&self, id: u64) -> TscSample {
                TscSample {
                    counter: 0x1234_5678_9abc_def0,
                    aux: crate::cpu::processor_slot(id),
                }
            }
            fn read_random(&self, _: u64, _: RandomKind, _: u8) -> Option<u64> {
                None
            }
        }
        for jit in [false, true] {
            let backend: Box<dyn x86jit_core::Backend> = if jit {
                Box::new(x86jit_cranelift::JitBackend::new())
            } else {
                Box::new(InterpreterBackend)
            };
            let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
            vm.map(CODE, 0x1000, Prot::RWX, RegionKind::Ram).unwrap();
            vm.write_bytes(CODE, &[0x0f, 0xa2, 0xf4]).unwrap(); // CPUID; HLT.
            vm.write_bytes(CODE + 16, &[0x0f, 0x01, 0xf9, 0xf4])
                .unwrap(); // RDTSCP; HLT.
            vm.write_bytes(CODE + 32, &[0x0f, 0x01, 0xd0, 0xf4])
                .unwrap(); // XGETBV; HLT.
            let reference =
                crate::cpu::ReferenceCpu::parse(include_str!("../../profiles/reference.cpuid"))
                    .unwrap();
            vm.set_cpuid_table(Some(reference.table));
            vm.set_cpu_source(Some(Arc::new(Source)));
            let mut parent = vm.new_vcpu();
            parent.cpu.cpuid_overrides.xcr0 = Some(reference.xcr0);
            crate::cpu::assign_context(&mut parent.cpu);
            let mut child = start_thread(&vm, thread_seed(&parent), &XiStart::default());
            for (slot, vcpu) in [(0, &mut parent), (1, &mut child)] {
                for (leaf, sub) in [(1, 0), (0xb, 0), (0xb, 2), (0xb, 255)] {
                    vcpu.set_reg(Reg::Rip, CODE);
                    vcpu.set_reg(Reg::Rax, leaf);
                    vcpu.set_reg(Reg::Rcx, sub);
                    assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
                    let actual = if leaf == 1 {
                        vcpu.reg(Reg::Rbx) >> 24
                    } else {
                        vcpu.reg(Reg::Rdx)
                    };
                    assert_eq!(actual, slot, "jit={jit}, leaf={leaf:#x}/{sub}");
                }
                vcpu.set_reg(Reg::Rip, CODE + 16);
                assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
                assert_eq!(vcpu.reg(Reg::Rcx), slot);
                assert_eq!(vcpu.reg(Reg::Rax), 0x9abc_def0);
                assert_eq!(vcpu.reg(Reg::Rdx), 0x1234_5678);
                vcpu.set_reg(Reg::Rip, CODE + 32);
                vcpu.set_reg(Reg::Rcx, 0);
                assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
                assert_eq!(vcpu.reg(Reg::Rax), reference.xcr0);
                assert_eq!(vcpu.reg(Reg::Rdx), 0);
            }
        }
    }

    #[test]
    fn prepare_precedes_one_guest_call_and_exit_never_executes_next_instruction() {
        struct Threads {
            events: Vec<&'static str>,
            fail: bool,
        }
        impl Forwarder for Threads {
            fn checkpoint(&mut self, ctx: *mut XiCtx) -> Result<(), u64> {
                let image = unsafe { read_volatile(ctx) };
                assert_eq!(
                    image.xc_aux,
                    if image.xc_ret == XI_RET_CONTEXT {
                        [123, 0]
                    } else {
                        [0; 2]
                    }
                );
                self.events.push("checkpoint");
                Ok(())
            }
            fn native_exit(&mut self, status: u64) -> ! {
                panic!("unexpected native_exit({status})")
            }
            fn prepare_thread(&mut self, seed: CpuSnapshot) -> Result<u64, u64> {
                self.events.push("prepare");
                assert_eq!(seed.gpr[0], 455);
                assert_eq!(seed.gpr[1], 0xaaaa);
                Ok(123)
            }
            fn finish_thread(&mut self, failed: bool) {
                self.events
                    .push(if failed { "cancel/join" } else { "detach" });
            }
            fn forward(&mut self, number: u64, _: [u64; 6], ctx: *mut XiCtx) -> (u64, u64, bool) {
                if number as u32 == 455 {
                    self.events.push("455");
                    assert_eq!(unsafe { (*ctx).xc_aux }, [123, 0]);
                    let result = (if self.fail { 14 } else { 0 }, 0, self.fail);
                    unsafe {
                        complete(ctx, result);
                    }
                    result
                } else {
                    assert_eq!(number as u32, 431);
                    self.events.push("431");
                    assert_eq!(unsafe { (*ctx).xc_aux }, [0, 0]);
                    unsafe { (*ctx).xc_ret = XI_RET_THR_EXIT };
                    (0, 0, false)
                }
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {
                panic!("report");
            }
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                panic!("executed after thread exit");
            }
        }
        for fail in [false, true] {
            let (vm, mut vcpu) = setup(&[0x0f, 0x05, 0xb8, 0xaf, 1, 0, 0, 0x0f, 0x05, 0x0f, 0x0b]);
            vcpu.set_reg(Reg::Rax, 455);
            vcpu.set_reg(Reg::R10, 0xaaaa);
            let mut threads = Threads {
                events: vec![],
                fail,
            };
            let mut ctx = new_context();
            let stop = unsafe {
                dispatch(
                    &vm,
                    &mut vcpu,
                    &raw mut ctx,
                    XI_START_RET_IRET,
                    &mut threads,
                )
            };
            assert_eq!(stop.kind, THREAD_EXIT);
            assert_eq!(
                threads.events,
                [
                    "checkpoint",
                    "checkpoint",
                    "prepare",
                    "455",
                    "checkpoint",
                    if fail { "cancel/join" } else { "detach" },
                    "checkpoint",
                    "checkpoint",
                    "431"
                ]
            );
        }
    }

    #[test]
    fn failed_host_prepare_reports_init_and_never_forwards() {
        struct FailedPrepare {
            mock: Mock,
            reaped: bool,
        }
        impl Forwarder for FailedPrepare {
            fn prepare_thread(&mut self, _: CpuSnapshot) -> Result<u64, u64> {
                Err(35)
            }
            fn finish_thread(&mut self, failed: bool) {
                assert!(failed);
                self.reaped = true;
            }
            fn forward(&mut self, _: u64, _: [u64; 6], _: *mut XiCtx) -> (u64, u64, bool) {
                panic!("must not forward guest 455");
            }
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                panic!("must not execute after init failure");
            }
            fn report(&mut self, kind: u32, a: u64, b: u64, c: u64) {
                assert!(self.reaped);
                self.mock.report(kind, a, b, c);
            }
            fn native_exit(&mut self, status: u64) -> ! {
                std::panic::panic_any(status)
            }
        }
        let (vm, mut vcpu) = setup(&[0x0f, 0x05, 0xf4]);
        vcpu.set_reg(Reg::Rax, 455);
        let mut mock = FailedPrepare {
            mock: Mock::default(),
            reaped: false,
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut ctx = new_context();
            unsafe { dispatch(&vm, &mut vcpu, &raw mut ctx, XI_START_RET_IRET, &mut mock) };
        }));
        assert_eq!(result.unwrap_err().downcast_ref::<u64>(), Some(&70));
        assert_eq!(
            mock.mock.events,
            [Event::Report(
                XI_REPORT_INIT,
                u64::from(XI_INIT_START),
                35,
                0
            )]
        );
    }

    #[test]
    fn shared_vm_runs_independent_vcpus_on_eight_host_threads() {
        let (vm, _) = setup(&[0xb8, 0x34, 0x12, 0, 0, 0xf4]);
        let vm = std::sync::Arc::new(vm);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let vm = std::sync::Arc::clone(&vm);
                let barrier = std::sync::Arc::clone(&barrier);
                std::thread::spawn(move || {
                    let mut vcpu = vm.new_vcpu();
                    vcpu.set_reg(Reg::Rip, CODE);
                    barrier.wait();
                    assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
                    assert_eq!(vcpu.reg(Reg::Rax), 0x1234);
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
    }

    #[test]
    fn syscall_entry_image_and_v3_iret_completion() {
        for iret in [true] {
            for cf in [false, true] {
                let (vm, mut vcpu) = setup(&[0x0f, 0x05, 0xf4]);
                for i in 0..16 {
                    vcpu.cpu.gpr[i] = 100 + i as u64;
                }
                // Only the low guest EAX bits reach the XI code.
                vcpu.set_reg(Reg::Rax, 0xffff_ffff_0000_0004);
                vcpu.set_reg(Reg::FsBase, 0x1234);
                vcpu.set_reg(Reg::GsBase, 0x5678);
                let mut flags = Flags {
                    cf: !cf,
                    zf: true,
                    df: true,
                    of: true,
                    ..Flags::default()
                };
                flags.set_pf(true);
                flags.set_af(true);
                vcpu.set_flags(flags);
                let mut entry = vcpu.cpu.gpr;
                let entry_flags = flags.to_rflags() | 0x200;
                entry[1] = entry[10];
                entry[11] = entry_flags;
                let mut mock = Mock {
                    result: (if cf { 9 } else { 123 }, if cf { 102 } else { 456 }, cf),
                    ..Mock::default()
                };
                assert_eq!(
                    run(
                        &vm,
                        &mut vcpu,
                        if iret { XI_START_RET_IRET } else { 0 },
                        &mut mock
                    )
                    .kind,
                    XI_EXIT_EXCEPTION
                );
                assert_eq!(
                    mock.events[0],
                    Event::Call(0x5849_0001_0000_0004, [107, 106, 102, 110, 108, 109])
                );
                let published = mock.published[0];
                assert_eq!(published.xc_err, 2); // native fast_syscall_common
                assert_eq!(published.xc_gpr, entry);
                assert_eq!(published.xc_rip, CODE + 2);
                assert_eq!(published.xc_rflags, entry_flags);
                assert_eq!((published.xc_fsbase, published.xc_gsbase), (0x1234, 0x5678));
                assert_eq!(
                    (published.xc_ret, published.xc_flags, published.xc_aux),
                    (0, XI_CTX_FP, [0; 2])
                );
                flags.cf = cf;
                flags.if_ = true;
                assert_eq!(vcpu.flags(), flags);
                assert_eq!(vcpu.reg(Reg::Rax), if cf { 9 } else { 123 });
                assert_eq!(vcpu.reg(Reg::Rdx), if cf { 102 } else { 456 });
                assert_eq!(vcpu.reg(Reg::Rcx), if iret { 110 } else { CODE + 2 });
                assert_eq!(
                    vcpu.reg(Reg::R11),
                    if iret {
                        entry_flags
                    } else {
                        flags.to_rflags() | 0x200
                    }
                );
                assert_ne!(vcpu.reg(Reg::R11) & 0x200, 0);
                for reg in [Reg::R8, Reg::R9, Reg::R10] {
                    assert_eq!(
                        vcpu.reg(reg),
                        if iret {
                            entry[reg.gpr_index().unwrap()]
                        } else {
                            0
                        }
                    );
                }
                for i in [3, 4, 5, 6, 7, 12, 13, 14, 15] {
                    assert_eq!(vcpu.cpu.gpr[i], entry[i]);
                }
                // The first gate observes K's mailbox before import; the later
                // execution checkpoints publish the imported CPU.
                assert_eq!(mock.checkpoints.len(), 5);
                assert_eq!(mock.checkpoints[2].xc_ret, XI_RET_CONTEXT);
                for image in &mock.checkpoints[3..] {
                    assert_eq!(image.xc_gpr, vcpu.cpu.gpr);
                    assert_eq!(image.xc_rip, CODE + 2);
                    assert_eq!(image.xc_state_kind, XI_STATE_ASYNC);
                }
                // The following HLT publishes plain post-return GPRs, not an entry frame.
                assert_eq!(mock.published[1].xc_gpr, vcpu.cpu.gpr);
                assert_eq!(mock.published[1].xc_rip, CODE + 2);
            }
        }
    }

    #[test]
    fn fsbase_return_is_used_by_following_fs_load() {
        // syscall; mov rax, fs:[0]; hlt
        let (vm, mut vcpu) = setup(&[0x0f, 0x05, 0x64, 0x48, 0x8b, 0x04, 0x25, 0, 0, 0, 0, 0xf4]);
        vm.write_bytes(CODE + 0x800, &0xdead_beef_1234_5678u64.to_le_bytes())
            .unwrap();
        let mut mock = Mock {
            fsbase: Some(CODE + 0x800),
            ..Mock::default()
        };
        run(&vm, &mut vcpu, XI_START_RET_IRET, &mut mock);
        assert_eq!(vcpu.reg(Reg::FsBase), CODE + 0x800);
        assert_eq!(vcpu.reg(Reg::Rax), 0xdead_beef_1234_5678);
        assert_eq!(mock.published[1].xc_ret, 0); // Publication clears prior return bits.
    }

    #[test]
    fn exception_forms_and_saved_rips() {
        // FreeBSD saves both RIP and si_addr at the CD opcode for a rejected
        // INT gate. Trap numbers are FreeBSD's, not vectors.
        for (code, form, vector, offset, addr_offset, trapno, err) in [
            (&[0xcd, 0x41][..], XI_TRAP_INTN, 0x41, 0, 0, 9, 0x20a),
            (&[0xcc][..], XI_TRAP_EXC, 3, 1, 1, 3, 0),
            (&[0xcd, 0x03][..], XI_TRAP_INTN, 3, 2, 2, 3, 0),
            (&[0xcd, 0x04][..], XI_TRAP_INTN, 4, 2, 2, 20, 0),
            (&[0xf1][..], XI_TRAP_EXC, 1, 1, 1, 10, 0),
            (&[0xcd, 0x01][..], XI_TRAP_INTN, 1, 0, 0, 9, 10),
            (&[0x0f, 0x0b][..], XI_TRAP_EXC, 6, 0, 0, 1, 0),
            (
                &[0x66, 0xb8, 0xcd, 0x06, 0x0f, 0x0b][..],
                XI_TRAP_EXC,
                6,
                4,
                4,
                1,
                0,
            ),
            (&[0xf4][..], XI_TRAP_PRIV, 0, 0, 0, 9, 0),
            (&[0xf7, 0xf1][..], XI_TRAP_EXC, 0, 0, 0, 18, 0), // div ecx, zero
            (&[0xf7, 0xf9][..], XI_TRAP_EXC, 0, 0, 0, 18, 0), // idiv ecx, zero
            (
                &[0xb8, 0, 1, 0, 0, 0xb1, 1, 0xf6, 0xf1][..], // div cl, overflow
                XI_TRAP_EXC,
                0,
                7,
                7,
                18,
                0,
            ),
        ] {
            let (vm, mut vcpu) = setup(code);
            let mut mock = Mock::default();
            let mut ctx = new_context();
            // Non-page trap entries clear addr while replacing trap number/error.
            ctx.xc_fault_addr = 0xdead;
            ctx.xc_err = 0xbeef;
            ctx.xc_trapno = 27;
            let stop = unsafe { dispatch(&vm, &mut vcpu, &raw mut ctx, 0, &mut mock) };
            let expected_addr = CODE + addr_offset;
            assert_eq!(
                mock.events,
                [Event::Trap(form, vector, expected_addr)],
                "{code:02x?}"
            );
            let image = mock.published[0];
            assert_eq!(image.xc_rip, CODE + offset, "{code:02x?}");
            assert_eq!(vcpu.reg(Reg::Rip), image.xc_rip, "{code:02x?}");
            assert_eq!(stop.rip, image.xc_rip, "{code:02x?}");
            assert_eq!(image.xc_fault_addr, 0, "{code:02x?}");
            assert_eq!(image.xc_trapno, trapno, "{code:02x?}");
            assert_eq!(image.xc_err, err, "{code:02x?}");
            assert_eq!(image.xc_state_kind, XI_STATE_TRAP);
            assert_eq!(stop.kind, XI_EXIT_EXCEPTION);
        }
    }

    #[test]
    fn fault_forms_access_and_rip() {
        for (address, base, operand, form, detail) in [
            (
                0x8000_0000_0000u64,
                0xb8,
                &[0x48, 0x8b, 0x18][..],
                XI_TRAP_EXC,
                13,
            ),
            (0, 0xb8, &[0x48, 0x8b, 0x18][..], XI_TRAP_PGFLT, XI_ACC_READ),
            (
                0x8000,
                0xb8,
                &[0x48, 0x89, 0x18][..],
                XI_TRAP_PGFLT,
                XI_ACC_WRITE,
            ),
            (
                0xffff_8000_0000_0000,
                0xb8,
                &[0x48, 0x8b, 0x18][..],
                XI_TRAP_PGFLT,
                XI_ACC_READ,
            ),
            (
                0xffff_7fff_ffff_ffff,
                0xb8,
                &[0x48, 0x8b, 0x18][..],
                XI_TRAP_EXC,
                13,
            ),
            // movabs address,rsp/rbp; mov rbx,[rsp/rbp]: SS references.
            (
                0x8000_0000_0000,
                0xbc,
                &[0x48, 0x8b, 0x1c, 0x24][..],
                XI_TRAP_EXC,
                12,
            ),
            (
                0x8000_0000_0000,
                0xbd,
                &[0x48, 0x8b, 0x5d, 0][..],
                XI_TRAP_EXC,
                12,
            ),
            // movaps xmm0,[rax], misaligned within mapped RAM.
            (CODE + 0x801, 0xb8, &[0x0f, 0x28, 0x00][..], XI_TRAP_EXC, 13),
        ] {
            let mut code = vec![0x48, base];
            code.extend(address.to_le_bytes());
            code.extend(operand);
            let (vm, mut vcpu) = setup(&code);
            let mut mock = Mock::default();
            run(&vm, &mut vcpu, 0, &mut mock);
            let fault_addr = if form == XI_TRAP_PGFLT {
                address
            } else {
                CODE + 10
            };
            assert_eq!(mock.events, [Event::Trap(form, detail, fault_addr)]);
            let image = mock.published[0];
            assert_eq!(image.xc_rip, CODE + 10);
            assert_eq!(image.xc_gpr, vcpu.cpu.gpr);
            assert_eq!(
                image.xc_fault_addr,
                if form == XI_TRAP_PGFLT { fault_addr } else { 0 }
            );
            assert_eq!(
                image.xc_trapno,
                match (form, detail) {
                    (XI_TRAP_PGFLT, _) => 12,
                    (XI_TRAP_EXC, 12) => 27,
                    _ => 9,
                }
            );
            assert_eq!(
                image.xc_err,
                if form == XI_TRAP_PGFLT {
                    4 | if detail == XI_ACC_WRITE { 2 } else { 0 }
                } else {
                    0
                }
            );
        }
    }

    #[test]
    fn noncanonical_fetch_still_uses_noncanon_at_target() {
        let target = 0x8000_0000_0000u64;
        let mut code = vec![0x48, 0xb8]; // movabs target,rax; jmp rax
        code.extend(target.to_le_bytes());
        code.extend([0xff, 0xe0]);
        let (vm, mut vcpu) = setup(&code);
        let mut mock = Mock::default();
        let stop = run(&vm, &mut vcpu, 0, &mut mock);
        assert_eq!(mock.events, [Event::Trap(XI_TRAP_NONCANON, 0, target)]);
        assert_eq!(mock.published[0].xc_rip, target);
        assert_eq!(mock.published[0].xc_fault_addr, 0);
        assert_eq!(mock.published[0].xc_trapno, 9);
        assert_eq!(mock.published[0].xc_err, 0);
        assert_eq!(stop.rip, target);
    }

    #[test]
    fn register_fixture_stc_lifts_but_cli_sti_remain_unknown() {
        // xlate_regs: mov eax,0x7fffffff; add eax,1; stc; std.
        let (vm, mut vcpu) = setup(&[
            0xb8, 0xff, 0xff, 0xff, 0x7f, 0x83, 0xc0, 1, 0xf9, 0xfd, 0xf4,
        ]);
        let mut mock = Mock::default();
        assert_eq!(run(&vm, &mut vcpu, 0, &mut mock).kind, XI_EXIT_EXCEPTION);
        assert_eq!(mock.events, [Event::Trap(XI_TRAP_PRIV, 0, CODE + 10)]);
        assert_eq!(mock.published[0].xc_rip, CODE + 10);
        assert!(vcpu.flags().cf && vcpu.flags().of && vcpu.flags().df);
        for opcode in [0xfa, 0xfb] {
            // cli; sti are still Real16-only.
            let (vm, mut vcpu) = setup(&[opcode]);
            let mut mock = Mock::default();
            assert_eq!(run(&vm, &mut vcpu, 0, &mut mock).kind, XI_EXIT_UNKNOWN_INSN);
        }
    }

    #[test]
    fn fetch_below_host_ram_guest_base_is_pgflt_execute() {
        // Aligned owned backing models a nonzero identity-window base without
        // mapping low host addresses on macOS. Memory owns the backing via dtor.
        let backing = Box::new([0u128; 0x300]);
        let ptr = Box::into_raw(backing).cast::<u8>();
        let mut vm = Vm::with_backend_host_ram(
            VmConfig::reserved(0x4000),
            Box::new(InterpreterBackend),
            HostRam {
                ptr,
                len: 0x3000,
                guest_base: CODE,
                dtor: Box::new(|ptr, _| unsafe {
                    drop(Box::from_raw(ptr.cast::<[u128; 0x300]>()))
                }),
                protect: None,
            },
        )
        .unwrap();
        vm.map(CODE, 0x1000, Prot::RWX, RegionKind::Ram).unwrap();
        vm.write_bytes(CODE, &[0x31, 0xc0, 0xff, 0xe0]).unwrap(); // xor eax,eax; jmp rax
        let mut vcpu = vm.new_vcpu();
        vcpu.set_reg(Reg::Rip, CODE);
        let mut mock = Mock::default();
        let stop = run(&vm, &mut vcpu, 0, &mut mock);
        assert_eq!(mock.events, [Event::Trap(XI_TRAP_PGFLT, XI_ACC_EXEC, 0)]);
        assert_eq!(stop.rip, 0);
        assert_eq!(mock.published[0].xc_rip, 0);
        assert_eq!(mock.published[0].xc_fault_addr, 0);
        assert_eq!(mock.published[0].xc_trapno, 12);
        assert_eq!(mock.published[0].xc_err, 20);
    }

    #[test]
    fn refused_traps_and_accessible_span_fault_stop() {
        for (code, kind) in [
            (&[0x0f, 0x0b][..], XI_EXIT_EXCEPTION),
            (
                &[0x48, 0xa1, 0, 0x80, 0, 0, 0, 0, 0, 0][..],
                XI_EXIT_UNMAPPED,
            ),
        ] {
            let (vm, mut vcpu) = setup(code);
            let mut mock = Mock {
                trap_result: Some(22),
                ..Mock::default()
            };
            assert_eq!(run(&vm, &mut vcpu, 0, &mut mock).kind, kind);
            assert_eq!(mock.events.len(), 1);
        }
    }

    #[test]
    fn pgflt_protocol_errors_are_not_span_limits() {
        // EPROTO (NO_CTX) or any errno other than EINVAL is a protocol failure.
        let (vm, mut vcpu) = setup(&[0x48, 0xa1, 0, 0x80, 0, 0, 0, 0, 0, 0]);
        let mut mock = Mock {
            trap_result: Some(92),
            ..Mock::default()
        };
        assert_eq!(run(&vm, &mut vcpu, 0, &mut mock).kind, XI_EXIT_EXCEPTION);
    }

    #[test]
    fn int80_never_forwards() {
        let (vm, mut vcpu) = setup(&[0xcd, 0x80]);
        let mut mock = Mock::default();
        assert_eq!(
            run(&vm, &mut vcpu, 0, &mut mock),
            Stop {
                kind: XI_EXIT_INT80,
                rip: CODE + 2,
                detail: 0
            }
        );
        assert!(mock.events.is_empty());
    }

    #[test]
    fn port_io_stops_without_a_guest_call_or_trap() {
        let (vm, mut vcpu) = setup(&[0xe4, 0x80]); // in al, 0x80
        let mut mock = Mock::default();
        assert_eq!(
            run(&vm, &mut vcpu, 0, &mut mock),
            Stop {
                kind: XI_EXIT_PORTIO,
                rip: CODE + 2,
                detail: 0x80,
            }
        );
        assert!(mock.events.is_empty());
    }

    #[test]
    fn port_strings_stop_at_the_embedder_boundary() {
        for (code, end) in [(&[0x6c][..], CODE), (&[0x6e][..], CODE + 1)] {
            let (vm, mut cpu) = setup(code);
            cpu.set_reg(Reg::Rdx, 0x80);
            cpu.set_reg(Reg::Rsi, CODE + 16);
            let mut mock = Mock::default();
            assert_eq!(
                run(&vm, &mut cpu, 0, &mut mock),
                Stop {
                    kind: XI_EXIT_PORTIO,
                    rip: end,
                    detail: 0x80
                }
            );
            assert!(mock.events.is_empty());
        }
    }

    #[test]
    fn lift_report_packs_all_fifteen_bytes_and_length() {
        // CLI remains a decoded lift gap; INS now exits through port I/O.
        let code = [0xfa, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14];
        let (vm, mut vcpu) = setup(&code);
        let mut mock = Mock::default();
        assert_eq!(run(&vm, &mut vcpu, 0, &mut mock).kind, XI_EXIT_UNKNOWN_INSN);
        // MEASURED: this pin zero-pads bytes beyond the unsupported instruction.
        assert_eq!(
            mock.events,
            [Event::Report(XI_REPORT_LIFT, CODE, 0xfa, 1 << 56)]
        );
        mock.events.clear();
        report_lift(&mut mock, CODE, code, 15);
        assert_eq!(
            mock.events,
            [Event::Report(
                XI_REPORT_LIFT,
                CODE,
                u64::from_le_bytes(code[..8].try_into().unwrap()),
                u64::from_le_bytes([8, 9, 10, 11, 12, 13, 14, 15])
            )]
        );
    }

    #[test]
    fn normal_memory_report_emits_the_forwarders_boolean_exec_history() {
        for state in [false, true] {
            let (vm, mut cpu) = setup(&[0x0f, 0x05]);
            cpu.set_reg(Reg::Rax, 1);
            let mut mock = Mock {
                shared_exec: Some(state),
                ..Mock::default()
            };
            run(&vm, &mut cpu, 0, &mut mock);
            assert!(mock.events.iter().any(|row| matches!(row,
                Event::Report(XI_REPORT_MEM, XI_MEM_SHARED_EXEC_EVER, value, _)
                    if *value == u64::from(state))));
        }
    }
    #[test]
    fn stats_count_guest_calls_and_precede_exit() {
        // getpid; syscall; mov eax,1; syscall; hlt
        let (vm, mut vcpu) = setup(&[0x0f, 0x05, 0xb8, 1, 0, 0, 0, 0x0f, 0x05, 0xf4]);
        vcpu.set_reg(Reg::Rax, 20);
        let mut mock = Mock::default();
        run(&vm, &mut vcpu, XI_START_RET_IRET, &mut mock);
        assert!(matches!(
            mock.events[0],
            Event::Call(0x5849_0001_0000_0014, _)
        ));
        let mem_count = XI_MEM_SHARED_CHILD_RETIRE_NOT_FOUND as usize;
        let sample_end = 1 + mem_count + XI_TIME_FETCH_MISS_OTHER_NS as usize;
        let samples = &mock.events[1..sample_end];
        let Event::Report(XI_REPORT_MEM, XI_MEM_COMPILED_UNITS_LIVE, _, sequence) = samples[0]
        else {
            panic!("missing final memory sample")
        };
        assert!(sequence >> 32 > 0 && sequence as u32 > 0);
        for (i, row) in samples[..mem_count].iter().enumerate() {
            assert!(matches!(row, Event::Report(XI_REPORT_MEM, field, _, seq)
                if *field == (i + 1) as u64 && *seq == sequence));
        }
        for (i, row) in samples[mem_count..].iter().enumerate() {
            assert!(matches!(row, Event::Report(XI_REPORT_TIME, field, _, seq)
                if *field == (i + 1) as u64 && *seq == sequence));
        }
        assert_eq!(
            mock.events[sample_end],
            Event::Report(XI_REPORT_STATS, vm.backend.compile_ns(), 2, 0)
        );
        assert!(matches!(
            mock.events[sample_end + 1],
            Event::Call(0x5849_0001_0000_0001, _)
        ));
    }

    #[test]
    fn fp_publication_is_mandatory_and_preserves_vcpu() {
        let (_, mut vcpu) = setup(&[0xf4]);
        vcpu.cpu.fpu_top = 5;
        vcpu.cpu.fpu_sw = 0x21;
        vcpu.cpu.fpu_empty = 0x5a;
        vcpu.cpu.fpu_cw = 0x37f;
        vcpu.cpu.fpu_fop = 0x5ab;
        vcpu.cpu.fpu_fip = 0x1234_5678_9abc_def0;
        vcpu.cpu.fpu_fdp = 0xfedc_ba98_7654_3210;
        vcpu.cpu.fpu_fcs = 0x33;
        vcpu.cpu.fpu_fds = 0x2b;
        vcpu.cpu.mxcsr = 0xdfff;
        for i in 0..16 {
            vcpu.set_xmm(i, 0x1234 + i as u128);
            vcpu.set_ymm_hi(i, 0xabcd + i as u128);
        }
        for i in 0..8 {
            vcpu.cpu.fpr[i] = [i as u8; 10];
        }
        let saved = vcpu.cpu.clone();
        let mut ctx = new_context();
        ctx.xc_ret = u32::MAX;
        ctx.xc_flags = XI_CTX_FP;
        ctx.xc_fx.fill(0xaa);
        ctx.xc_ymmh.fill(0xbb);
        unsafe { publish(&raw mut ctx, &mut vcpu, 0, CODE, false) };
        assert_eq!(ctx.xc_ret, 0);
        assert_eq!(ctx.xc_flags, XI_CTX_FP);
        assert_ne!(ctx.xc_fx, [0xaa; 512]);
        assert_ne!(ctx.xc_ymmh, [0xbb; 256]);
        unsafe { publish(&raw mut ctx, &mut vcpu, XI_START_PUBLISH_FP, CODE, false) };
        assert_eq!(ctx.xc_flags, XI_CTX_FP);
        assert_eq!(&ctx.xc_fx[..2], &0x37fu16.to_le_bytes());
        assert_eq!(&ctx.xc_fx[2..4], &((5u16 << 11) | 0x21).to_le_bytes());
        assert_eq!(ctx.xc_fx[4], !0x5a);
        assert_eq!(&ctx.xc_fx[6..8], &saved.fpu_fop.to_le_bytes());
        assert_eq!(&ctx.xc_fx[8..16], &saved.fpu_fip.to_le_bytes());
        assert_eq!(&ctx.xc_fx[16..24], &saved.fpu_fdp.to_le_bytes());
        assert_eq!(&ctx.xc_fx[24..28], &saved.mxcsr.to_le_bytes());
        for i in 0..8 {
            assert_eq!(
                &ctx.xc_fx[32 + i * 16..42 + i * 16],
                &saved.fpr[(5 + i) & 7]
            );
        }
        for i in 0..16 {
            assert_eq!(
                &ctx.xc_fx[160 + i * 16..176 + i * 16],
                &saved.xmm[i].to_le_bytes()
            );
            assert_eq!(
                &ctx.xc_ymmh[i * 16..(i + 1) * 16],
                &saved.ymm_hi[i].to_le_bytes()
            );
        }
        assert_eq!(vcpu.cpu.fpu_top, saved.fpu_top);
        assert_eq!(vcpu.cpu.fpu_sw, saved.fpu_sw);
        assert_eq!(vcpu.cpu.fpu_fop, saved.fpu_fop);
        assert_eq!(vcpu.cpu.fpu_fip, saved.fpu_fip);
        assert_eq!(vcpu.cpu.fpu_fdp, saved.fpu_fdp);
        assert_eq!(vcpu.cpu.fpu_fcs, saved.fpu_fcs);
        assert_eq!(vcpu.cpu.fpu_fds, saved.fpu_fds);
        assert_eq!(vcpu.cpu.mxcsr, saved.mxcsr);
        assert_eq!(vcpu.cpu.fpr, saved.fpr);
        assert_eq!(vcpu.cpu.xmm, saved.xmm);
        assert_eq!(vcpu.cpu.ymm_hi, saved.ymm_hi);
    }

    #[test]
    fn faulting_x87_access_publishes_unchanged_metadata_in_both_backends() {
        for jit in [false, true] {
            let backend: Box<dyn x86jit_core::Backend> = if jit {
                Box::new(x86jit_cranelift::JitBackend::new())
            } else {
                Box::new(InterpreterBackend)
            };
            let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
            vm.map(CODE, 0x1000, Prot::RWX, RegionKind::Ram).unwrap();
            // fld dword [rax]; hlt, with data outside the flat backing.
            vm.write_bytes(CODE, &[0xd9, 0x00, 0xf4]).unwrap();
            let mut vcpu = vm.new_vcpu();
            vcpu.set_reg(Reg::Rip, CODE);
            vcpu.set_reg(Reg::Rax, 0x8000);
            vcpu.cpu.fpu_fop = 0x321;
            vcpu.cpu.fpu_fip = 0x1234_5678_9abc_def0;
            vcpu.cpu.fpu_fdp = 0xfedc_ba98_7654_3210;
            vcpu.cpu.fpu_fcs = 0x33;
            vcpu.cpu.fpu_fds = 0x2b;
            let mut mock = Mock::default();
            run(&vm, &mut vcpu, 0, &mut mock);
            assert!(mock
                .events
                .contains(&Event::Trap(XI_TRAP_PGFLT, XI_ACC_READ, 0x8000)));
            let ctx = mock.published.last().expect("fault publication");
            assert_eq!(ctx.xc_fx[6..8], 0x321u16.to_le_bytes());
            assert_eq!(ctx.xc_fx[8..16], 0x1234_5678_9abc_def0u64.to_le_bytes());
            assert_eq!(ctx.xc_fx[16..24], 0xfedc_ba98_7654_3210u64.to_le_bytes());
            assert_eq!((vcpu.cpu.fpu_fcs, vcpu.cpu.fpu_fds), (0x33, 0x2b));
        }
    }

    #[test]
    fn other_exception_vectors_follow_vector_rule() {
        let (vm, _) = setup(&[0x90]);
        for vector in [0, 6, 12, 13, 16] {
            assert_eq!(
                trap(&vm, &Exit::exception(CODE, vector), CODE),
                Some((XI_TRAP_EXC, vector as u32, CODE, CODE))
            );
        }
        for vector in [1, 3, 4, 0x41] {
            let native_rip = if matches!(vector, 3 | 4) {
                CODE
            } else {
                CODE - 2
            };
            assert_eq!(
                trap(
                    &vm,
                    &Exit::exception(CODE, vector).with_fault_metadata(
                        x86jit_core::FaultMetadata::exception(
                            CODE,
                            native_rip,
                            vector,
                            x86jit_core::FaultCause::Unknown
                        )
                    ),
                    CODE
                ),
                Some((XI_TRAP_INTN, vector as u32, native_rip, native_rip))
            );
        }
        assert_eq!(
            trap(&vm, &Exit::port_io(0x80, 1, PortDir::Out, 0), CODE),
            None
        );
    }

    #[test]
    fn rejected_int_uses_exact_instruction_start_in_both_backends() {
        for jit in [false, true] {
            for bytes in [
                &[0xcd, 0x41][..],
                &[0x66, 0xcd, 0x41],
                &[0x2e, 0x66, 0xcd, 0x44],
                &[0x48, 0xcd, 0x01],
                &[0xcd, 0x00],
                &[0xcd, 0x06],
                &[0x66, 0xcd, 0x06],
                &[0xcd, 0x0c],
                &[0xcd, 0x0d],
                &[0xcd, 0x10],
            ] {
                let backend: Box<dyn x86jit_core::Backend> = if jit {
                    Box::new(x86jit_cranelift::JitBackend::new())
                } else {
                    Box::new(InterpreterBackend)
                };
                let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
                vm.map(CODE, 0x1000, Prot::RWX, RegionKind::Ram).unwrap();
                vm.write_bytes(CODE, bytes).unwrap();
                let mut vcpu = vm.new_vcpu();
                vcpu.set_reg(Reg::Rip, CODE);
                let mut mock = Mock::default();
                let stop = run(&vm, &mut vcpu, 0, &mut mock);
                assert_eq!(stop.rip, CODE, "jit={jit}, bytes={bytes:?}");
                assert!(mock.events.contains(&Event::Trap(
                    XI_TRAP_INTN,
                    u32::from(*bytes.last().unwrap()),
                    CODE
                )));
                let image = mock.published.last().unwrap();
                assert_eq!(image.xc_state_kind, XI_STATE_TRAP);
                assert_eq!(image.xc_rip, CODE);
                assert_eq!(image.xc_fault_addr, 0);
                assert_eq!(image.xc_trapno, 9);
                assert_eq!(image.xc_err, (u64::from(*bytes.last().unwrap()) << 3) | 2);
            }
        }
        let (vm, _) = setup(&[0x90]);
        assert_eq!(trap(&vm, &Exit::exception(CODE + 3, 0x41), CODE + 3), None);
    }

    #[test]
    fn successful_int3_int4_keep_saved_rip_in_both_backends() {
        for jit in [false, true] {
            for vector in [3, 4] {
                let backend: Box<dyn x86jit_core::Backend> = if jit {
                    Box::new(x86jit_cranelift::JitBackend::new())
                } else {
                    Box::new(InterpreterBackend)
                };
                let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
                vm.map(CODE, 0x1000, Prot::RWX, RegionKind::Ram).unwrap();
                vm.write_bytes(CODE, &[0xcd, vector]).unwrap();
                let mut vcpu = vm.new_vcpu();
                vcpu.set_reg(Reg::Rip, CODE);
                let mut mock = Mock::default();
                let stop = run(&vm, &mut vcpu, 0, &mut mock);
                assert_eq!(stop.rip, CODE + 2, "jit={jit}, vector={vector}");
                assert!(mock.events.contains(&Event::Trap(
                    XI_TRAP_INTN,
                    u32::from(vector),
                    CODE + 2
                )));
            }
        }
    }

    #[test]
    fn arm_abort_projection_requires_valid_class_and_preserves_raw_evidence() {
        use x86jit_core::RawHostFault;
        let mut raw = RawHostFault::new(HostFaultPlatform::FreeBsdAarch64);
        raw.fault_address = Some(0x2345);
        for (dfsc, present) in [(4, 0), (7, 0), (12, 1), (15, 1)] {
            raw.esr = Some((0x24 << 26) | (1 << 6) | dfsc);
            let original = raw;
            assert_eq!(
                project_arm64_page_error(
                    &raw,
                    FaultOrigin::HostAccess,
                    Some(FaultAccess::Read),
                    false
                ),
                Some(4 | present)
            );
            assert_eq!(
                project_arm64_page_error(
                    &raw,
                    FaultOrigin::HostAccess,
                    Some(FaultAccess::Write),
                    false
                ),
                Some(6 | present)
            );
            assert_eq!(
                project_arm64_page_error(&raw, FaultOrigin::HostAccess, None, true),
                Some(22 | present)
            );
            assert_eq!(raw, original);
        }
        for esr in [
            0,
            (0x25 << 26) | 15,
            (0x24 << 26) | 0x21,
            (0x24 << 26) | 0x10,
            (0x24 << 26) | (1 << 10) | 15,
        ] {
            raw.esr = Some(esr);
            assert_eq!(
                project_arm64_page_error(
                    &raw,
                    FaultOrigin::HostAccess,
                    Some(FaultAccess::Read),
                    false
                ),
                None
            );
        }
        raw.esr = Some((0x20 << 26) | 15);
        assert_eq!(
            project_arm64_page_error(&raw, FaultOrigin::HostAccess, None, true),
            Some(21)
        );
        raw.fault_address = None;
        assert_eq!(
            project_arm64_page_error(&raw, FaultOrigin::HostAccess, None, true),
            None
        );
    }

    #[test]
    fn page_error_requires_raw_freebsd_page_fault_and_projects_only_named_bits() {
        struct Policy;
        impl Forwarder for Policy {
            fn native_exit(&mut self, _: u64) -> ! {
                unreachable!()
            }
            fn forward(&mut self, _: u64, _: [u64; 6], _: *mut XiCtx) -> (u64, u64, bool) {
                unreachable!()
            }
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                unreachable!()
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {
                unreachable!()
            }
        }
        use x86jit_core::{FaultMetadata, RawHostFault};
        let (vm, _) = setup(&[0x90]);
        let exit = Exit::unmapped_memory(0x8000, AccessKind::Read);
        let mut policy = Policy;
        assert_eq!(policy.page_error(&vm, &exit, false), Ok(None));
        let make = |raw| {
            exit.clone()
                .with_fault_metadata(FaultMetadata::unknown(CODE).with_raw_host_fault(raw))
        };
        let mut raw = RawHostFault::new(HostFaultPlatform::FreeBsdX86_64);
        raw.trap_number = Some(12);
        assert_eq!(policy.page_error(&vm, &make(raw), false), Ok(None));
        for bits in 0..4 {
            raw.error_code = Some(bits | 0xffff_ffff_ffff_fff0);
            for fetch in [false, true] {
                assert_eq!(
                    policy.page_error(&vm, &make(raw), fetch),
                    Ok(Some(bits | 4 | if fetch { 16 } else { 0 }))
                );
            }
        }
        raw.error_code = Some(0); // Zero is available, not an absent record.
        assert_eq!(policy.page_error(&vm, &make(raw), false), Ok(Some(4)));
        raw.trap_number = Some(9);
        assert_eq!(policy.page_error(&vm, &make(raw), false), Ok(None));
        raw.trap_number = Some(12);
        raw.platform = HostFaultPlatform::LinuxX86_64;
        assert_eq!(policy.page_error(&vm, &make(raw), false), Ok(None));
    }

    #[test]
    fn context_alignment_band_bounds_and_config_pin() {
        let ctx = Box::new(new_context());
        assert_eq!(
            core::ptr::from_ref(ctx.as_ref()) as usize % XI_CTX_ALIGN as usize,
            0
        );
        assert_eq!(ctx.xc_size as usize, core::mem::size_of::<XiCtx>());
        let start = XiStart {
            xs_band_lo: 0x1000,
            xs_band_hi: 0x2000,
            ..XiStart::default()
        };
        assert!(in_band(&start, 0x1000, 0x1000));
        assert!(!in_band(&start, 0xfff, 1));
        assert!(!in_band(&start, 0x2000, 1));
        assert!(!in_band(&start, u64::MAX, 2));
        // The pin file is the single source; the report carries its first 64 bits.
        let pin = include_str!("../../X86JIT_COMMIT").trim();
        assert_eq!(
            x86jit_commit(),
            u64::from_str_radix(&pin[..16], 16).unwrap()
        );
    }

    #[test]
    fn complete_context_precedes_host_retval_and_417_immediate_delivery() {
        crate::m3_witness::enable(XI_START_M3_WITNESS);
        crate::m3_witness::take_reports();
        struct Return417 {
            remaining: u64,
            seen: Vec<XiCtx>,
            gates: Vec<XiCtx>,
        }
        impl Forwarder for Return417 {
            fn checkpoint(&mut self, ctx: *mut XiCtx) -> Result<(), u64> {
                self.gates.push(unsafe { read_volatile(ctx) });
                Ok(())
            }
            fn native_exit(&mut self, _: u64) -> ! {
                panic!("exit")
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                panic!("trap")
            }
            fn forward(&mut self, number: u64, _: [u64; 6], ctx: *mut XiCtx) -> (u64, u64, bool) {
                assert_eq!(number as u32, 417);
                unsafe {
                    (*ctx).xc_rip = CODE + 16;
                    (*ctx).xc_gpr[0] = 0x1234;
                    (*ctx).xc_gpr[1] = 0x2222;
                    (*ctx).xc_gpr[11] = 0x3333;
                    (*ctx).xc_fsbase = 0x4321;
                    (*ctx).xc_gsbase = 0x5432;
                    (*ctx).xc_rflags = 0x247;
                    (*ctx).xc_state_kind = XI_STATE_ASYNC;
                    (*ctx).xc_ret = XI_RET_CONTEXT;
                    (*ctx).xc_ymmh[0] = 0xa5;
                    (*ctx).xc_fault_addr = 0x6789;
                    (*ctx).xc_err = 0x24;
                    (*ctx).xc_trapno = 12;
                    (*ctx).xc_mc_flags = 1;
                }
                unsafe {
                    (*ctx).xc_aux[1] = XI_SIGRETURN_COMMITTED;
                }
                self.remaining = 2; // signals unblocked/admitted while forwarding 417
                (0xdead, 0xbeef, false) // successful 417; host values never fix up guest state
            }
            fn sig_deliver(&mut self, _: u64, ctx: *mut XiCtx) -> Result<(), u64> {
                if self.remaining != 0 {
                    unsafe {
                        self.seen.push(*ctx);
                        (*ctx).xc_rip = CODE + 32;
                        (*ctx).xc_event_seq = 3 - self.remaining;
                        (*ctx).xc_ret = XI_RET_CONTEXT;
                        (*ctx).xc_fault_addr = 0x9876;
                        (*ctx).xc_err = 0x42;
                        (*ctx).xc_trapno = 27;
                        (*ctx).xc_mc_flags = 2;
                    }
                    self.remaining -= 1;
                }
                Ok(())
            }
        }
        let (vm, mut vcpu) = setup(&[0x0f, 0x05]);
        vm.write_bytes(CODE + 32, &[0xfa]).unwrap(); // explicit terminal fixture
        vcpu.set_reg(Reg::Rax, 417);
        vcpu.cpu.fpu_fcs = 0x37;
        vcpu.cpu.fpu_fds = 0x2f;
        let mut model = Return417 {
            remaining: 0,
            seen: vec![],
            gates: vec![],
        };
        let mut ctx = new_context();
        let stop = unsafe {
            dispatch(
                &vm,
                &mut vcpu,
                &raw mut ctx,
                XI_START_M3_WITNESS,
                &mut model,
            )
        };
        let reports = crate::m3_witness::take_reports();
        let transitions: Vec<_> = reports
            .into_iter()
            .filter(|row| matches!(row.0, XI_REPORT_M3_DELIVER | XI_REPORT_M3_RESUME))
            .collect();
        let pointer = &ctx as *const XiCtx as u64;
        let size = core::mem::size_of::<XiCtx>() as u64;
        assert_eq!(
            transitions,
            vec![
                (XI_REPORT_M3_RESUME, pointer, size, 0),
                (XI_REPORT_M3_DELIVER, pointer, size, 1),
                (XI_REPORT_M3_DELIVER, pointer, size, 2),
            ]
        );
        crate::m3_witness::enable(0);
        assert_eq!(stop.kind, XI_EXIT_UNKNOWN_INSN);
        assert_eq!((vcpu.cpu.fpu_fcs, vcpu.cpu.fpu_fds), (0, 0));
        assert_eq!(model.gates.len(), 7);
        assert_eq!(
            (model.gates[2].xc_rip, model.gates[2].xc_gpr[0]),
            (CODE + 16, 0x1234)
        );
        assert_eq!(model.gates[2].xc_aux, [0, XI_SIGRETURN_COMMITTED]);
        assert_eq!(model.gates[3].xc_aux, [0; 2]); // committed marker consumed
        assert_eq!(context_metadata(&model.gates[2]), (0x6789, 0x24, 12, 1));
        for (gate, seq) in model.gates[4..].iter().zip([1, 2, 2]) {
            assert_eq!((gate.xc_rip, gate.xc_event_seq), (CODE + 32, seq));
            assert_eq!(context_metadata(gate), (0x9876, 0x42, 27, 2));
        }
        let seen = model.seen[0];
        assert_eq!(seen.xc_rip, CODE + 16);
        assert_eq!(
            (seen.xc_gpr[0], seen.xc_gpr[1], seen.xc_gpr[11]),
            (0x1234, 0x2222, 0x3333)
        );
        assert_eq!(
            (seen.xc_fsbase, seen.xc_gsbase, seen.xc_rflags),
            (0x4321, 0x5432, 0x247)
        );
        assert_eq!(seen.xc_ymmh[0], 0xa5);
        assert_eq!(vcpu.cpu.ymm_hi[0] & 0xff, 0xa5);
        assert_eq!(model.seen.len(), 2);
        assert_eq!(context_metadata(&seen), (0x6789, 0x24, 12, 1));
        // The second signal saves the first handler's complete imported image.
        assert_eq!(context_metadata(&model.seen[1]), (0x9876, 0x42, 27, 2));
        assert_eq!(model.seen[1].xc_rip, CODE + 32);
        assert_eq!(model.seen[1].xc_event_seq, 1);
        assert_eq!(ctx.xc_event_seq, 2);
    }

    fn context_metadata(ctx: &XiCtx) -> (u64, u64, u32, u32) {
        (
            ctx.xc_fault_addr,
            ctx.xc_err,
            ctx.xc_trapno,
            ctx.xc_mc_flags,
        )
    }

    #[test]
    fn admitted_events_build_on_each_predecessor_in_sequence() {
        struct Batch {
            next: u64,
            seen: Vec<XiCtx>,
        }
        impl Forwarder for Batch {
            fn native_exit(&mut self, _: u64) -> ! {
                panic!("exit")
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
            fn forward(&mut self, _: u64, _: [u64; 6], _: *mut XiCtx) -> (u64, u64, bool) {
                panic!("call")
            }
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                panic!("trap")
            }
            fn sig_deliver(&mut self, _: u64, ctx: *mut XiCtx) -> Result<(), u64> {
                if self.next <= 2 {
                    unsafe {
                        self.seen.push(*ctx);
                        (*ctx).xc_rip = CODE + 16 * self.next;
                        (*ctx).xc_event_seq = self.next;
                        (*ctx).xc_ret = XI_RET_CONTEXT;
                        (*ctx).xc_fault_addr = 0xabcdef;
                        (*ctx).xc_err = 0x15;
                        (*ctx).xc_trapno = 12;
                        (*ctx).xc_mc_flags = 1;
                    }
                    self.next += 1;
                }
                Ok(())
            }
        }
        let (vm, mut vcpu) = setup(&[0xfa]);
        vm.write_bytes(CODE + 32, &[0xfa]).unwrap();
        let mut batch = Batch {
            next: 1,
            seen: vec![],
        };
        let mut ctx = new_context();
        assert_eq!(
            unsafe { dispatch(&vm, &mut vcpu, &raw mut ctx, 0, &mut batch) }.kind,
            XI_EXIT_UNKNOWN_INSN
        );
        assert_eq!(batch.seen.len(), 2);
        assert_eq!(
            (batch.seen[0].xc_rip, batch.seen[0].xc_event_seq),
            (CODE, 0)
        );
        assert_eq!(context_metadata(&batch.seen[0]), (0, 0, 0, 1));
        assert_eq!(
            (batch.seen[1].xc_rip, batch.seen[1].xc_event_seq),
            (CODE + 16, 1)
        );
        assert_eq!(context_metadata(&batch.seen[1]), (0xabcdef, 0x15, 12, 1));
        assert_eq!(vcpu.reg(Reg::Rip), CODE + 32);
    }

    #[test]
    fn surviving_raise_trap_drains_and_executes_handler_entry() {
        struct Catch {
            queued: bool,
            raised: bool,
        }
        impl Forwarder for Catch {
            fn native_exit(&mut self, _: u64) -> ! {
                panic!("exit")
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
            fn forward(&mut self, _: u64, _: [u64; 6], _: *mut XiCtx) -> (u64, u64, bool) {
                panic!("call")
            }
            fn raise_trap(
                &mut self,
                form: u32,
                detail: u32,
                _: u64,
                ctx: *mut XiCtx,
            ) -> Result<(), u64> {
                assert!(!self.raised);
                assert_eq!((form, detail), (XI_TRAP_EXC, 6));
                assert_eq!(unsafe { (*ctx).xc_state_kind }, XI_STATE_TRAP);
                self.queued = true;
                self.raised = true;
                Ok(())
            }
            fn sig_deliver(&mut self, _: u64, ctx: *mut XiCtx) -> Result<(), u64> {
                if self.queued {
                    self.queued = false;
                    unsafe {
                        assert_eq!((*ctx).xc_rip, CODE);
                        (*ctx).xc_rip = CODE + 16;
                        (*ctx).xc_event_seq = 1;
                        (*ctx).xc_ret = XI_RET_CONTEXT;
                    }
                }
                Ok(())
            }
        }
        let (vm, mut vcpu) = setup(&[0x0f, 0x0b]);
        vm.write_bytes(CODE + 16, &[0xb8, 0x34, 0x12, 0, 0, 0xfa])
            .unwrap();
        let mut ctx = new_context();
        vcpu.cpu.fpu_fcs = 0x37;
        vcpu.cpu.fpu_fds = 0x2f;
        let mut catcher = Catch {
            queued: false,
            raised: false,
        };
        assert_eq!(
            unsafe { dispatch(&vm, &mut vcpu, &raw mut ctx, 0, &mut catcher) }.kind,
            XI_EXIT_UNKNOWN_INSN
        );
        assert_eq!((vcpu.cpu.fpu_fcs, vcpu.cpu.fpu_fds), (0, 0));
        assert!(catcher.raised);
        assert_eq!(vcpu.reg(Reg::Rax), 0x1234);
    }

    #[test]
    fn authored_fldenv_zeroes_pointers_without_losing_live_x87_stack() {
        for jit in [false, true] {
            let backend: Box<dyn x86jit_core::Backend> = if jit {
                Box::new(x86jit_cranelift::JitBackend::new())
            } else {
                Box::new(InterpreterBackend)
            };
            let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
            vm.map(CODE, 0x2000, Prot::RWX, RegionKind::Ram).unwrap();
            // Same instruction sequence as the exact/edit fixtures. Author
            // pointers through architectural FLDENV rather than masking them
            // from FXSAVE comparisons. Keep both live ST values and tags.
            let mut code = vec![0xdb, 0xe3, 0xd9, 0xe8, 0xd9, 0xeb, 0x48, 0xb8];
            code.extend_from_slice(&(CODE + 0x1000).to_le_bytes());
            code.extend_from_slice(&[
                0xd9, 0x30, // fnstenv [rax]
                0x48, 0xc7, 0x40, 12, 0, 0, 0, 0, 0x48, 0xc7, 0x40, 20, 0, 0, 0, 0, 0xd9, 0x20,
                0xf4, // fldenv [rax]; hlt
            ]);
            vm.write_bytes(CODE, &code).unwrap();
            let mut vcpu = vm.new_vcpu();
            vcpu.set_reg(Reg::Rip, CODE);
            assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
            assert_eq!(
                (vcpu.cpu.fpu_fip, vcpu.cpu.fpu_fdp, vcpu.cpu.fpu_fop),
                (0, 0, 0)
            );
            assert_eq!((vcpu.cpu.fpu_cw, vcpu.cpu.fpu_top), (0x37f, 6));
            assert_eq!(vcpu.cpu.fpu_empty & 0xc0, 0);
            assert_ne!(vcpu.cpu.fpr[6], [0; 10]);
            assert_ne!(vcpu.cpu.fpr[7], [0; 10]);
        }
    }

    #[test]
    fn fldenv_syscall_fnstenv_preserves_selectors_in_both_backends() {
        for jit in [false, true] {
            let backend: Box<dyn x86jit_core::Backend> = if jit {
                Box::new(x86jit_cranelift::JitBackend::new())
            } else {
                Box::new(InterpreterBackend)
            };
            let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
            vm.map(CODE, 0x1000, Prot::RWX, RegionKind::Ram).unwrap();
            let input = CODE + 0x400;
            let output = CODE + 0x500;
            // Authored fldenv [rax]; mov eax,20; syscall; mov rax,output;
            // fnstenv [rax]; hlt. No intervening x87 arithmetic changes metadata.
            let mut code = vec![0xd9, 0x20, 0xb8, 20, 0, 0, 0, 0x0f, 0x05, 0x48, 0xb8];
            code.extend_from_slice(&output.to_le_bytes());
            code.extend_from_slice(&[0xd9, 0x30, 0xf4]);
            vm.write_bytes(CODE, &code).unwrap();
            let mut env = [0u8; 28];
            env[0..2].copy_from_slice(&0x37fu16.to_le_bytes());
            env[8..10].copy_from_slice(&0xffffu16.to_le_bytes());
            env[12..16].copy_from_slice(&0x12345678u32.to_le_bytes());
            env[16..18].copy_from_slice(&0x37u16.to_le_bytes());
            env[20..24].copy_from_slice(&0x23456789u32.to_le_bytes());
            env[24..26].copy_from_slice(&0x2fu16.to_le_bytes());
            vm.write_bytes(input, &env).unwrap();
            let mut vcpu = vm.new_vcpu();
            vcpu.set_reg(Reg::Rip, CODE);
            vcpu.set_reg(Reg::Rax, input);
            let mut mock = Mock::default();
            run(&vm, &mut vcpu, 0, &mut mock);
            assert!(matches!(
                mock.events[0],
                Event::Call(0x5849_0001_0000_0014, _)
            ));
            let mut saved = [0u8; 28];
            vm.read_bytes(output, &mut saved).unwrap();
            assert_eq!(&saved[12..18], &env[12..18], "FIP/FCS, jit={jit}");
            assert_eq!(&saved[20..26], &env[20..26], "FDP/FDS, jit={jit}");
        }
    }

    #[test]
    fn import_restores_guest_fp_and_rejects_invalid_images_transactionally() {
        let (_, mut vcpu) = setup(&[0xfa]);
        vcpu.cpu.fpu_top = 5;
        vcpu.cpu.fpu_empty = 0x5a;
        vcpu.cpu.fpu_sw = 0x21;
        vcpu.cpu.fpu_cw = 0xb7f;
        vcpu.cpu.fpu_fop = 0x6cd;
        vcpu.cpu.fpu_fip = 0x1234_5678_9abc_def0;
        vcpu.cpu.fpu_fdp = 0xfedc_ba98_7654_3210;
        vcpu.cpu.mxcsr = 0x5fbf;
        for i in 0..8 {
            vcpu.cpu.fpr[i] = [0xa0 + i as u8; 10];
        }
        for i in 0..16 {
            vcpu.cpu.xmm[i] = 0x100 + i as u128;
            vcpu.cpu.ymm_hi[i] = 0x200 + i as u128;
        }
        vcpu.cpu.rflags_system = 1 << 18;
        let mut ctx = new_context();
        unsafe {
            publish(&raw mut ctx, &mut vcpu, 0, CODE, false);
        }
        let expected = vcpu.cpu.clone();
        vcpu.cpu = CpuState::default();
        vcpu.cpu.fpu_fcs = 0x33;
        vcpu.cpu.fpu_fds = 0x2b;
        unsafe {
            publication::import(&raw mut ctx, &mut vcpu, ImportReason::SyscallReturn).unwrap();
        }
        assert_eq!(vcpu.cpu.fpr, expected.fpr);
        assert_eq!(vcpu.cpu.fpu_top, expected.fpu_top);
        assert_eq!(vcpu.cpu.fpu_empty, expected.fpu_empty);
        assert_eq!(vcpu.cpu.fpu_sw, expected.fpu_sw);
        assert_eq!(vcpu.cpu.fpu_cw, expected.fpu_cw);
        assert_eq!(vcpu.cpu.fpu_fop, expected.fpu_fop);
        assert_eq!(vcpu.cpu.fpu_fip, expected.fpu_fip);
        assert_eq!(vcpu.cpu.fpu_fdp, expected.fpu_fdp);
        // Full offsets come from XI; selectors absent from XI stay local.
        assert_eq!((vcpu.cpu.fpu_fcs, vcpu.cpu.fpu_fds), (0x33, 0x2b));
        assert_eq!(vcpu.cpu.mxcsr, expected.mxcsr);
        assert_eq!(vcpu.cpu.xmm, expected.xmm);
        assert_eq!(vcpu.cpu.ymm_hi, expected.ymm_hi);
        assert_eq!(vcpu.cpu.rflags_system, expected.rflags_system);
        let valid = ctx;
        for mutation in 0..4 {
            ctx = valid;
            ctx.xc_fx[6..8].copy_from_slice(&0x123u16.to_le_bytes());
            ctx.xc_fx[8..16].copy_from_slice(&0x1234u64.to_le_bytes());
            ctx.xc_fx[16..24].copy_from_slice(&0x5678u64.to_le_bytes());
            match mutation {
                0 => ctx.xc_flags = 0,
                1 => ctx.xc_xstate_bv = 8,
                2 => ctx.xc_fx[27] = 0xff, // MXCSR reserved bits
                _ => ctx.xc_reserved = 1,
            }
            assert!(unsafe {
                publication::import(&raw mut ctx, &mut vcpu, ImportReason::SyscallReturn)
            }
            .is_err());
            assert_eq!(vcpu.cpu.gpr, expected.gpr);
            assert_eq!(vcpu.cpu.fpr, expected.fpr);
            assert_eq!(vcpu.cpu.xmm, expected.xmm);
            assert_eq!(vcpu.cpu.ymm_hi, expected.ymm_hi);
            assert_eq!(vcpu.cpu.fpu_fop, expected.fpu_fop);
            assert_eq!(vcpu.cpu.fpu_fip, expected.fpu_fip);
            assert_eq!(vcpu.cpu.fpu_fdp, expected.fpu_fdp);
        }
    }

    #[test]
    fn amd_pointer_export_is_exact_and_fnstenv_is_unconditional_in_both_tiers() {
        for jit in [false, true] {
            let backend: Box<dyn x86jit_core::Backend> = if jit {
                Box::new(x86jit_cranelift::JitBackend::new())
            } else {
                Box::new(InterpreterBackend)
            };
            let mut vm = Vm::with_backend(VmConfig::flat(0x5000), backend);
            vm.map(CODE, 0x3000, Prot::RWX, RegionKind::Ram).unwrap();
            let reference = crate::cpu::ReferenceCpu::embedded().unwrap();
            vm.set_cpuid_table(Some(reference.table));
            vm.set_x87_pointer_model(x86jit_core::X87PointerModel::Amd);
            // FNSTENV [RDI]; FXSAVE64 [RSI]; CLI. Both are nonwaiting saves.
            vm.write_bytes(CODE, &[0xd9, 0x37, 0x48, 0x0f, 0xae, 0x06, 0xfa])
                .unwrap();
            for sw in [0, 1, 0x80] {
                // sticky IE alone does not enable pointer export
                let mut cpu = vm.new_vcpu();
                cpu.set_reg(Reg::Rip, CODE);
                cpu.set_reg(Reg::Rdi, 0x2000);
                cpu.set_reg(Reg::Rsi, 0x3000);
                cpu.cpu.fpu_sw = sw;
                cpu.cpu.fpu_fip = 0x123456789abcdef0;
                cpu.cpu.fpu_fdp = 0xfedcba9876543210;
                cpu.cpu.fpu_fop = 0x321;
                let mut image = new_context();
                unsafe { publish(&mut image, &mut cpu, 0, CODE, false) };
                let mut expected = [0u8; 18];
                if sw & 0x80 != 0 {
                    expected[..2].copy_from_slice(&0x321u16.to_le_bytes());
                    expected[2..10].copy_from_slice(&cpu.cpu.fpu_fip.to_le_bytes());
                    expected[10..].copy_from_slice(&cpu.cpu.fpu_fdp.to_le_bytes());
                }
                assert_eq!(image.xc_fx[6..24], expected);
                unsafe {
                    publication::import(&mut image, &mut cpu, ImportReason::SyscallReturn).unwrap();
                }
                assert!(matches!(
                    cpu.run(&vm, None),
                    Exit::UnknownInstruction { .. }
                ));
                let mut fx = [0; 512];
                vm.read_bytes(0x3000, &mut fx).unwrap();
                assert_eq!(fx[6..24], expected);
                let mut env = [0; 28];
                vm.read_bytes(0x2000, &mut env).unwrap();
                assert_eq!(env[12..16], 0x9abcdef0u32.to_le_bytes());
                assert_eq!(env[18..20], 0x321u16.to_le_bytes());
                assert_eq!(env[20..24], 0x76543210u32.to_le_bytes());
            }
        }
    }

    #[test]
    fn committed_417_uses_edited_rip_and_state_at_a_warm_target_in_both_backends() {
        struct Return417(XiCtx, usize);
        impl Forwarder for Return417 {
            fn service_pending(&self) -> bool {
                false
            }
            fn checkpoint(&mut self, ctx: *mut XiCtx) -> Result<(), u64> {
                assert_eq!(unsafe { (*ctx).xc_aux[1] }, XI_SIGRETURN_COMMITTED);
                self.1 += 1;
                Ok(())
            }
            fn native_exit(&mut self, _: u64) -> ! {
                unreachable!()
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                unreachable!()
            }
            fn forward(&mut self, n: u64, _: [u64; 6], ctx: *mut XiCtx) -> (u64, u64, bool) {
                assert_eq!(n as u32, 417);
                unsafe {
                    *ctx = self.0;
                    (*ctx).xc_ret = XI_RET_CONTEXT;
                    (*ctx).xc_aux[1] = XI_SIGRETURN_COMMITTED;
                }
                (0xdead, 0xbeef, false)
            }
        }
        for jit in [false, true] {
            let backend: Box<dyn x86jit_core::Backend> = if jit {
                Box::new(x86jit_cranelift::JitBackend::new())
            } else {
                Box::new(InterpreterBackend)
            };
            let mut vm = Vm::with_backend(VmConfig::flat(0x5000), backend);
            vm.map(CODE, 0x3000, Prot::RWX, RegionKind::Ram).unwrap();
            vm.set_x87_pointer_model(x86jit_core::X87PointerModel::Amd);
            vm.write_bytes(CODE, &[0x0f, 0x05, 0x0f, 0x0b]).unwrap();
            // PUSHF; POP RBX; MOVDQU [RDI],XMM15; CLI (terminal unsupported op).
            vm.write_bytes(0x2000, &[0x9c, 0x5b, 0xf3, 0x44, 0x0f, 0x7f, 0x3f, 0xfa])
                .unwrap();
            let mut cpu = vm.new_vcpu();
            cpu.set_reg(Reg::Rip, 0x2000);
            cpu.set_reg(Reg::Rsp, 0x3ff0);
            cpu.set_reg(Reg::Rdi, 0x3000);
            assert!(matches!(
                cpu.run(&vm, None),
                Exit::UnknownInstruction { .. }
            ));
            cpu.set_reg(Reg::Rip, 0x2000);
            cpu.set_reg(Reg::Rax, 0x1234);
            cpu.cpu.flags.set_flags16(0x647); // edited CF and DF are both set
            cpu.cpu.xmm[15] = 0x0123456789abcdef13579bdf2468ace0;
            cpu.cpu.ymm_hi[15] = 0x55aa33cc77ee11ddfedcba9876543210;
            cpu.cpu.fpu_sw = 0x80;
            cpu.cpu.fpu_fop = 0x321;
            cpu.cpu.fpu_fip = 0x2345;
            cpu.cpu.fpu_fdp = 0x3456;
            let mut restored = new_context();
            unsafe { publish(&mut restored, &mut cpu, 0, 0x2000, false) };
            let expected = cpu.cpu.clone();
            cpu.set_reg(Reg::Rip, CODE);
            cpu.set_reg(Reg::Rax, 417);
            cpu.cpu.xmm[15] = 0;
            cpu.cpu.ymm_hi[15] = 0;
            cpu.cpu.flags.set_flags16(2);
            let mut ctx = new_context();
            let mut f = Return417(restored, 0);
            let stop = unsafe { dispatch(&vm, &mut cpu, &raw mut ctx, 0, &mut f) };
            assert_eq!(f.1, 1); // retained gate despite idle service word
            assert_eq!((stop.kind, stop.rip), (XI_EXIT_UNKNOWN_INSN, 0x2007));
            assert_eq!(cpu.reg(Reg::Rax), 0x1234);
            assert_eq!(cpu.reg(Reg::Rbx), expected.rflags() | 0x200);
            assert_eq!(cpu.cpu.flags, expected.flags);
            assert_eq!(cpu.cpu.ymm_hi[15], expected.ymm_hi[15]);
            let mut out = [0; 16];
            vm.read_bytes(0x3000, &mut out).unwrap();
            assert_eq!(out, expected.xmm[15].to_le_bytes());
            assert_eq!(
                (cpu.cpu.fpu_fip, cpu.cpu.fpu_fdp, cpu.cpu.fpu_fop),
                (expected.fpu_fip, expected.fpu_fdp, expected.fpu_fop)
            );
            assert_eq!(cpu.cpu.x87_pointer_model, x86jit_core::X87PointerModel::Amd);
        }
    }

    #[test]
    fn successful_417_fp_none_resets_selectors_but_failed_417_preserves_them() {
        struct Return417 {
            failed: bool,
            gates: Vec<XiCtx>,
        }
        impl Forwarder for Return417 {
            fn checkpoint(&mut self, ctx: *mut XiCtx) -> Result<(), u64> {
                self.gates.push(unsafe { read_volatile(ctx) });
                Ok(())
            }
            fn native_exit(&mut self, _: u64) -> ! {
                unreachable!()
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                unreachable!()
            }
            fn forward(&mut self, number: u64, _: [u64; 6], ctx: *mut XiCtx) -> (u64, u64, bool) {
                assert_eq!(number as u32, 417);
                let result = (if self.failed { 22 } else { 0 }, 0, self.failed);
                unsafe {
                    complete(ctx, result);
                    if !self.failed {
                        (*ctx).xc_aux[1] = XI_SIGRETURN_COMMITTED;
                        // K's FPOWNED_NONE output: architectural initial FP,
                        // rather than Orbis handler-entry MXCSR0x9fc0.
                        (*ctx).xc_fx.fill(0);
                        (&mut (*ctx).xc_fx)[0..2].copy_from_slice(&0x37fu16.to_le_bytes());
                        (&mut (*ctx).xc_fx)[24..28].copy_from_slice(&0x1f80u32.to_le_bytes());
                        (*ctx).xc_ymmh.fill(0);
                        (*ctx).xc_xstate_bv = 0;
                    }
                }
                (0, 0, false) // K completes guest errors in XiCtx, host transport succeeds.
            }
        }
        for failed in [false, true] {
            let (vm, mut vcpu) = setup(&[0x0f, 0x05, 0xfa]);
            vcpu.set_reg(Reg::Rax, 417);
            vcpu.cpu.fpu_fcs = 0x37;
            vcpu.cpu.fpu_fds = 0x2f;
            let mut ctx = new_context();
            let mut model = Return417 {
                failed,
                gates: vec![],
            };
            assert_eq!(
                unsafe { dispatch(&vm, &mut vcpu, &raw mut ctx, 0, &mut model) }.kind,
                XI_EXIT_UNKNOWN_INSN
            );
            assert_eq!(model.gates.len(), 5);
            assert_eq!(model.gates[2].xc_rip, CODE + 2);
            assert_eq!(model.gates[2].xc_gpr[0], if failed { 22 } else { 0 });
            assert_eq!(
                model.gates[2].xc_aux,
                [0, if failed { 0 } else { XI_SIGRETURN_COMMITTED }]
            );
            assert_eq!(model.gates[3].xc_aux, [0; 2]);
            assert_eq!(
                (vcpu.cpu.fpu_fcs, vcpu.cpu.fpu_fds),
                if failed { (0x37, 0x2f) } else { (0, 0) }
            );
            if !failed {
                assert_eq!((vcpu.cpu.fpu_cw, vcpu.cpu.mxcsr), (0x37f, 0x1f80));
            }
        }
    }

    #[test]
    fn handler_and_417_fp_reset_do_not_keep_local_selectors() {
        let (_, mut vcpu) = setup(&[0x90]);
        let mut ctx = new_context();
        // K exports handler-entry initial FP or 417 FPOWNED_NONE architectural
        // initial FP as a canonical wide image; both are SignalContext imports.
        for mxcsr in [0x9fc0, 0x1f80] {
            vcpu.cpu = CpuState::default();
            vcpu.cpu.mxcsr = mxcsr;
            unsafe {
                publish(&raw mut ctx, &mut vcpu, 0, CODE, false);
            }
            vcpu.cpu.fpu_fcs = 0x37;
            vcpu.cpu.fpu_fds = 0x2f;
            unsafe {
                publication::import(&raw mut ctx, &mut vcpu, ImportReason::SignalContext).unwrap();
            }
            assert_eq!((vcpu.cpu.fpu_fcs, vcpu.cpu.fpu_fds), (0, 0));
            assert_eq!(vcpu.cpu.mxcsr, mxcsr);
            assert_eq!(vcpu.cpu.fpu_cw, 0x37f);
        }
    }

    #[test]
    fn syscall_metadata_is_initialized_but_async_and_417_metadata_are_preserved() {
        for interpreter in [false, true] {
            let (backend, _) = crate::c1_embed::backend(if interpreter {
                XI_START_M3_WITNESS | XI_START_M3_INTERPRETER
            } else {
                XI_START_M3_WITNESS
            })
            .unwrap();
            let vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
            let mut vcpu = vm.new_vcpu();
            let mut ctx = new_context();
            ctx.xc_trapno = 12;
            ctx.xc_fault_addr = 0x9876;
            ctx.xc_err = 5;
            unsafe {
                publish(&mut ctx, &mut vcpu, 0, CODE, false);
                assert_eq!(
                    (ctx.xc_trapno, ctx.xc_fault_addr, ctx.xc_err),
                    (12, 0x9876, 5)
                );
                publish(&mut ctx, &mut vcpu, 0, CODE, true);
                assert_eq!((ctx.xc_trapno, ctx.xc_fault_addr, ctx.xc_err), (0, 0, 2));
                // A successful 417 imports a complete edited image. A queued
                // signal before the next syscall must retain those edits.
                ctx.xc_state_kind = XI_STATE_ASYNC;
                ctx.xc_trapno = 27;
                ctx.xc_fault_addr = 0x1234;
                ctx.xc_err = 0x42;
                import(&mut ctx, &mut vcpu, ImportReason::SignalContext).unwrap();
                publish(&mut ctx, &mut vcpu, 0, CODE, false);
                assert_eq!(
                    (ctx.xc_trapno, ctx.xc_fault_addr, ctx.xc_err),
                    (27, 0x1234, 0x42)
                );
                publish(&mut ctx, &mut vcpu, 0, CODE, true);
                assert_eq!((ctx.xc_trapno, ctx.xc_fault_addr, ctx.xc_err), (0, 0, 2));
            }
        }
    }

    #[test]
    fn mapping_change_invalidates_old_code_even_on_partial_error() {
        let (vm, mut vcpu) = setup(&[0xb8, 1, 0, 0, 0, 0xf4]);
        assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
        // Model a successful kernel write, bypassing Memory's SMC helper.
        unsafe {
            core::ptr::copy_nonoverlapping(
                [0xb8, 2, 0, 0, 0, 0xf4].as_ptr(),
                vm.mem.host_base().add(CODE as usize) as *mut u8,
                6,
            );
        }
        assert!(vm.mem.is_code_page(CODE >> 12));
        local_coherence(
            &vm,
            548,
            [0; 6],
            22,
            true,
            None,
            &mut ProductionPolicy::default(),
        );
        // No bulk writes across the sparse bitmap. The stale positive tag is
        // conservative and must still permit subsequent SMC invalidation.
        assert!(vm.mem.is_code_page(CODE >> 12));
        vcpu.set_reg(Reg::Rip, CODE);
        assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
        assert_eq!(vcpu.reg(Reg::Rax), 2);
        vm.write_bytes(CODE, &[0xb8, 3, 0, 0, 0, 0xf4]).unwrap();
        vcpu.set_reg(Reg::Rip, CODE);
        assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
        assert_eq!(vcpu.reg(Reg::Rax), 3);
    }

    #[test]
    fn restart_image_is_delivered_before_guest_replay_and_417_can_cancel_it() {
        struct Restart {
            saved: Option<XiCtx>,
            queued: bool,
            calls: Vec<u32>,
            gates: Vec<XiCtx>,
        }
        impl Forwarder for Restart {
            fn checkpoint(&mut self, ctx: *mut XiCtx) -> Result<(), u64> {
                self.gates.push(unsafe { read_volatile(ctx) });
                Ok(())
            }
            fn native_exit(&mut self, _: u64) -> ! {
                panic!("exit")
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                panic!("trap")
            }
            fn forward(&mut self, number: u64, _: [u64; 6], ctx: *mut XiCtx) -> (u64, u64, bool) {
                self.calls.push(number as u32);
                unsafe {
                    match number as u32 {
                        4 => {
                            assert!(self.saved.is_none(), "replayed before handler");
                            (*ctx).xc_rip -= 2;
                            (*ctx).xc_ret = XI_RET_CONTEXT | XI_RET_RESTART;
                            (*ctx).xc_state_kind = XI_STATE_ASYNC;
                            self.queued = true;
                        }
                        417 => {
                            *ctx = self.saved.take().unwrap();
                            // Authored handler edit cancels the pending restart.
                            (*ctx).xc_rip = CODE + 2;
                            (*ctx).xc_gpr[0] = 0xabc;
                            (*ctx).xc_ret = XI_RET_CONTEXT;
                        }
                        _ => panic!("unexpected call"),
                    }
                }
                (0, 0, false)
            }
            fn sig_deliver(&mut self, _: u64, ctx: *mut XiCtx) -> Result<(), u64> {
                if self.queued {
                    self.queued = false;
                    unsafe {
                        assert_eq!(((*ctx).xc_rip, (*ctx).xc_gpr[0]), (CODE, 4));
                        assert_eq!((*ctx).xc_gpr[7], 0x1234);
                        self.saved = Some(*ctx);
                        (*ctx).xc_rip = CODE + 16;
                        (*ctx).xc_ret = XI_RET_CONTEXT;
                        (*ctx).xc_event_seq = 1;
                    }
                }
                Ok(())
            }
        }
        let (vm, mut vcpu) = setup(&[0x0f, 0x05, 0xfa]);
        vm.write_bytes(CODE + 16, &[0xb8, 0xa1, 1, 0, 0, 0x0f, 0x05])
            .unwrap();
        vcpu.set_reg(Reg::Rax, 4);
        vcpu.set_reg(Reg::Rdi, 0x1234);
        let mut ctx = new_context();
        let mut model = Restart {
            saved: None,
            queued: false,
            calls: vec![],
            gates: vec![],
        };
        assert_eq!(
            unsafe { dispatch(&vm, &mut vcpu, &raw mut ctx, 0, &mut model) }.kind,
            XI_EXIT_UNKNOWN_INSN
        );
        // The restart boundary is observed before importing the handler, and
        // the handler's 417 completion is observed before guest continuation.
        assert_eq!((model.gates[2].xc_rip, model.gates[2].xc_gpr[0]), (CODE, 4));
        assert_eq!(model.gates[2].xc_ret, XI_RET_CONTEXT | XI_RET_RESTART);
        assert_eq!(model.gates[3].xc_ret, 0);
        assert_eq!(model.gates[4].xc_rip, CODE + 16);
        assert_eq!(
            (model.gates[6].xc_rip, model.gates[6].xc_gpr[0]),
            (CODE + 2, 0xabc)
        );
        assert_eq!(model.calls, [4, 417]);
        assert_eq!((vcpu.reg(Reg::Rip), vcpu.reg(Reg::Rax)), (CODE + 2, 0xabc));
    }

    #[test]
    fn malformed_return_flags_never_resume_guest() {
        for ret in [
            0,
            XI_RET_FSBASE,
            XI_RET_RESTART,
            XI_RET_THR_EXIT,
            XI_RET_CONTEXT | XI_RET_FSBASE,
            XI_RET_CONTEXT | XI_RET_THR_EXIT,
            16,
        ] {
            let (vm, mut vcpu) = setup(&[0x0f, 0x05, 0xfa]);
            vcpu.set_reg(Reg::Rax, 4);
            let mut mock = Mock {
                ret_override: Some(ret),
                ..Mock::default()
            };
            let stop = run(&vm, &mut vcpu, 0, &mut mock);
            assert_eq!(stop.detail, XI_BAD_RETURN, "ret={ret}");
            assert_eq!(mock.events.len(), 1);
        }
    }

    #[test]
    fn skipped_or_replayed_admission_never_imports_partial_state() {
        struct BadSequence(u64);
        impl Forwarder for BadSequence {
            fn native_exit(&mut self, _: u64) -> ! {
                panic!("exit")
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                panic!("trap")
            }
            fn forward(&mut self, _: u64, _: [u64; 6], _: *mut XiCtx) -> (u64, u64, bool) {
                panic!("call")
            }
            fn sig_deliver(&mut self, _: u64, ctx: *mut XiCtx) -> Result<(), u64> {
                unsafe {
                    (*ctx).xc_event_seq = self.0;
                    (*ctx).xc_gpr[0] = 0xdead;
                    (*ctx).xc_rip = CODE + 16;
                    (*ctx).xc_ret = XI_RET_CONTEXT;
                }
                Ok(())
            }
        }
        let (vm, mut vcpu) = setup(&[0xfa]);
        let mut ctx = new_context();
        for sequence in [0, 2] {
            let stop =
                unsafe { dispatch(&vm, &mut vcpu, &raw mut ctx, 0, &mut BadSequence(sequence)) };
            assert_eq!(stop.detail, XI_BAD_EVENT_ORDER);
            assert_eq!((vcpu.reg(Reg::Rax), vcpu.reg(Reg::Rip)), (0, CODE));
        }
    }

    // Default production page_error policy, with a recording CTL3 boundary.
    #[derive(Default)]
    struct ProductionPolicy(Mock);
    impl Forwarder for ProductionPolicy {
        fn native_exit(&mut self, _: u64) -> ! {
            panic!("exit")
        }
        fn report(&mut self, kind: u32, a: u64, b: u64, c: u64) {
            self.0.report(kind, a, b, c);
        }
        fn raise_trap(
            &mut self,
            form: u32,
            detail: u32,
            addr: u64,
            ctx: *mut XiCtx,
        ) -> Result<(), u64> {
            self.0.raise_trap(form, detail, addr, ctx)
        }
        fn forward(&mut self, _: u64, _: [u64; 6], _: *mut XiCtx) -> (u64, u64, bool) {
            panic!("call")
        }
    }

    fn nonzero_host_ram(interpreter: bool) -> Vm {
        let (backend, _) = crate::c1_embed::backend(if interpreter {
            XI_START_M3_WITNESS | XI_START_M3_INTERPRETER
        } else {
            XI_START_M3_WITNESS
        })
        .unwrap();
        // Production uses a nonzero identity base. Own a small host buffer
        // here; no real host access is made at any tested fault address.
        let ptr = Box::into_raw(Box::new([0u128; 0x300])).cast::<u8>();
        Vm::with_backend_host_ram(
            VmConfig::reserved(0x4000),
            backend,
            HostRam {
                ptr,
                len: 0x3000,
                guest_base: CODE,
                dtor: Box::new(|ptr, _| unsafe {
                    drop(Box::from_raw(ptr.cast::<[u128; 0x300]>()))
                }),
                protect: None,
            },
        )
        .unwrap()
    }

    #[test]
    fn production_guest_map_projects_null_load_store_fetch_and_upper_miss() {
        for interpreter in [false, true] {
            for (code, addr, access, expected_error, trap_rip) in [
                (
                    &[0x48, 0xa1, 0, 0x80, 0, 0, 0, 0, 0, 0][..],
                    0x8000,
                    AccessKind::Read,
                    4,
                    CODE,
                ),
                (
                    &[0x31, 0xc0, 0x8b, 0x00][..],
                    0,
                    AccessKind::Read,
                    4,
                    CODE + 2,
                ),
                (
                    &[0x31, 0xc0, 0x89, 0x00][..],
                    0,
                    AccessKind::Write,
                    6,
                    CODE + 2,
                ),
                (&[0x31, 0xc0, 0xff, 0xe0][..], 0, AccessKind::Execute, 20, 0),
            ] {
                let mut vm = nonzero_host_ram(interpreter);
                // Like identity_vm, tag the entire span. Later native mmap
                // changes backing only, and cannot introduce GuestMap misses.
                vm.map(CODE, 0x3000, Prot::RWX, RegionKind::Ram).unwrap();
                vm.write_bytes(CODE, code).unwrap();
                let mut vcpu = vm.new_vcpu();
                vcpu.set_reg(Reg::Rip, CODE);
                let exit = vcpu.run(&vm, None);
                assert!(matches!(exit, Exit::UnmappedMemory {
                    addr: actual, access: actual_access, ..
                } if actual == addr && actual_access == access));
                let meta = exit.fault_metadata().expect("owned GuestMap evidence");
                assert_eq!(meta.origin(), FaultOrigin::GuestMap);
                assert_eq!(meta.raw_host_fault(), None);
                assert_eq!(meta.architectural_error_code(), None);
                assert!(matches!(meta.linear_address(), Knowledge::Known(linear)
                    if linear.value() == addr && linear.space() == AddressSpace::Linear));
                // Engine evidence stays partial. The XI identity-view policy
                // independently owns the complete architectural projection.
                assert!(meta.page_fault_projection().is_some());
                let mut policy = ProductionPolicy::default();
                assert_eq!(
                    policy.page_error(&vm, &exit, access == AccessKind::Execute),
                    Ok(Some(expected_error))
                );
                vcpu.set_reg(Reg::Rip, CODE);
                let mut ctx = new_context();
                let stop = unsafe { dispatch(&vm, &mut vcpu, &raw mut ctx, 0, &mut policy) };
                assert_eq!(
                    (stop.kind, stop.rip, stop.detail),
                    (XI_EXIT_EXCEPTION, trap_rip, addr)
                );
                let detail = match access {
                    AccessKind::Read => XI_ACC_READ,
                    AccessKind::Write => XI_ACC_WRITE,
                    AccessKind::Execute => XI_ACC_EXEC,
                };
                assert_eq!(policy.0.events, [Event::Trap(XI_TRAP_PGFLT, detail, addr)]);
                let published = &policy.0.published[0];
                assert_eq!(
                    (published.xc_err, published.xc_fault_addr, published.xc_rip),
                    (expected_error, addr, trap_rip)
                );
                assert_eq!(published.xc_trapno, 12);
                assert_eq!(published.xc_state_kind, XI_STATE_TRAP);
            }
        }
    }

    #[test]
    fn production_guest_map_span_boundaries_n2_and_high_half() {
        for interpreter in [false, true] {
            for (addr, expected) in [
                (CODE - 1, Ok(Some(20))),
                (CODE, Err(PageErrorFailure::InvalidGuestMap)),
                (0x2000, Err(PageErrorFailure::InvalidGuestMap)),
                (0x3fff, Err(PageErrorFailure::InvalidGuestMap)),
                (0x4000, Ok(Some(20))),
                (XI_AMD64_HOLE_LO - 1, Ok(Some(20))),
                (XI_AMD64_HOLE_LO, Err(PageErrorFailure::DivergenceN2)),
                (XI_AMD64_HOLE_HI - 1, Err(PageErrorFailure::DivergenceN2)),
                (XI_AMD64_HOLE_HI, Ok(Some(20))),
                (XI_AMD64_BAND_LO - 1, Ok(Some(20))),
                (XI_AMD64_BAND_LO, Err(PageErrorFailure::DivergenceN2)),
                (XI_AMD64_BAND_HI - 1, Err(PageErrorFailure::DivergenceN2)),
                (XI_AMD64_BAND_HI, Ok(Some(20))),
                (0xffff_8000_0000_0000, Ok(None)),
                (u64::MAX, Ok(None)),
            ] {
                let mut vm = nonzero_host_ram(interpreter);
                // Leave the target untagged, deliberately violating the
                // production invariant for inside-span protocol-error cases.
                let code_addr = if addr == CODE { 0x2000 } else { CODE };
                vm.map(code_addr, 0x1000, Prot::RWX, RegionKind::Ram)
                    .unwrap();
                let mut code = vec![0x48, 0xb8]; // authored movabs rax, addr; jmp rax
                code.extend_from_slice(&addr.to_le_bytes());
                code.extend_from_slice(&[0xff, 0xe0]);
                vm.write_bytes(code_addr, &code).unwrap();
                let mut vcpu = vm.new_vcpu();
                vcpu.set_reg(Reg::Rip, code_addr);
                let exit = vcpu.run(&vm, None);
                assert_eq!(
                    exit.fault_metadata().unwrap().origin(),
                    FaultOrigin::GuestMap
                );
                let mut policy = ProductionPolicy::default();
                assert_eq!(
                    policy.page_error(&vm, &exit, true),
                    expected,
                    "interpreter={interpreter}, addr={addr:#x}"
                );
                policy.0.trap_result = Some(45);
                vcpu.set_reg(Reg::Rip, code_addr);
                let mut ctx = new_context();
                let stop = unsafe { dispatch(&vm, &mut vcpu, &raw mut ctx, 0, &mut policy) };
                match expected {
                    Err(failure) => {
                        assert_eq!(
                            stop.detail,
                            match failure {
                                PageErrorFailure::InvalidGuestMap => XI_BAD_GUEST_MAP,
                                PageErrorFailure::DivergenceN2 => XI_GUEST_MAP_N2,
                            }
                        );
                        if failure == PageErrorFailure::DivergenceN2 {
                            assert_eq!(
                                policy.0.events,
                                [Event::Trap(XI_TRAP_PGFLT, XI_ACC_EXEC, addr)]
                            );
                            assert_eq!(policy.0.published[0].xc_err, XI_PF_ERROR_UNAVAILABLE);
                        } else {
                            assert!(policy.0.events.is_empty(), "refused before CTL3");
                        }
                    }
                    Ok(None) => {
                        assert_eq!(stop.detail, XI_PAGE_ERROR_UNAVAILABLE);
                        assert_eq!(policy.0.published[0].xc_err, XI_PF_ERROR_UNAVAILABLE);
                    }
                    Ok(Some(error)) => {
                        assert_eq!(stop.detail, addr);
                        assert_eq!(policy.0.published[0].xc_err, error);
                    }
                }
                assert_eq!(stop.kind, XI_EXIT_EXCEPTION);
            }
        }
    }

    #[test]
    fn excluded_fetch_reaches_legacy_ctl3_with_delivery_disabled() {
        for interpreter in [false, true] {
            for addr in [XI_AMD64_HOLE_LO, XI_AMD64_BAND_LO] {
                let mut vm = nonzero_host_ram(interpreter);
                vm.map(CODE, 0x1000, Prot::RWX, RegionKind::Ram).unwrap();
                let mut code = vec![0x48, 0xb8];
                code.extend_from_slice(&addr.to_le_bytes());
                code.extend_from_slice(&[0xff, 0xe0]);
                vm.write_bytes(CODE, &code).unwrap();
                let mut vcpu = vm.new_vcpu();
                vcpu.set_reg(Reg::Rip, CODE);
                let mut policy = ProductionPolicy::default();
                // Model the terminal containment response after K's trap probe.
                // EOPNOTSUPP is tested separately as delivery-enabled refusal.
                policy.0.trap_result = Some(92);
                let mut ctx = new_context();
                let stop = unsafe { dispatch(&vm, &mut vcpu, &raw mut ctx, 0, &mut policy) };
                assert_eq!(
                    (stop.kind, stop.rip, stop.detail),
                    (XI_EXIT_EXCEPTION, addr, addr)
                );
                assert_eq!(
                    policy.0.events,
                    [Event::Trap(XI_TRAP_PGFLT, XI_ACC_EXEC, addr)]
                );
                let ctx = &policy.0.published[0];
                assert_eq!(
                    (ctx.xc_rip, ctx.xc_fault_addr, ctx.xc_err),
                    (addr, addr, XI_PF_ERROR_UNAVAILABLE)
                );
            }
        }
    }

    #[test]
    fn missing_pte_query_conservatively_projects_p_zero() {
        assert_eq!(
            ProductionPolicy::default().fetch_page_present(0x2000, XI_FETCH_PROTECTION),
            Ok(false)
        );
    }

    #[test]
    fn host_probe_projection_uses_guest_transfer_direction_only_when_qualified() {
        for present in [0, 1] {
            for raw_write in [0, 2] {
                for (transfer, guest_write) in [
                    (FaultAccess::Read, 0),
                    (FaultAccess::Write, 2),
                    (FaultAccess::Execute, 0),
                ] {
                    for fetch in [false, true] {
                        assert_eq!(
                            project_host_page_error(
                                present | raw_write,
                                FaultOrigin::HostAccess,
                                Some(transfer),
                                fetch
                            ),
                            present | guest_write | 4 | if fetch { 16 } else { 0 }
                        );
                    }
                }
                for origin in [FaultOrigin::Unknown, FaultOrigin::GuestMap] {
                    assert_eq!(
                        project_host_page_error(
                            present | raw_write,
                            origin,
                            Some(FaultAccess::Write),
                            false
                        ),
                        present | raw_write | 4
                    );
                }
                for transfer in [None, Some(FaultAccess::ReadWrite)] {
                    assert_eq!(
                        project_host_page_error(
                            present | raw_write,
                            FaultOrigin::HostAccess,
                            transfer,
                            false
                        ),
                        present | raw_write | 4
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod shared_route_tests {
    use super::*;
    use x86jit_core::{InterpreterBackend, Prot, RegionKind, VmConfig};

    struct Shared(u64, usize);
    impl Forwarder for Shared {
        fn shared_fork(
            &mut self,
            flags: u64,
            seed: CpuSnapshot,
            ctx: *mut XiCtx,
        ) -> Result<(), u64> {
            assert_eq!(flags, self.0);
            assert_eq!((seed.fs_base, seed.gs_base), (0x2000, 0));
            self.1 += 1;
            unsafe {
                assert_eq!(((*ctx).xc_gpr[0], (*ctx).xc_gpr[7]), (251, flags));
                crate::shared_child::complete(
                    ctx,
                    if flags == 0x1034 { 22 } else { 321 },
                    flags == 0x1034,
                );
            }
            Ok(())
        }
        fn copying_fork(&mut self, _: u64, _: [u64; 6], _: *mut XiCtx) -> Result<(), u64> {
            panic!("RFMEM must never enter copying lifecycle")
        }
        fn forward(&mut self, _: u64, _: [u64; 6], _: *mut XiCtx) -> (u64, u64, bool) {
            panic!("RFMEM must never be forwarded as an ordinary guest syscall")
        }
        fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
            Err(92)
        }
        fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
        fn native_exit(&mut self, _: u64) -> ! {
            panic!("unexpected exit")
        }
    }

    #[test]
    fn rfork_shared_forms_complete_in_live_parent_engine() {
        for flags in [0x30, 0x34, 0x1030, 0x1034] {
            let mut vm = Vm::with_backend(VmConfig::flat(0x4000), Box::new(InterpreterBackend));
            vm.map(0x1000, 4096, Prot::RWX, RegionKind::Ram).unwrap();
            vm.write_bytes(0x1000, &[0x0f, 0x05, 0x0f, 0x0b]).unwrap();
            let mut cpu = vm.new_vcpu();
            cpu.set_reg(Reg::Rip, 0x1000);
            cpu.set_reg(Reg::Rax, 251);
            cpu.set_reg(Reg::Rdi, flags);
            cpu.set_reg(Reg::FsBase, 0x2000);
            cpu.cpu.ymm_hi[15] = u128::MAX;
            let mut ctx = new_context();
            let mut forwarder = Shared(flags, 0);
            unsafe {
                dispatch(&vm, &mut cpu, &mut ctx, 0, &mut forwarder);
            }
            assert_eq!(forwarder.1, 1);
            assert_eq!(cpu.reg(Reg::Rip), 0x1002); // actual engine ran again after completion
            assert_eq!(cpu.reg(Reg::Rax), if flags == 0x1034 { 22 } else { 321 });
            assert_eq!(cpu.reg(Reg::FsBase), 0x2000);
            assert_eq!(cpu.cpu.ymm_hi[15], u128::MAX);
        }
    }

    #[test]
    fn startup_and_set_sources_agree_with_get_and_both_fork_images() {
        use x86jit_core::{child, ChildArena, ChildStep, CpuMode};

        struct TlsFork<'a> {
            vm: &'a Vm,
            sets: usize,
            gets: usize,
            forks: usize,
            fs: u64,
            gs: u64,
        }
        impl Forwarder for TlsFork<'_> {
            fn forward(
                &mut self,
                number: u64,
                args: [u64; 6],
                ctx: *mut XiCtx,
            ) -> (u64, u64, bool) {
                assert_eq!(number, (u64::from(XI_TAG_GUEST) << XI_TAG_SHIFT) | 165);
                unsafe {
                    match args[0] {
                        129 => {
                            let mut bytes = [0; 8];
                            self.vm.read_bytes(args[1], &mut bytes).unwrap();
                            (*ctx).xc_fsbase = u64::from_le_bytes(bytes);
                            self.sets += 1;
                        }
                        128 => {
                            // Kernel GET reads the current published entry,
                            // including a thread that has never called SET.
                            assert_eq!(((*ctx).xc_fsbase, (*ctx).xc_gsbase), (self.fs, self.gs));
                            self.vm
                                .write_bytes(args[1], &(*ctx).xc_fsbase.to_le_bytes())
                                .unwrap();
                            self.gets += 1;
                        }
                        _ => panic!("unexpected sysarch operation"),
                    }
                    crate::shared_child::complete(ctx, 0, false);
                }
                (0, 0, false)
            }
            fn shared_fork(
                &mut self,
                flags: u64,
                seed: CpuSnapshot,
                ctx: *mut XiCtx,
            ) -> Result<(), u64> {
                assert_eq!(flags, 0x1030);
                assert_eq!(self.gets, 1);
                let entry = unsafe { read_volatile(ctx) };
                assert_eq!((entry.xc_fsbase, entry.xc_gsbase), (self.fs, self.gs));
                assert_eq!((seed.fs_base, seed.gs_base), (self.fs, self.gs));
                assert_eq!(seed.rip, entry.xc_rip);
                let mut cpu = crate::shared_child::fork_cpu(&seed);
                // Copying rebuild restores this same fieldwise snapshot, then
                // imports K's child return mailbox. Exercise both imports.
                let mut copied = self.vm.new_vcpu();
                seed.restore(&mut copied.cpu);
                let mut completion = entry;
                completion.xc_gpr[0] = 0;
                completion.xc_gpr[2] = 1;
                completion.xc_rflags &= !1;
                completion.xc_ret = XI_RET_CONTEXT;
                unsafe {
                    publication::import(&mut completion, &mut copied, ImportReason::SyscallReturn)
                        .unwrap()
                };
                assert_eq!(cpu.gpr, copied.cpu.gpr);
                for current in [&mut cpu, &mut copied.cpu] {
                    assert_eq!((current.fs_base, current.gs_base), (self.fs, self.gs));
                    let view = self.vm.child_view(CpuMode::Long64);
                    let mut arena = ChildArena::new(1);
                    // Immediate authored FS/GS reads, before a child syscall.
                    assert!(matches!(
                        child::step(&view, current, &mut arena),
                        ChildStep::Continue
                    ));
                    assert_eq!(current.gpr[3], 0xabcdef00);
                    if self.gs != 0 {
                        assert!(matches!(
                            child::step(&view, current, &mut arena),
                            ChildStep::Continue
                        ));
                        assert_eq!(current.gpr[5], 0x12345678);
                    }
                }
                self.forks += 1;
                unsafe { crate::shared_child::complete(ctx, 321, false) };
                Ok(())
            }
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                Err(92)
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
            fn native_exit(&mut self, _: u64) -> ! {
                panic!("unexpected exit")
            }
        }

        for jit in [false, true] {
            for source in [
                "exec-zero",
                "exec-start-image",
                "thr_new",
                "sysarch",
                "sysarch-clear",
            ] {
                for gs in [0, 0x6000] {
                    let backend: Box<dyn x86jit_core::Backend> = if jit {
                        Box::new(x86jit_cranelift::JitBackend::new())
                    } else {
                        Box::new(InterpreterBackend)
                    };
                    let mut vm = Vm::with_backend(VmConfig::flat(0x8000), backend);
                    // Zero FS is valid; map offset 0x10 for that case too.
                    vm.map(0, 4096, Prot::RW, RegionKind::Ram).unwrap();
                    vm.map(0x1000, 4096, Prot::RWX, RegionKind::Ram).unwrap();
                    vm.map(0x3000, 0x4000, Prot::RW, RegionKind::Ram).unwrap();
                    let set = matches!(source, "sysarch" | "sysarch-clear");
                    let fs: u64 = if matches!(source, "exec-zero" | "sysarch-clear") {
                        0
                    } else {
                        0x4000
                    };
                    let mut code = Vec::new();
                    if set {
                        code.extend_from_slice(&[
                            0xb8, 165, 0, 0, 0, 0xbf, 129, 0, 0, 0, 0xbe, 0, 0x30, 0, 0, 0x0f, 0x05,
                        ]);
                    }
                    // GET before rfork must already observe the startup base.
                    code.extend_from_slice(&[
                        0xb8, 165, 0, 0, 0, 0xbf, 128, 0, 0, 0, 0xbe, 8, 0x30, 0, 0, 0x0f, 0x05,
                    ]);
                    code.extend_from_slice(&[
                        0xb8, 251, 0, 0, 0, 0xbf, 0x30, 0x10, 0, 0, 0x0f, 0x05,
                    ]);
                    code.extend_from_slice(&[0x64, 0x48, 0x8b, 0x1c, 0x25, 0x10, 0, 0, 0]);
                    if gs != 0 {
                        code.extend_from_slice(&[0x65, 0x48, 0x8b, 0x2c, 0x25, 8, 0, 0, 0]);
                    }
                    code.extend_from_slice(&[0x0f, 0x0b]);
                    vm.write_bytes(0x1000, &code).unwrap();
                    vm.write_bytes(0x3000, &fs.to_le_bytes()).unwrap();
                    vm.write_bytes(fs + 0x10, &0xabcdef00u64.to_le_bytes())
                        .unwrap();
                    vm.write_bytes(0x6008, &0x12345678u64.to_le_bytes())
                        .unwrap();
                    let start = XiStart {
                        xs_rip: 0x1000,
                        xs_rsp: 0x7000,
                        xs_rflags: 0x202,
                        xs_fsbase: if set { 0x5000 } else { fs },
                        xs_mxcsr: 0x1f80,
                        xs_fpucw: 0x37f,
                        ..XiStart::default()
                    };
                    let mut cpu = vm.new_vcpu();
                    if source == "thr_new" {
                        let mut creator = vm.new_vcpu();
                        creator.set_reg(Reg::FsBase, 0x5000); // must be replaced
                        creator.set_reg(Reg::GsBase, gs); // inherited unchanged
                        cpu = start_thread(&vm, thread_seed(&creator), &start);
                    } else {
                        start_process(&mut cpu, &start);
                        cpu.set_reg(Reg::GsBase, gs);
                    }
                    let mut forwarder = TlsFork {
                        vm: &vm,
                        sets: 0,
                        gets: 0,
                        forks: 0,
                        fs,
                        gs,
                    };
                    let mut ctx = new_context();
                    unsafe {
                        dispatch(&vm, &mut cpu, &mut ctx, 0, &mut forwarder);
                    }
                    assert_eq!(
                        (forwarder.sets, forwarder.gets, forwarder.forks),
                        (usize::from(set), 1, 1),
                        "{source}, jit={jit}"
                    );
                    assert_eq!((cpu.cpu.fs_base, cpu.cpu.gs_base), (fs, gs));
                    let mut got = [0; 8];
                    vm.read_bytes(0x3008, &mut got).unwrap();
                    assert_eq!(u64::from_le_bytes(got), fs);
                }
            }
        }
    }
    #[test]
    fn sysarch_then_rfork_child_reads_live_tls_before_any_guest_syscall() {
        use x86jit_core::{child, ChildArena, ChildStep, CpuMode};

        struct TlsFork<'a> {
            vm: &'a Vm,
            sets: usize,
            forks: usize,
            gs: u64,
        }
        impl Forwarder for TlsFork<'_> {
            fn forward(
                &mut self,
                number: u64,
                args: [u64; 6],
                ctx: *mut XiCtx,
            ) -> (u64, u64, bool) {
                assert_eq!(number, (u64::from(XI_TAG_GUEST) << XI_TAG_SHIFT) | 165);
                assert_eq!(args[0], 129);
                let mut bytes = [0; 8];
                self.vm.read_bytes(args[1], &mut bytes).unwrap();
                // Model guest165's staged SET completion, not native host TLS.
                unsafe {
                    (*ctx).xc_fsbase = u64::from_le_bytes(bytes);
                    crate::shared_child::complete(ctx, 0, false);
                }
                self.sets += 1;
                (0, 0, false)
            }
            fn shared_fork(
                &mut self,
                flags: u64,
                seed: CpuSnapshot,
                ctx: *mut XiCtx,
            ) -> Result<(), u64> {
                assert_eq!(flags, 0x1030);
                assert_eq!(self.sets, self.forks + 1);
                let entry = unsafe { read_volatile(ctx) };
                let fs = 0x4000 + self.forks as u64 * 0x1000;
                assert_eq!((entry.xc_fsbase, entry.xc_gsbase), (fs, self.gs));
                assert_eq!((seed.fs_base, seed.gs_base), (fs, self.gs));
                assert_eq!(seed.rip, entry.xc_rip);
                // Use the actual syscall-exit seed supplied by dispatch.
                let mut cpu = crate::shared_child::fork_cpu(&seed);
                assert_eq!((cpu.fs_base, cpu.gs_base), (fs, self.gs));
                let view = self.vm.child_view(CpuMode::Long64);
                let mut arena = ChildArena::new(1);
                assert!(matches!(
                    child::step(&view, &mut cpu, &mut arena),
                    ChildStep::Continue
                ));
                assert_eq!(cpu.gpr[3], 0xabcdef00 + self.forks as u64);
                if self.gs != 0 {
                    assert!(matches!(
                        child::step(&view, &mut cpu, &mut arena),
                        ChildStep::Continue
                    ));
                    assert_eq!(cpu.gpr[5], 0x12345678);
                }
                self.forks += 1;
                unsafe { crate::shared_child::complete(ctx, 321, false) };
                Ok(())
            }
            fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut XiCtx) -> Result<(), u64> {
                Err(92)
            }
            fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
            fn native_exit(&mut self, _: u64) -> ! {
                panic!("unexpected exit")
            }
        }

        for gs in [0, 0x6000] {
            let mut vm = Vm::with_backend(VmConfig::flat(0x8000), Box::new(InterpreterBackend));
            vm.map(0x1000, 4096, Prot::RWX, RegionKind::Ram).unwrap();
            vm.map(0x3000, 0x4000, Prot::RW, RegionKind::Ram).unwrap();
            let mut code = Vec::new();
            for i in 0..2u32 {
                code.extend_from_slice(&[0xb8, 165, 0, 0, 0]); // MOV EAX,165
                code.extend_from_slice(&[0xbf, 129, 0, 0, 0]); // SET_FSBASE
                code.push(0xbe); // MOV ESI,address of new base
                code.extend_from_slice(&(0x3000 + i * 8).to_le_bytes());
                code.extend_from_slice(&[0x0f, 0x05]);
                code.extend_from_slice(&[0xb8, 251, 0, 0, 0]);
                code.extend_from_slice(&[0xbf, 0x30, 0x10, 0, 0, 0x0f, 0x05]);
                // First child instruction is MOV RBX,FS:[0x10].
                code.extend_from_slice(&[0x64, 0x48, 0x8b, 0x1c, 0x25, 0x10, 0, 0, 0]);
                if gs != 0 {
                    code.extend_from_slice(&[0x65, 0x48, 0x8b, 0x2c, 0x25, 8, 0, 0, 0]);
                }
                vm.write_bytes(
                    0x3000 + u64::from(i) * 8,
                    &(0x4000u64 + u64::from(i) * 0x1000).to_le_bytes(),
                )
                .unwrap();
                vm.write_bytes(
                    0x4010 + u64::from(i) * 0x1000,
                    &(0xabcdef00u64 + u64::from(i)).to_le_bytes(),
                )
                .unwrap();
            }
            code.extend_from_slice(&[0x0f, 0x0b]);
            vm.write_bytes(0x1000, &code).unwrap();
            vm.write_bytes(0x6008, &0x12345678u64.to_le_bytes())
                .unwrap();
            let mut cpu = vm.new_vcpu();
            cpu.set_reg(Reg::Rip, 0x1000);
            cpu.set_reg(Reg::GsBase, gs);
            let mut forwarder = TlsFork {
                vm: &vm,
                sets: 0,
                forks: 0,
                gs,
            };
            let mut ctx = new_context();
            unsafe {
                dispatch(&vm, &mut cpu, &mut ctx, 0, &mut forwarder);
            }
            assert_eq!((forwarder.sets, forwarder.forks), (2, 2));
            assert_eq!((cpu.cpu.fs_base, cpu.cpu.gs_base), (0x5000, gs));
        }
    }
}
