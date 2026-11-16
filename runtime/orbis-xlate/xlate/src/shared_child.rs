// SPDX-License-Identifier: BSD-2-Clause
//! Restricted shared-VM child. Every owner is built/dropped by the parent.
//! The child enters with a raw pointer, never takes ownership or runs Drop.
use crate::memory_report::{RetirementCounters, RETIREMENTS};
use crate::{lifecycle::CpuSnapshot, run::publication, signals::Slot, sys};
use std::sync::{Arc, Mutex};
use x86jit_core::{
    child, ChildArena, ChildRefusal, ChildStep, ChildView, CpuMode, CpuState, HostRam,
    InterpreterBackend, Prot, RegionKind, SharedChildRetirement, Vm, VmConfig,
};
use xi_abi::*;

mod diagnostics;

pub const RFPROC: u64 = 0x10;
pub const RFMEM: u64 = 0x20;
pub const RFCFDG: u64 = 0x1000;
pub const RFFDG: u64 = 4;
const STACK: u64 = 1024 * 1024;
const PAGE: u64 = 4096;
pub const CHILD_FAULT: u64 = 0x100;
pub const CHILD_SERVICE: u64 = 0x101;
pub const CHILD_SYSCALL: u64 = 0x102;
pub const CHILD_PROTOCOL: u64 = 0x103;
const PREP_FLAGS: u64 = 0x110;
const PREP_MAP_QUERY: u64 = 0x111;
const PREP_MAP_LAYOUT: u64 = 0x112;
const PREP_METADATA: u64 = 0x113;
const PREP_STACK: u64 = 0x114;
const PREP_UPCALL: u64 = 0x115;
const PREP_CREATE: u64 = 0x116;
const PREP_POLL: u64 = 0x117;

#[derive(Debug)]
struct PreparationError {
    reason: u64,
    errno: u64,
}
impl PreparationError {
    fn at(reason: u64) -> impl FnOnce(u64) -> Self {
        move |errno| Self { reason, errno }
    }
}

fn valid_flags(flags: u64) -> bool {
    let shared = RFPROC | RFMEM;
    flags == shared || flags == shared | RFFDG || flags == shared | RFCFDG
}
pub fn changes_mappings(code: u64, args: [u64; 6]) -> bool {
    matches!(code, 17 | 228 | 230 | 596) || crate::coherence::changes(code, args)
}
/// Stable diagnostic numbers, never the discriminant of an upstream enum.
pub fn refusal_reason(why: ChildRefusal) -> u64 {
    match why {
        ChildRefusal::X87 => 1,
        ChildRefusal::FxState => 2,
        ChildRefusal::Gather => 3,
        ChildRefusal::Helper => 4,
        ChildRefusal::Mmio => 5,
        ChildRefusal::CodeStore => 6,
        ChildRefusal::ArenaFull => 7,
        ChildRefusal::UnsupportedInstruction => 8,
        ChildRefusal::AtomicAlignment => 10,
        ChildRefusal::AtomicUnavailable => 11,
        _ => 9,
    }
}

fn control(op: u32, args: [u64; 6]) -> Result<u64, u64> {
    let (a, _, failed) =
        unsafe { sys::syscall6((u64::from(XI_TAG_CTL) << 32) | u64::from(op), args) };
    if failed {
        Err(a)
    } else {
        Ok(a)
    }
}
struct Mapping {
    base: u64,
    size: u64,
}
impl Mapping {
    fn stack(size: u64) -> Result<Self, u64> {
        let size = size + 2 * PAGE;
        let (base, _, failed) = unsafe { sys::syscall6(477, [0, size, 0, 0x1002, u64::MAX, 0]) };
        if failed {
            return Err(base);
        }
        let mapping = Self { base, size };
        let (error, _, failed) =
            unsafe { sys::syscall6(74, [base + PAGE, size - 2 * PAGE, 3, 0, 0, 0]) };
        if failed {
            return Err(error);
        }
        Ok(mapping)
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            sys::syscall6(73, [self.base, self.size, 0, 0, 0, 0]);
        }
    }
}

struct Packet {
    view: ChildView<'static>,
    arena: ChildArena,
    cpu: CpuState,
    ctx: XiCtx,
    slot: Slot,
    tls: [u64; 8],
    start: XiStart,
    registration: XiRegistration,
}
// The mapping owner is generic only so host tests can observe destruction
// without issuing native FreeBSD munmap syscalls.
struct Record<M = Mapping> {
    // Pointer is dereferenced only by child while attached, only by parent once
    // POLL proves native exit/VM detach. It never becomes an owning child Box.
    packet: usize,
    pid: u64,
    parent_vm: Arc<Vm>,
    _snapshot: Box<Vm>,
    _stack: M,
    _upcall: M,
}
// No Rust child thread or engine sharing is authorized by this marker. Parent
// threads serialize record access; attached packet CPU/arena remain untouched.
unsafe impl<M: Send> Send for Record<M> {}
impl<M> Drop for Record<M> {
    fn drop(&mut self) {
        unsafe {
            drop(Box::from_raw(self.packet as *mut Packet));
        }
    }
}
static CREATION: Mutex<()> = Mutex::new(());
static RECORDS: Mutex<Vec<Record>> = Mutex::new(Vec::new());

fn reconcile(records: &mut Vec<Record>) -> Result<(), u64> {
    reconcile_with(
        records,
        |pid| control(XI_CTL_CHILD_POLL, [pid, 0, 0, 0, 0, 0]),
        x86jit_core::retire_shared_address_space_child,
        &RETIREMENTS,
    )
}

// Exercise the actual ownership/invalidation/retirement order on the host;
// only the native poll, marker operation and mapping owners are substituted.
fn reconcile_with<M>(
    records: &mut Vec<Record<M>>,
    mut poll: impl FnMut(u64) -> Result<u64, u64>,
    mut retire: impl FnMut(u32) -> SharedChildRetirement,
    counters: &RetirementCounters,
) -> Result<(), u64> {
    let mut i = 0;
    while i < records.len() {
        if poll(records[i].pid)? == 1 {
            let record = records.remove(i);
            // Native lifetime, not a user-written done flag, authorizes this.
            let packet = unsafe { &*(record.packet as *const Packet) };
            record.parent_vm.invalidate_written_pages(&packet.arena);
            // POLL == 1 proves exit or VM detach, even after successful exec.
            // Failed exec/pending/error never reach here. RECORDS serializes
            // removal; CREATE services old records before making a new child.
            counters.record(retire(record.pid as u32));
            drop(record); // view, arena, CPU, stacks: parent-only destruction
        } else {
            i += 1;
        }
    }
    Ok(())
}
pub fn service() -> Result<(), u64> {
    reconcile(&mut RECORDS.lock().unwrap())
}
/// Retain the same exclusion across the copying transaction. No shared child
/// may appear between checking the registry and disposing the parent engine.
pub fn copying_guard() -> Result<impl Drop, u64> {
    let creation = CREATION.lock().unwrap();
    let mut records = RECORDS.lock().unwrap();
    reconcile(&mut records)?;
    if !records.is_empty() {
        return Err(16);
    }
    // Service in peer checkpoints remains available during quiescence.
    drop(records);
    Ok(creation)
}

/// Serialize actual guest VM syscalls with snapshot preparation. Both the check
/// and syscall are inside this lock, so another thread cannot race CREATE.
pub unsafe fn forward(number: u64, args: [u64; 6], ctx: *mut XiCtx) -> (u64, u64, bool) {
    if !changes_mappings(number as u32 as u64, args) {
        return sys::syscall6(number, args);
    }
    let mut records = RECORDS.lock().unwrap();
    if reconcile(&mut records).is_err() || !records.is_empty() {
        complete(ctx, 16, true);
        return (16, 0, true);
    }
    sys::syscall6(number, args)
}

/// Snapshot actual guest mappings, not the parent's broad identity regions.
/// A separate metadata-only VM has no compiler or vCPU. Its fetch callback
/// runs only during parent preparation; its backing destructor does nothing.
fn snapshot(
    start: &XiStart,
    seed: &CpuSnapshot,
    code_pages: &[u64],
) -> Result<Box<Vm>, PreparationError> {
    snapshot_with(start, seed, code_pages, |cursor| {
        let mut map = [0u64; 3];
        control(
            XI_CTL_CHILD_MAP,
            [cursor, map.as_mut_ptr() as u64, 0, 0, 0, 0],
        )?;
        Ok(map)
    })
}

fn snapshot_with(
    start: &XiStart,
    seed: &CpuSnapshot,
    code_pages: &[u64],
    mut next: impl FnMut(u64) -> Result<[u64; 3], u64>,
) -> Result<Box<Vm>, PreparationError> {
    let lo = start.xs_w_lo.max(0x10000);
    let hi = start.xs_w_hi.min(1 << 47);
    if lo >= hi {
        return Err(PreparationError::at(PREP_MAP_LAYOUT)(92));
    }
    let mut vm = Box::new(
        Vm::with_backend_host_ram(
            VmConfig::reserved(hi),
            Box::new(InterpreterBackend),
            HostRam {
                ptr: lo as *mut u8,
                len: (hi - lo) as usize,
                guest_base: lo,
                dtor: Box::new(|_, _| {}),
                protect: None,
            },
        )
        .map_err(|_| PreparationError::at(PREP_METADATA)(22))?,
    );
    vm.set_guest_cpu_features(seed.features);
    vm.set_x87_pointer_model(seed.x87_pointer_model);
    vm.set_x87_precision(seed.x87_precision);
    let mut cursor = lo;
    let mut executable = Vec::new();
    let mut writable_code = Vec::new();
    loop {
        let [begin, end, prot] = next(cursor).map_err(PreparationError::at(PREP_MAP_QUERY))?;
        if end == 0 {
            break;
        }
        if begin < cursor || end <= begin || end > hi || (begin | end) & 4095 != 0 {
            return Err(PreparationError::at(PREP_MAP_LAYOUT)(92));
        }
        let kind = if prot & XI_CHILD_MAP_TRAP != 0 {
            RegionKind::Trap
        } else {
            RegionKind::Ram
        };
        vm.map(begin, (end - begin) as usize, Prot::RWX, kind)
            .map_err(|_| PreparationError::at(PREP_METADATA)(22))?;
        if prot & 4 != 0 && kind == RegionKind::Ram {
            executable.push((begin, end));
            if prot & 2 != 0 {
                writable_code.push((begin, end));
            }
        }
        cursor = end;
    }
    // Mapping mutations remain excluded through native detach. CTL16 already
    // supplies stable VM execute permissions: no CTL7 syscall per RAM page.
    // Holes are absent from child_view's fetch table, hence DenyNotPresent.
    vm.set_fetch_policy(Box::new(move |page| {
        let i = executable.partition_point(|&(begin, _)| begin <= page);
        if i != 0 && page < executable[i - 1].1 {
            x86jit_core::FetchVerdict::Allow
        } else {
            x86jit_core::FetchVerdict::DenyProtection
        }
    }));
    // Seed the pin's code-store snapshot from the parent's fetched pages,
    // including in-flight fetches. W+X does not imply translated code: stacks
    // and data in such mappings must remain writable. RX bytes have real host
    // protection, kept stable until detach by mapping exclusion. Omitting RX
    // tags also avoids scanning a huge bitmap extent to distant RX sigcode.
    // Writes to other pages are logged and reconciled on native detach, exactly
    // as before this pin. Decision-19's atomic bridge belongs to this sparse
    // metadata VM, not the running parent's tags or dispatch. Live parent SMC
    // remains deferred until detach (upstream sparse bridge: op-xe1.26.33).
    for &page in code_pages {
        let i = writable_code.partition_point(|&(begin, _)| begin <= page);
        if i != 0 && page < writable_code[i - 1].1 {
            vm.mem.mark_code(page, 1);
        }
    }
    vm.mem.set_host_fault_recovery(true);
    Ok(vm)
}

extern "C" {
    fn orbis_xlate_child_upcall();
    fn orbis_xlate_child_trampoline();
}

pub unsafe fn create(
    process: &crate::lifecycle::Process,
    start: XiStart,
    flags: u64,
    seed: CpuSnapshot,
    ctx: *mut XiCtx,
) -> Result<(), u64> {
    if let Err(error) = create_inner(process, start, flags, seed, ctx) {
        preparation_failed(ctx, error, sys::report);
    }
    Ok(())
}

unsafe fn create_inner(
    process: &crate::lifecycle::Process,
    start: XiStart,
    flags: u64,
    seed: CpuSnapshot,
    ctx: *mut XiCtx,
) -> Result<(), PreparationError> {
    // Dispatch captured the complete calling CPU at the guest SYSCALL exit,
    // before preparation controls or allocations can touch the XI mailbox.
    let _creation = CREATION.lock().unwrap();
    let parent_vm = process.retain_vm();
    if !valid_flags(flags) {
        return Err(PreparationError::at(PREP_FLAGS)(22));
    }
    let mut records = RECORDS.lock().unwrap();
    reconcile(&mut records).map_err(PreparationError::at(PREP_POLL))?;
    let metadata = snapshot(&start, &seed, &process.child_code_pages())?;
    let stack = Mapping::stack(STACK).map_err(PreparationError::at(PREP_STACK))?;
    let upcall =
        Mapping::stack(u64::from(XI_HOST_STACK_SIZE)).map_err(PreparationError::at(PREP_UPCALL))?;
    let mut cpu = fork_cpu(&seed);
    let child_ctx = child_context(&mut cpu);
    // The Box address is stable, and Record drops the view before metadata.
    // Actual guest mappings are kept stable by the VM syscall exclusion above.
    let view = core::mem::transmute::<ChildView<'_>, ChildView<'static>>(
        metadata.child_view(CpuMode::Long64),
    );
    let mut packet = Box::new(Packet {
        view,
        arena: ChildArena::new(1024),
        cpu,
        ctx: child_ctx,
        slot: Slot::restricted_child(),
        tls: [0; 8],
        start,
        registration: XiRegistration::default(),
    });
    packet.slot.child_rip(&packet.cpu.rip);
    packet.tls[0] = &packet.slot as *const Slot as u64;
    packet.registration = XiRegistration {
        xr_size: core::mem::size_of::<XiRegistration>() as u32,
        xr_version: XI_VERSION,
        xr_ctx: &mut packet.ctx as *mut XiCtx as u64,
        xr_slot: &packet.slot as *const Slot as u64,
        xr_slot_size: u64::from(XI_HOST_SLOT_SIZE),
        xr_upcall: orbis_xlate_child_upcall as *const () as u64,
        xr_trampoline: orbis_xlate_child_trampoline as *const () as u64,
        xr_host_stack_lo: upcall.base + PAGE,
        xr_host_stack_size: u64::from(XI_HOST_STACK_SIZE),
        ..XiRegistration::default()
    };
    let request = XiChild {
        xch_size: core::mem::size_of::<XiChild>() as u32,
        xch_version: XI_VERSION,
        xch_flags: flags,
        xch_entry: child_entry as *const () as u64,
        xch_arg: packet.as_mut() as *mut Packet as u64,
        xch_stack: stack.base + PAGE,
        xch_stack_size: STACK,
        xch_tls: packet.tls.as_ptr() as u64,
        xch_registration: &packet.registration as *const XiRegistration as u64,
        xch_start_out: &mut packet.start as *mut XiStart as u64,
    };
    // Publish a durable parent owner before making the child runnable. No
    // potentially allocating Vec growth or other fallible work after CREATE.
    records.reserve(1);
    let mut record = Record {
        packet: Box::into_raw(packet) as usize,
        pid: 0,
        parent_vm,
        _snapshot: metadata,
        _stack: stack,
        _upcall: upcall,
    };
    match control(
        XI_CTL_CHILD_CREATE,
        [
            u64::from(XI_VERSION),
            &request as *const XiChild as u64,
            core::mem::size_of::<XiChild>() as u64,
            0,
            0,
            0,
        ],
    ) {
        Ok(pid) => {
            record.pid = pid;
            records.push(record);
            complete(ctx, pid, false);
        }
        Err(error) => {
            drop(record);
            return Err(PreparationError::at(PREP_CREATE)(error));
        }
    }
    Ok(())
}
unsafe fn preparation_failed(
    ctx: *mut XiCtx,
    error: PreparationError,
    report: impl FnOnce(u32, u64, u64, u64),
) {
    // REPORT is unconditional and names the preparation stage; c is errno,
    // never a descriptor pointer. Preserve the ordinary guest errno return.
    report(
        XI_REPORT_CHILD_FAILURE,
        error.reason,
        (*ctx).xc_rip,
        error.errno,
    );
    complete(ctx, error.errno, true);
}
pub(crate) unsafe fn complete(ctx: *mut XiCtx, value: u64, failed: bool) {
    (*ctx).xc_gpr[0] = value;
    (*ctx).xc_gpr[2] = 0;
    (*ctx).xc_rflags = ((*ctx).xc_rflags & !1) | u64::from(failed);
    (*ctx).xc_ret = XI_RET_CONTEXT;
}
fn fail(reason: u64, rip: u64, detail: u64) -> ! {
    sys::report(XI_REPORT_CHILD_FAILURE, reason, rip, detail);
    sys::native_exit(70)
}

/// Same guest return image as copying fork: preserve the calling thread's
/// fieldwise continuation, apply the XI SYSCALL convention, then child retval.
pub(crate) fn fork_cpu(seed: &CpuSnapshot) -> CpuState {
    let mut cpu = CpuState::default();
    seed.restore(&mut cpu);
    // FS/GS come from the same syscall-exit snapshot as the other CPU fields.
    // Exec, thr_new and SET have already updated this CPU. Zero is valid too.
    let flags = cpu.rflags() | 0x200;
    cpu.gpr[0] = 0;
    cpu.gpr[2] = 1;
    cpu.gpr[XI_GPR_RCX as usize] = cpu.gpr[10];
    cpu.gpr[XI_GPR_R11 as usize] = flags;
    cpu.flags.set_flags16((flags & !1) as u16);
    cpu.rflags_system = flags & x86jit_core::state::RFLAGS_SYSTEM_MASK;
    cpu
}

/// CREATE registers this already-published image. xs_fsbase describes process
/// startup, not the caller's current TLS; a fresh registration must use the CPU.
fn child_context(cpu: &mut CpuState) -> XiCtx {
    let mut ctx = publication::new_context();
    let rip = cpu.rip;
    unsafe { publication::publish_cpu(&mut ctx, cpu, rip, false) };
    ctx
}

/// Publish to the child's own registration, then import its full completion.
/// In particular, GET must see inherited FS before SET, and SET-to-zero must
/// replace FS without reviving the inherited value. Ordinary calls preserve GS.
unsafe fn syscall_with(
    cpu: *mut CpuState,
    ctx: *mut XiCtx,
    code: u64,
    args: [u64; 6],
    history: &mut diagnostics::Syscalls,
    forward: impl FnOnce(u64, [u64; 6]),
) -> Result<(), u64> {
    publication::publish_cpu(ctx, &mut *cpu, (*cpu).rip, true);
    // No CPU/context reference spans the synchronous kernel call.
    history.forwarded(code);
    forward((u64::from(XI_TAG_GUEST) << 32) | code, args);
    let image = core::ptr::read_volatile(ctx);
    if image.xc_ret != XI_RET_CONTEXT || image.xc_event_seq != 0 {
        return Err(u64::from(image.xc_ret));
    }
    // Ordinary completion never changes guest FP. Preserve latent x87/AVX.
    (*cpu).gpr = image.xc_gpr;
    (*cpu).rip = image.xc_rip;
    (*cpu).flags.set_flags16(image.xc_rflags as u16);
    (*cpu).rflags_system = image.xc_rflags & x86jit_core::state::RFLAGS_SYSTEM_MASK;
    // Diagnostic for REPORT58: the kernel just copied in parms for a
    // successful SET_FSBASE, so the identity-mapped address is readable.
    // Host tests model guest memory without the identity mapping.
    #[cfg(not(test))]
    if code == 165 && args[0] == 129 && image.xc_rflags & 1 == 0 {
        history.set_parm(core::ptr::read_volatile(args[1] as *const u64));
    }
    history.completed(
        code,
        [args[0], args[1]],
        [image.xc_gpr[0], image.xc_rflags],
        (*cpu).fs_base,
        image.xc_fsbase,
    );
    (*cpu).fs_base = image.xc_fsbase;
    (*cpu).gs_base = image.xc_gsbase;
    Ok(())
}

unsafe extern "C" fn child_entry(packet: *mut Packet) -> ! {
    // First action on the prepared private stack/TLS, before packet/engine use.
    // Exhaustion must exit without entering x86jit or running parent destructors.
    if x86jit_core::mark_shared_address_space_child().is_err() {
        fail(CHILD_PROTOCOL, 0, 4);
    }
    // XI contexts are implicitly kernel-owned across raw calls. Keep raw field
    // pointers, never a mutable Packet/context reference spanning a syscall.
    let ctx = core::ptr::addr_of_mut!((*packet).ctx);
    let mut history = diagnostics::Syscalls::at_entry((*packet).cpu.fs_base);
    loop {
        let rip = (*packet).cpu.rip;
        // This packet owns a distinct slot, registered for the child TID.
        // Hints may outlive their request (notably our own failed exec).
        // Reconcile with K before deciding whether service is terminal.
        (*packet).slot.take_pending();
        publication::publish_cpu(ctx, &mut (*packet).cpu, rip, false);
        if control(XI_CTL_CHECKPOINT, [0; 6]).is_err() {
            fail(CHILD_SERVICE, rip, 1);
        }
        if (*packet).slot.child_service_pending() {
            fail(CHILD_SERVICE, rip, 0);
        }
        match child::step(&(*packet).view, &mut (*packet).cpu, &mut (*packet).arena) {
            ChildStep::Continue => (),
            ChildStep::Syscall {
                instruction_len, ..
            } => {
                let rip = (*packet).cpu.rip;
                if instruction_len != 2 || rip < 2 {
                    fail(CHILD_SYSCALL, rip, 0);
                }
                // The step just fetched these bytes from admitted immutable
                // RAM, and parent mapping changes are excluded. Reject INT80
                // and other gates rather than forwarding them as AMD64 SYSCALL.
                if core::ptr::read_unaligned((rip - 2) as *const u16).to_le() != 0x050f {
                    fail(CHILD_SYSCALL, rip, 0);
                }
                let gpr = (*packet).cpu.gpr;
                let code = gpr[0];
                let args = [gpr[7], gpr[6], gpr[2], gpr[10], gpr[8], gpr[9]];
                if matches!(code, 2 | 66 | 251 | 430 | 431 | 455 | 417)
                    || changes_mappings(code, args)
                {
                    fail(CHILD_SYSCALL, rip, code);
                }
                if let Err(detail) = syscall_with(
                    core::ptr::addr_of_mut!((*packet).cpu),
                    ctx,
                    code,
                    args,
                    &mut history,
                    |number, args| {
                        if code == 59 {
                            arm_exec(rip, args);
                        }
                        sys::syscall6(number, args);
                    },
                ) {
                    fail(CHILD_PROTOCOL, rip, detail);
                }
            }
            ChildStep::Fault(f) => {
                // Stack-only scalars; REPORT copies synchronously, without an
                // owned FaultMetadata conversion or guest memory inspection.
                let evidence = diagnostics::evidence(&f, &(*packet).cpu, history);
                fail(
                    CHILD_FAULT,
                    f.saved_rip,
                    &evidence as *const XiChildFault as u64,
                );
            }
            ChildStep::Refused(why) => fail(refusal_reason(why), (*packet).cpu.rip, 0),
            _ => fail(CHILD_PROTOCOL, (*packet).cpu.rip, 0),
        }
    }
}
/// Use K's existing terminal exec authority, without Process, libthr or locks.
fn arm_exec(rip: u64, args: [u64; 6]) {
    use crate::lifecycle::transaction::{begin, blank, selected};
    let mut d = blank();
    let ctl = |op, d: &mut XiLifecycle| {
        control(
            op,
            [
                u64::from(XI_VERSION),
                d as *mut _ as u64,
                u64::from(XI_LIFECYCLE_SIZE),
                0,
                0,
                0,
            ],
        )
    };
    if ctl(XI_CTL_LIFECYCLE_QUIESCE, &mut d).is_err() {
        fail(CHILD_PROTOCOL, rip, 1);
    }
    d = begin(d.xl_image_epoch, 59, args);
    if ctl(XI_CTL_LIFECYCLE_BEGIN, &mut d).is_err()
        || d.xl_outcome == XI_LIFECYCLE_OUTCOME_SIGNAL_RETRY
    {
        fail(CHILD_PROTOCOL, rip, 2);
    }
    let mut arm = selected(&d);
    arm.xl_flags = XI_LIFECYCLE_F_EXEC_TERMINAL;
    if ctl(XI_CTL_LIFECYCLE_ARM, &mut arm).is_err() {
        fail(CHILD_PROTOCOL, rip, 3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sparse_alloc::allocator_events;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn mapping_exclusion_covers_blockpool_release_and_truncation() {
        assert!(changes_mappings(195, [3, 0, 0, 0, 0, 0]));
        assert!(!changes_mappings(195, [2, 0, 0, 0, 0, 0]));
        for code in [479, 480, 654, 655] {
            assert!(changes_mappings(code, [0; 6]));
        }
        for code in [5, 482, 499] {
            for flags in [0x400, 0x602, 0x200602] {
                let mut args = [0; 6];
                args[if code == 499 { 2 } else { 1 }] = flags;
                assert!(changes_mappings(code, args));
            }
            for flags in [0, 0x202, 0x200202, 0x400_0000_0000] {
                let mut args = [u64::MAX; 6];
                args[if code == 499 { 2 } else { 1 }] = flags;
                assert!(!changes_mappings(code, args));
            }
        }
        for request in [0x80108002, 0x80108015] {
            assert!(changes_mappings(54, [3, request, 0, 0, 0, 0]));
        }
        assert!(!changes_mappings(54, [3, 0x12345678, 0, 0, 0, 0]));
        assert!(!changes_mappings(20, [0; 6]));
    }

    fn memory() -> Vm {
        let mut vm = Vm::with_backend(VmConfig::flat(0x10000), Box::new(InterpreterBackend));
        vm.map(0x1000, 0x1000, Prot::RWX, RegionKind::Ram).unwrap();
        vm.map(0x4000, 0x4000, Prot::RW, RegionKind::Ram).unwrap();
        vm
    }

    #[test]
    fn only_native_detach_reconciles_retires_once_and_then_drops_owners() {
        struct MappingOwner(Arc<AtomicU64>);
        impl Drop for MappingOwner {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
        let counters = RetirementCounters::new();
        for (index, outcome) in [
            SharedChildRetirement::Retired,
            SharedChildRetirement::NotFound,
        ]
        .into_iter()
        .enumerate()
        {
            let drops = Arc::new(AtomicU64::new(0));
            let parent = Arc::new(memory());
            parent.write_bytes(0x4000, &[0xf4]).unwrap(); // authored HLT
            parent.watch_range(0x4000, PAGE);
            let metadata = Box::new(memory());
            metadata.write_bytes(0x1000, &[0x48, 0x89, 0x07]).unwrap();
            let view = unsafe {
                core::mem::transmute::<ChildView<'_>, ChildView<'static>>(
                    metadata.child_view(CpuMode::Long64),
                )
            };
            let mut packet = Box::new(Packet {
                view,
                arena: ChildArena::new(4),
                cpu: CpuState::default(),
                ctx: publication::new_context(),
                slot: Slot::restricted_child(),
                tls: [0; 8],
                start: XiStart::default(),
                registration: XiRegistration::default(),
            });
            // Model a source translated by the running parent after view
            // preparation. The metadata VM's bridge cannot invalidate it.
            let key = x86jit_core::cache::BlockKey::new(0x4000, CpuMode::Long64);
            let mut vcpu = parent.new_vcpu();
            vcpu.set_reg(x86jit_core::Reg::Rip, 0x4000);
            assert!(matches!(vcpu.run(&parent, None), x86jit_core::Exit::Hlt));
            drop(vcpu);
            assert!(parent.cache.get(key).is_some());
            packet.cpu.rip = 0x1000;
            packet.cpu.gpr[7] = 0x4000;
            assert!(matches!(
                child::step(&packet.view, &mut packet.cpu, &mut packet.arena),
                ChildStep::Continue
            ));
            assert_eq!(&*packet.arena.written_pages(), &[4]);
            let pid = 123 + index as u64;
            let mut records = vec![Record {
                packet: Box::into_raw(packet) as usize,
                pid,
                parent_vm: parent.clone(),
                _snapshot: metadata,
                _stack: MappingOwner(drops.clone()),
                _upcall: MappingOwner(drops.clone()),
            }];
            // Failed exec still shares the VM (0). Errors and every value
            // other than exactly 1 must also retain the packet untouched.
            for result in [Ok(0), Err(5), Ok(2), Ok(0)] {
                assert_eq!(
                    reconcile_with(
                        &mut records,
                        |observed| {
                            assert_eq!(observed, pid);
                            result
                        },
                        |_| panic!("live child retired"),
                        &counters,
                    ),
                    result.map(|_| ())
                );
                assert_eq!(records.len(), 1);
                assert_eq!(drops.load(Ordering::Relaxed), 0);
                assert!(parent.take_dirty_ranges().is_empty());
                assert!(parent.cache.get(key).is_some());
                assert_eq!(counters.snapshot(), [index as u64, 0]);
            }
            let mut retire_calls = 0;
            reconcile_with(
                &mut records,
                |_| Ok(1),
                |observed| {
                    assert_eq!(observed, pid as u32);
                    retire_calls += 1;
                    // Actual final invalidation precedes retirement; owners
                    // and their view/backing are still retained at this point.
                    assert_eq!(parent.take_dirty_ranges(), vec![(0x4000, PAGE)]);
                    assert!(parent.cache.get(key).is_none());
                    assert_eq!(drops.load(Ordering::Relaxed), 0);
                    assert_eq!(Arc::strong_count(&parent), 2);
                    outcome
                },
                &counters,
            )
            .unwrap();
            assert_eq!(retire_calls, 1);
            assert!(records.is_empty());
            assert_eq!(drops.load(Ordering::Relaxed), 2);
            assert_eq!(Arc::strong_count(&parent), 1);
            assert_eq!(counters.snapshot(), [1, index as u64]);
            reconcile_with(
                &mut records,
                |_| panic!("removed child polled again"),
                |_| panic!("removed child retired again"),
                &counters,
            )
            .unwrap();
        }
        counters.reset();
        assert_eq!(counters.snapshot(), [0, 0]);
    }

    // Sparse real backing: the test does not commit hundreds of MiB or invent
    // accessible host addresses. The child uses an identity view of this VM.
    fn sparse_parent(pages: u64) -> Vm {
        let mut vm = Vm::with_backend(
            VmConfig::reserved(pages * PAGE),
            Box::new(InterpreterBackend),
        );
        vm.map(0, PAGE as usize, Prot::RWX, RegionKind::Ram)
            .unwrap();
        vm.map(
            PAGE,
            ((pages - 1) * PAGE) as usize,
            Prot::RWX,
            RegionKind::Ram,
        )
        .unwrap();
        vm
    }

    fn parent_snapshot(parent: &Vm) -> Box<Vm> {
        let base = parent.mem.host_base() as u64;
        let end = base + parent.mem.size();
        let mut queries = 0;
        let metadata = snapshot_with(
            &XiStart {
                xs_w_lo: base,
                xs_w_hi: end,
                ..XiStart::default()
            },
            &CpuSnapshot::save(&CpuState::default()),
            &[base],
            |cursor| {
                queries += 1;
                Ok(if cursor == base {
                    [base, base + PAGE, 7]
                } else if cursor == base + PAGE {
                    [cursor, end, 7]
                } else {
                    assert_eq!(cursor, end);
                    [0; 3]
                })
            },
        )
        .unwrap();
        assert_eq!(queries, 3); // two mappings and end, independent of page count
        metadata
    }

    #[test]
    fn port_strings_remain_allocation_free_helper_refusals() {
        let parent = sparse_parent(4);
        let base = parent.mem.host_base() as u64;
        for code in [
            &[0x6c][..],
            &[0x6e][..],
            &[0xf3, 0x6c][..],
            &[0xf3, 0x6e][..],
        ] {
            parent.write_bytes(0, code).unwrap();
            let metadata = parent_snapshot(&parent);
            let view = metadata.child_view(CpuMode::Long64);
            let mut arena = ChildArena::new(4);
            let mut cpu = CpuState::default();
            cpu.rip = base;
            cpu.gpr[1] = 2;
            let before = cpu.gpr;
            let (result, events) = allocator_events(|| child::step(&view, &mut cpu, &mut arena));
            assert!(matches!(result, ChildStep::Refused(ChildRefusal::Helper)));
            assert_eq!(events, 0);
            assert_eq!((cpu.rip, cpu.gpr), (base, before));
            assert!(cpu.port_string_in.is_none() && cpu.pending_port_in.is_none());
        }
    }

    #[test]
    fn over_old_page_limit_with_wx_steps_shared_bytes_and_refuses_code_store() {
        let parent = sparse_parent(65538);
        let base = parent.mem.host_base() as u64;
        let target = base + parent.mem.size() - PAGE;
        // Authored MOVABS RAX,target; MOV byte [RAX],42; MOVZX EBX,[RAX]; SYSCALL.
        let mut code = vec![0x48, 0xb8];
        code.extend(target.to_le_bytes());
        code.extend([0xc6, 0x00, 42, 0x0f, 0xb6, 0x18, 0x0f, 0x05, 0x88, 0x18]);
        parent.write_bytes(0, &code).unwrap();
        parent.mem.mark_code(0, 1); // modeled parent's existing code tag
        let metadata = parent_snapshot(&parent);
        let view = metadata.child_view(CpuMode::Long64);
        let mut arena = ChildArena::new(4);
        let mut cpu = CpuState::default();
        cpu.rip = base;
        let (_, events) = allocator_events(|| {
            for _ in 0..3 {
                assert!(matches!(
                    child::step(&view, &mut cpu, &mut arena),
                    ChildStep::Continue
                ));
            }
            assert_eq!(cpu.gpr[3], 42);
            assert!(matches!(
                child::step(&view, &mut cpu, &mut arena),
                ChildStep::Syscall { .. }
            ));
        });
        assert_eq!(events, 0);
        assert_eq!(unsafe { *(target as *const u8) }, 42); // shared parent backing
                                                           // The next instruction attempts to modify W+X code. Refuse the step,
                                                           // not process creation, including code never compiled by the parent.
        cpu.gpr[0] = base;
        let rip = cpu.rip;
        let gpr = cpu.gpr;
        let (result, events) = allocator_events(|| child::step(&view, &mut cpu, &mut arena));
        assert!(matches!(
            result,
            ChildStep::Refused(ChildRefusal::CodeStore)
        ));
        assert_eq!(events, 0);
        assert_eq!((cpu.rip, cpu.gpr), (rip, gpr));
        assert_eq!(unsafe { *(base as *const u8) }, code[0]);
        parent.invalidate_written_pages(&arena);
    }

    #[test]
    fn map_permissions_preserve_nx_straddles_holes_and_trap_refusal() {
        let parent = sparse_parent(4);
        let base = parent.mem.host_base() as u64;
        parent.write_bytes(PAGE - 1, &[0x0f]).unwrap();
        parent.write_bytes(PAGE, &[0x05]).unwrap();
        let metadata = snapshot_with(
            &XiStart {
                xs_w_lo: base,
                xs_w_hi: base + 4 * PAGE,
                ..XiStart::default()
            },
            &CpuSnapshot::save(&CpuState::default()),
            &[base],
            |cursor| {
                Ok(match cursor - base {
                    0 => [base, base + PAGE, 7],
                    PAGE => [base + PAGE, base + 2 * PAGE, 3],
                    x if x == 2 * PAGE => [base + 3 * PAGE, base + 4 * PAGE, 7 | XI_CHILD_MAP_TRAP],
                    _ => [0; 3],
                })
            },
        )
        .unwrap();
        let view = metadata.child_view(CpuMode::Long64);
        let mut arena = ChildArena::new(4);
        let mut cpu = CpuState::default();
        for (rip, present) in [(base + PAGE - 1, true), (base + 2 * PAGE, false)] {
            cpu.rip = rip;
            let (result, events) = allocator_events(|| child::step(&view, &mut cpu, &mut arena));
            let ChildStep::Fault(f) = result else {
                panic!("fetch fault required")
            };
            assert_eq!(events, 0);
            assert_eq!(cpu.rip, rip);
            let projection = f.projection.unwrap();
            assert!(projection.is_fetch());
            assert_eq!(
                projection.error_code(),
                x86jit_core::fault::ErrorCode::bits(u32::from(present), 1)
            );
        }
        cpu.rip = base + 3 * PAGE;
        assert!(matches!(
            child::step(&view, &mut cpu, &mut arena),
            ChildStep::Refused(ChildRefusal::Mmio)
        ));
    }

    #[test]
    fn distant_readonly_code_needs_no_widened_code_tag_scan() {
        let parent = sparse_parent(2);
        let base = parent.mem.host_base() as u64;
        let top = 1 << 47;
        parent.write_bytes(0, &[0x0f, 0x05]).unwrap();
        let metadata = snapshot_with(
            &XiStart {
                xs_w_lo: 0x10000,
                xs_w_hi: top,
                ..XiStart::default()
            },
            &CpuSnapshot::save(&CpuState::default()),
            &[base, top - PAGE],
            |cursor| {
                Ok(if cursor <= base {
                    [base, base + 2 * PAGE, 7]
                } else if cursor < top {
                    [top - PAGE, top, 5]
                } else {
                    [0; 3]
                })
            },
        )
        .unwrap();
        let view = metadata.child_view(CpuMode::Long64);
        let mut arena = ChildArena::new(4);
        let mut cpu = CpuState::default();
        cpu.rip = base;
        assert!(matches!(
            child::step(&view, &mut cpu, &mut arena),
            ChildStep::Syscall { .. }
        ));
    }

    #[test]
    fn preparation_failures_report_stage_and_errno_before_guest_completion() {
        let seed = CpuSnapshot::save(&CpuState::default());
        let start = XiStart {
            xs_w_lo: 0x10000,
            xs_w_hi: 0x20000,
            ..XiStart::default()
        };
        for (next, reason, errno) in [
            (Err(5), PREP_MAP_QUERY, 5),
            (Ok([0x10000, 0x10001, 3]), PREP_MAP_LAYOUT, 92),
        ] {
            let error = match snapshot_with(&start, &seed, &[], |_| next) {
                Err(e) => e,
                Ok(_) => panic!("invalid snapshot accepted"),
            };
            assert_eq!((error.reason, error.errno), (reason, errno));
        }
        for reason in [
            PREP_FLAGS,
            PREP_MAP_QUERY,
            PREP_MAP_LAYOUT,
            PREP_METADATA,
            PREP_STACK,
            PREP_UPCALL,
            PREP_CREATE,
            PREP_POLL,
        ] {
            let mut ctx = publication::new_context();
            ctx.xc_rip = 0x1234;
            let ((), events) = allocator_events(|| unsafe {
                preparation_failed(
                    &mut ctx,
                    PreparationError { reason, errno: 45 },
                    |kind, a, b, c| {
                        assert_eq!(
                            (kind, a, b, c),
                            (XI_REPORT_CHILD_FAILURE, reason, 0x1234, 45)
                        );
                    },
                );
            });
            assert_eq!(events, 0);
            assert_eq!(
                (ctx.xc_gpr[0], ctx.xc_rflags & 1, ctx.xc_ret),
                (45, 1, XI_RET_CONTEXT)
            );
        }
    }

    #[test]
    #[ignore = "host timing experiment; run explicitly with --ignored --nocapture"]
    fn creation_cost_scaling() {
        use std::time::Instant;
        // Fixed mapping count, varying untouched RAM. Include metadata, view,
        // CPU and arena in preparation; exclude teardown and actual execution.
        for pages in [716, 16496, 65538, 262144] {
            let parent = sparse_parent(pages);
            let mut samples = Vec::new();
            for _ in 0..7 {
                let start = Instant::now();
                let metadata = parent_snapshot(&parent);
                let view = metadata.child_view(CpuMode::Long64);
                let arena = ChildArena::new(1024);
                let cpu = fork_cpu(&CpuSnapshot::save(&CpuState::default()));
                std::hint::black_box((&view, &arena, &cpu));
                samples.push(start.elapsed());
            }
            samples.sort();
            eprintln!(
                "child-create pages={pages} regions=2 wx_pages={pages} inherited_code_pages=1 median_us={}",
                samples[3].as_micros()
            );
        }
    }

    #[test]
    fn rfork_seed_matches_copying_publication_and_inherits_calling_thread_state() {
        let mut caller = CpuState::default();
        caller.gpr = core::array::from_fn(|i| 0x5000 + i as u64 * 16);
        caller.rip = 0x1002; // post-SYSCALL, already advanced by the engine
        caller.fs_base = 0x6000;
        caller.gs_base = 0x7000;
        caller.flags.set_flags16(0xcd7); // include CF, DF and arithmetic flags
        caller.rflags_system = 0x100; // TF; publication supplies user IF
        caller.mxcsr = 0x5fbf;
        caller.fpu_cw = 0xb7f;
        caller.fpu_fip = 0x1110;
        caller.fpu_fdp = 0x2220;
        caller.fpr[7] = [0x33; 10];
        caller.xmm[15] = 0x4440;
        caller.ymm_hi[15] = 0x5550;
        let before = format!("{caller:?}");
        let mut child = fork_cpu(&CpuSnapshot::save(&caller));
        assert_eq!(format!("{caller:?}"), before);

        // M3t-3 rebuild restores CpuSnapshot then imports K's full child XI
        // completion. Model its publication/retval without canonicalizing FP.
        let mut copied = CpuState::default();
        CpuSnapshot::save(&caller).restore(&mut copied);
        let mut image = publication::new_context();
        unsafe { publication::publish_cpu(&mut image, &mut copied, caller.rip, true) };
        image.xc_gpr[0] = 0;
        image.xc_gpr[2] = 1;
        image.xc_rflags &= !1;
        assert_eq!(child.gpr, image.xc_gpr);
        assert_eq!(child.rip, image.xc_rip);
        assert_eq!(child.rflags(), image.xc_rflags);
        assert_eq!(
            (child.fs_base, child.gs_base),
            (image.xc_fsbase, image.xc_gsbase)
        );
        assert_eq!((child.mxcsr, child.fpu_cw), (caller.mxcsr, caller.fpu_cw));
        assert_eq!(child.fpr, caller.fpr);
        assert_eq!(
            (child.fpu_fip, child.fpu_fdp),
            (caller.fpu_fip, caller.fpu_fdp)
        );
        assert_eq!((child.xmm, child.ymm_hi), (caller.xmm, caller.ymm_hi));
        unsafe { publication::publish_cpu(&mut image, &mut child, caller.rip, false) };
        assert_eq!((image.xc_fsbase, image.xc_gsbase), (0x6000, 0x7000));
    }

    #[test]
    fn child_registration_and_syscall_round_trips_preserve_tls_and_import_set() {
        // Both SET-created main TLS and thr_new TLS feed the same child CPU.
        for inherited in [0x4000, 0x5000] {
            for gs in [0, 0x6000] {
                let vm = memory();
                // Authored FS:[0x10] load, GS:[0x10] load, SYSCALL.
                vm.write_bytes(
                    0x1000,
                    &[
                        0x64, 0x48, 0x8b, 0x1c, 0x25, 0x10, 0, 0, 0, 0x65, 0x48, 0x8b, 0x2c, 0x25,
                        0x10, 0, 0, 0, 0x0f, 0x05,
                    ],
                )
                .unwrap();
                for base in [0x4000, 0x5000, 0x6000, 0x7000] {
                    vm.write_bytes(base + 0x10, &(base * 17u64).to_le_bytes())
                        .unwrap();
                }
                let view = vm.child_view(CpuMode::Long64);
                let mut arena = ChildArena::new(8);
                let mut caller = CpuState::default();
                caller.fs_base = inherited;
                caller.gs_base = gs;
                caller.rip = 0x1000;
                caller.fpu_fcs = 0x33;
                caller.fpu_fip = 0x1234;
                caller.ymm_hi[15] = u128::MAX;
                let seed = CpuSnapshot::save(&caller);
                let mut cpu = fork_cpu(&seed);
                let mut ctx = child_context(&mut cpu);
                // This is the context handed to CREATE, before its first call.
                assert_eq!((ctx.xc_fsbase, ctx.xc_gsbase), (inherited, gs));
                let mut history = diagnostics::Syscalls::default();
                let mut expected = inherited;
                for (index, (code, op, base)) in [
                    (20, 0, 0),
                    (165, 128, inherited),
                    (340, 1, 0),
                    (6, 0, 0), // errno also retains both bases
                    (165, 129, 0x7000),
                    (165, 128, 0x7000),
                    (165, 129, 0),
                    (165, 128, 0),
                    (165, 129, inherited),
                    (165, 128, inherited),
                ]
                .into_iter()
                .enumerate()
                {
                    // Execute real restricted-child loads before and after
                    // completions; zero FS is checked through GET, not loaded.
                    if expected != 0 {
                        cpu.rip = 0x1000;
                        assert!(matches!(
                            child::step(&view, &mut cpu, &mut arena),
                            ChildStep::Continue
                        ));
                        assert_eq!(cpu.gpr[3], expected * 17);
                    }
                    if gs != 0 {
                        cpu.rip = 0x1009;
                        assert!(matches!(
                            child::step(&view, &mut cpu, &mut arena),
                            ChildStep::Continue
                        ));
                        assert_eq!(cpu.gpr[5], gs * 17);
                    }
                    cpu.rip = 0x1012;
                    cpu.gpr[0] = code;
                    cpu.gpr[7] = op;
                    cpu.gpr[6] = 0x7800;
                    assert!(matches!(
                        child::step(&view, &mut cpu, &mut arena),
                        ChildStep::Syscall {
                            instruction_len: 2,
                            ..
                        }
                    ));
                    let gpr = cpu.gpr;
                    let args = [gpr[7], gpr[6], gpr[2], gpr[10], gpr[8], gpr[9]];
                    let ctx_ptr = &mut ctx as *mut XiCtx;
                    let (_, allocations) = allocator_events(|| unsafe {
                        syscall_with(
                            &mut cpu,
                            ctx_ptr,
                            code,
                            args,
                            &mut history,
                            |number, args| {
                                assert_eq!(number, (u64::from(XI_TAG_GUEST) << 32) | code);
                                assert_eq!(args[0], op);
                                let mut image = core::ptr::read_volatile(ctx_ptr);
                                assert_eq!((image.xc_fsbase, image.xc_gsbase), (expected, gs));
                                assert_eq!(image.xc_ret, 0);
                                assert_eq!(
                                    (image.xc_gpr[0], image.xc_state_kind),
                                    (code, XI_STATE_SYSCALL)
                                );
                                if code == 165 {
                                    if op == 129 {
                                        image.xc_fsbase = base;
                                    } else {
                                        assert_eq!(image.xc_fsbase, base); // kernel GET source
                                    }
                                }
                                // Model K's full completion; never use native TLS.
                                image.xc_gpr[0] = if code == 20 {
                                    321
                                } else if code == 6 {
                                    9
                                } else {
                                    0
                                };
                                image.xc_rflags = (image.xc_rflags & !1) | u64::from(code == 6);
                                image.xc_ret = XI_RET_CONTEXT;
                                core::ptr::write_volatile(ctx_ptr, image);
                            },
                        )
                        .unwrap();
                    });
                    assert_eq!(allocations, 0);
                    if code == 165 && op == 129 {
                        expected = base;
                    }
                    assert_eq!((cpu.fs_base, cpu.gs_base), (expected, gs));
                    assert_eq!(cpu.rflags() & 1, u64::from(code == 6));
                    assert_eq!(
                        (cpu.fpu_fcs, cpu.fpu_fip, cpu.ymm_hi[15]),
                        (0x33, 0x1234, u128::MAX)
                    );
                    // A fault after the completion must carry actual history.
                    cpu.rip = 0x9000;
                    let ChildStep::Fault(f) = child::step(&view, &mut cpu, &mut arena) else {
                        panic!("fault required")
                    };
                    let d = diagnostics::evidence(&f, &cpu, history);
                    assert_eq!((d.syscall_count, d.last_syscall), (index as u64 + 1, code));
                }
                cpu.rip = 0x1000;
                assert!(matches!(
                    child::step(&view, &mut cpu, &mut arena),
                    ChildStep::Continue
                ));
                assert_eq!(cpu.gpr[3], inherited * 17);
                assert_eq!((caller.fs_base, caller.gs_base), (inherited, gs));
            }
        }
    }

    #[test]
    fn fresh_child_snapshot_sees_late_tls_and_stack_with_inherited_fs_gs() {
        #[repr(align(4096))]
        struct Backing([u8; 0x5000]);
        let mut backing = Box::new(Backing([0; 0x5000]));
        let base = backing.0.as_mut_ptr() as u64;
        // Authored MOV RAX,FS:[0]; MOV RBX,GS:[8]; PUSH RAX.
        let code = [
            0x64, 0x48, 0x8b, 0x04, 0x25, 0, 0, 0, 0, 0x65, 0x48, 0x8b, 0x1c, 0x25, 8, 0, 0, 0,
            0x50,
        ];
        backing.0[..code.len()].copy_from_slice(&code);
        backing.0[0x2000..0x2008].copy_from_slice(&0x1234u64.to_le_bytes());
        backing.0[0x2008..0x2010].copy_from_slice(&0x5678u64.to_le_bytes());
        let start = XiStart {
            xs_w_lo: base,
            xs_w_hi: base + 0x5000,
            ..XiStart::default()
        };
        let mut caller = CpuState::default();
        caller.rip = base;
        caller.fs_base = base + 0x2000;
        caller.gs_base = base + 0x2000;
        caller.gpr[4] = base + 0x4000;
        let seed = CpuSnapshot::save(&caller);
        let maps = |late: bool, cursor| {
            if cursor <= base {
                Ok([base, base + 0x1000, 5])
            } else if late && cursor <= base + 0x2000 {
                Ok([base + 0x2000, base + 0x4000, 3])
            } else {
                Ok([0; 3])
            }
        };
        let old = snapshot_with(&start, &seed, &[], |c| maps(false, c)).unwrap();
        let current = snapshot_with(&start, &seed, &[], |c| maps(true, c)).unwrap();
        let mut arena = ChildArena::new(4);
        let mut child = fork_cpu(&seed);
        let old_view = old.child_view(CpuMode::Long64);
        assert!(matches!(
            child::step(&old_view, &mut child, &mut arena),
            ChildStep::Fault(_)
        ));
        let view = current.child_view(CpuMode::Long64);
        child = fork_cpu(&seed);
        let (_, events) = allocator_events(|| {
            for _ in 0..3 {
                assert!(matches!(
                    child::step(&view, &mut child, &mut arena),
                    ChildStep::Continue
                ));
            }
        });
        assert_eq!(events, 0);
        assert_eq!(
            (child.gpr[0], child.gpr[3], child.gpr[4]),
            (0x1234, 0x5678, base + 0x3ff8)
        );
        assert_eq!(&backing.0[0x3ff8..0x4000], &0x1234u64.to_le_bytes());
        assert_eq!(
            (child.fs_base, child.gs_base),
            (caller.fs_base, caller.gs_base)
        );
    }

    #[test]
    fn fault_diagnostics_keep_read_write_fetch_and_unknown_evidence_without_allocating() {
        use x86jit_core::{ErrorCode, HostFaultPlatform, Knowledge, RawHostFault};
        for (code, rip, access) in [
            (&[0x48, 0x8b, 0x07][..], 0x1000, 1),
            (&[0x48, 0x89, 0x07][..], 0x1000, 2),
            (&[0x90][..], 0x9000, 4),
        ] {
            let vm = memory();
            vm.write_bytes(0x1000, code).unwrap();
            let view = vm.child_view(CpuMode::Long64);
            let mut arena = ChildArena::new(4);
            let mut cpu = CpuState::default();
            cpu.rip = rip;
            cpu.gpr[7] = 0x9000;
            cpu.gpr[4] = 0x7000;
            cpu.fs_base = 0x5000;
            cpu.gs_base = 0x6000;
            let ChildStep::Fault(mut f) = child::step(&view, &mut cpu, &mut arena) else {
                panic!("fault required")
            };
            let (d, events) = allocator_events(|| {
                diagnostics::evidence(&f, &cpu, diagnostics::Syscalls::default())
            });
            assert_eq!(events, 0);
            assert_eq!((d.syscall_count, d.last_syscall), (0, 0));
            assert_eq!(
                (d.address, d.access, d.transfer_access),
                (0x9000, access, access)
            );
            assert_eq!(d.known & 0xe4, 0xe4);
            assert_eq!(
                (d.instruction_rip, d.fs_base, d.gs_base, d.rsp),
                (rip, 0x5000, 0x6000, 0x7000)
            );
            assert_eq!((d.error_kind, d.projection), (0, 1)); // map evidence is not architectural #PF
            assert_eq!(d.projection_fetch, u64::from(access == 4));
            f.address = Knowledge::Unknown;
            f.vector = Knowledge::Known(0);
            f.instruction_len = Knowledge::NotApplicable;
            f.error_code = ErrorCode::bits(0, 7);
            let mut raw = RawHostFault::new(HostFaultPlatform::FreeBsdAarch64);
            raw.error_code = Some(0);
            raw.esr = Some(0x96000004);
            raw.signal_code = Some(-1);
            f.raw_host_fault = Some(raw);
            let d = diagnostics::evidence(&f, &cpu, diagnostics::Syscalls::default());
            assert_eq!(d.known & 5, 1); // vector zero known; address unknown
            assert_eq!(d.not_applicable & 2, 2);
            assert_eq!((d.error_kind, d.error, d.error_mask), (2, 0, 7));
            assert_eq!((d.raw, d.raw_platform, d.raw_known), (1, 5, 2 | 8 | 32));
            assert_eq!(
                (d.raw_error, d.raw_esr, d.raw_signal_code),
                (0, 0x96000004, u64::MAX)
            );
        }
    }

    #[test]
    fn fault_diagnostics_preserve_rep_restart_progress() {
        let vm = memory();
        vm.write_bytes(0x1000, &[0xf3, 0x48, 0xab]).unwrap(); // REP STOSQ
        let view = vm.child_view(CpuMode::Long64);
        let mut arena = ChildArena::new(4);
        let mut cpu = CpuState::default();
        cpu.rip = 0x1000;
        cpu.gpr[7] = 0x7ff8;
        cpu.gpr[1] = 2;
        let ChildStep::Fault(f) = child::step(&view, &mut cpu, &mut arena) else {
            panic!("REP must fault on its second transfer")
        };
        let (d, events) =
            allocator_events(|| diagnostics::evidence(&f, &cpu, diagnostics::Syscalls::default()));
        assert_eq!(events, 0);
        assert_eq!((d.address, d.rep, d.registers), (0x8000, 1, 3));
        assert_eq!(
            (d.rep_destination, d.rep_remaining),
            (cpu.gpr[7], cpu.gpr[1])
        );
        assert_eq!(
            (d.rep_address_bits, d.rep_element_size, d.rep_df, d.rep_op),
            (64, 8, 0, 2)
        );
        assert_eq!(&*arena.written_pages(), &[7]);
    }

    #[test]
    fn rep_shared_writes_syscall_and_xi_publication_use_no_allocator() {
        let vm = memory();
        // Authored REP STOSQ; REP MOVSQ; SYSCALL.
        vm.write_bytes(0x1000, &[0xf3, 0x48, 0xab, 0xf3, 0x48, 0xa5, 0x0f, 0x05])
            .unwrap();
        vm.mem.mark_code(0x1000, 1);
        let view = vm.child_view(CpuMode::Long64);
        let mut arena = ChildArena::new(4);
        let mut cpu = CpuState::default();
        cpu.rip = 0x1000;
        cpu.gpr[0] = 0x0123_4567_89ab_cdef;
        cpu.gpr[1] = 8;
        cpu.gpr[7] = 0x4000;
        let (result, events) = allocator_events(|| child::step(&view, &mut cpu, &mut arena));
        assert_eq!(events, 0);
        assert!(matches!(result, ChildStep::Continue));
        assert_eq!((cpu.rip, cpu.gpr[1], cpu.gpr[7]), (0x1003, 0, 0x4040));
        cpu.gpr[6] = 0x4000;
        cpu.gpr[7] = 0x5000;
        cpu.gpr[1] = 8;
        let (result, events) = allocator_events(|| child::step(&view, &mut cpu, &mut arena));
        assert_eq!(events, 0);
        assert!(matches!(result, ChildStep::Continue));
        let mut bytes = [0; 64];
        vm.read_bytes(0x5000, &mut bytes).unwrap();
        for chunk in bytes.chunks_exact(8) {
            assert_eq!(chunk, &0x0123_4567_89ab_cdefu64.to_le_bytes());
        }
        assert_eq!(&*arena.written_pages(), &[4, 5]);
        cpu.gpr[0] = 20;
        let mut ctx = publication::new_context();
        let (result, events) = allocator_events(|| {
            let result = child::step(&view, &mut cpu, &mut arena);
            let rip = cpu.rip;
            unsafe {
                publication::publish_cpu(&mut ctx, &mut cpu, rip, true);
            }
            result
        });
        assert_eq!(events, 0);
        assert!(matches!(
            result,
            ChildStep::Syscall {
                instruction_len: 2,
                ..
            }
        ));
        assert_eq!(
            (ctx.xc_gpr[0], ctx.xc_rip, ctx.xc_flags),
            (20, 0x1008, XI_CTX_FP)
        );
        vm.invalidate_written_pages(&arena);
    }

    #[test]
    fn upstream_refusals_have_stable_diagnostics_and_no_side_effects() {
        for (bytes, reason) in [
            (&[0xd9, 0xe8][..], 1),       // x87 FLD1
            (&[0x0f, 0xae, 0x07][..], 2), // FXSAVE [RDI]
            (&[0x0f, 0xa2][..], 4),       // CPUID
            (&[0x0f, 0x31][..], 4),       // RDTSC
            (&[0x48, 0x89, 0x07][..], 6), // store to executable page
        ] {
            let vm = memory();
            vm.write_bytes(0x1000, bytes).unwrap();
            vm.mem.mark_code(0x1000, 1);
            let view = vm.child_view(CpuMode::Long64);
            let mut arena = ChildArena::new(4);
            let mut cpu = CpuState::default();
            cpu.rip = 0x1000;
            cpu.gpr[7] = 0x1000;
            let before = format!("{cpu:?}");
            let (result, events) = allocator_events(|| child::step(&view, &mut cpu, &mut arena));
            assert_eq!(events, 0);
            let ChildStep::Refused(why) = result else {
                panic!("{result:?}");
            };
            assert_eq!(refusal_reason(why), reason);
            assert_eq!(format!("{cpu:?}"), before);
            assert!(arena.written_pages().is_empty());
        }
    }

    #[test]
    fn locked_child_steps_commit_without_allocating_and_keep_alignment_refusals() {
        for bytes in [
            &[0xf0, 0x48, 0x0f, 0xc1, 0x07][..], // LOCK XADD [RDI],RAX
            &[0xf0, 0x48, 0x0f, 0xb1, 0x1f][..], // LOCK CMPXCHG [RDI],RBX
        ] {
            for address in [0x4000, 0x4001, 0x403f, 0x4fff] {
                let admitted =
                    address == 0x4000 || (address == 0x4001 && !cfg!(target_arch = "aarch64"));
                let vm = memory();
                vm.write_bytes(0x1000, bytes).unwrap();
                vm.write_bytes(address, &7u64.to_le_bytes()).unwrap();
                let view = vm.child_view(CpuMode::Long64);
                let mut arena = ChildArena::new(4);
                let mut cpu = CpuState::default();
                cpu.rip = 0x1000;
                cpu.gpr[0] = 7;
                cpu.gpr[3] = 14;
                // Crossing a cache line/page is refused on either host;
                // an otherwise contained unaligned operand is refused on arm64.
                cpu.gpr[7] = address;
                let before = format!("{cpu:?}");
                let (result, events) =
                    allocator_events(|| child::step(&view, &mut cpu, &mut arena));
                assert_eq!(events, 0);
                if admitted {
                    assert!(matches!(result, ChildStep::Continue));
                    let mut value = [0; 8];
                    vm.read_bytes(address, &mut value).unwrap();
                    assert_eq!(u64::from_le_bytes(value), 14);
                    assert_eq!(&*arena.written_pages(), &[4]);
                } else {
                    let ChildStep::Refused(why) = result else {
                        panic!("{result:?}")
                    };
                    assert_eq!(refusal_reason(why), 10);
                    assert_eq!(format!("{cpu:?}"), before);
                    assert!(arena.written_pages().is_empty());
                }
            }
        }
    }

    #[test]
    fn faulting_child_store_does_not_invalidate_an_unwritten_page() {
        let vm = memory();
        vm.write_bytes(0x1000, &[0xc5, 0xfc, 0x11, 0x07]).unwrap(); // VMOVUPS [RDI],YMM0
        let view = vm.child_view(CpuMode::Long64);
        let mut arena = ChildArena::new(1);
        let mut cpu = CpuState::default();
        cpu.rip = 0x1000;
        cpu.gpr[7] = 0x7ff0; // split vector store reaches an unmapped page
        let (result, events) = allocator_events(|| child::step(&view, &mut cpu, &mut arena));
        assert_eq!(events, 0);
        assert!(matches!(result, ChildStep::Fault(_)));
        assert!(arena.written_pages().is_empty());
        // The same arena must still record the following successful store.
        cpu.gpr[7] = 0x4000;
        let (result, events) = allocator_events(|| child::step(&view, &mut cpu, &mut arena));
        assert_eq!(events, 0);
        assert!(matches!(result, ChildStep::Continue));
        assert_eq!(&*arena.written_pages(), &[4]);
    }

    #[test]
    fn complete_seed_keeps_tls_vectors_and_latent_x87() {
        let mut cpu = CpuState::default();
        cpu.fs_base = 0x1234;
        cpu.gs_base = 0x5678;
        cpu.mxcsr = 0x9fc0;
        cpu.ymm_hi[15] = u128::MAX;
        cpu.xmm[5] = 17;
        cpu.fpr[3] = [0x55; 10];
        cpu.fpu_fip = 0x1122;
        cpu.fpu_fdp = 0x3344;
        cpu.fpu_fop = 0x77;
        cpu.fpu_fcs = 0x33;
        cpu.fpu_fds = 0x44;
        let seed = CpuSnapshot::save(&cpu);
        let mut child = CpuState::default();
        seed.restore(&mut child);
        assert_eq!(format!("{child:?}"), format!("{cpu:?}"));
        let mut ctx = publication::new_context();
        let (_, events) = allocator_events(|| unsafe {
            publication::publish_cpu(&mut ctx, &mut child, 0x1000, false);
        });
        assert_eq!(events, 0);
        assert_eq!(
            (child.fpu_fip, child.fpu_fdp, child.fpu_fop),
            (0x1122, 0x3344, 0x77)
        );
        assert_eq!((ctx.xc_fsbase, ctx.xc_gsbase), (0x1234, 0x5678));
        unsafe {
            complete(&mut ctx, 321, false);
        }
        assert_eq!(
            (ctx.xc_gpr[0], ctx.xc_gpr[2], ctx.xc_ret),
            (321, 0, XI_RET_CONTEXT)
        );
    }
}
