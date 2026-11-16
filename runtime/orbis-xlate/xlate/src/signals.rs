// SPDX-License-Identifier: BSD-2-Clause
//! Host transport owns no guest state. Only the dispatcher borrows the vCPU.
use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use x86jit_core::jit_abi::fault::{classify_with_raw_fault, HostFaultKind, HostRegisters};
use x86jit_core::{ExitRequest, HostFaultPlatform, RawHostFault};
use xi_abi::*;

// Private diagnostic categories, not additions to the XI wire enum.
pub const XI_HOST_BAD_EVENT: u32 = 1;
pub const XI_HOST_RECURSION: u32 = 2;
pub const XI_HOST_NOT_OURS: u32 = 3;
pub const XI_HOST_RETURN_FAILED: u32 = 4;
pub const XI_ASYNC_EXIT_UNCONFIRMED: u32 = 5;

/// K reserves this inherited initial-image range as child FINISH's validation
/// output area. It remains mapped by native VM copying, even for a secondary
/// caller; it is never used as that survivor's host stack or continuation.
pub const CHILD_START_OUT: u64 = XI_HOST_STACK_TOP - XI_HOST_FRAME_OFF;

fn child_start_out_disjoint(reg: &XiRegistration, descriptor: u64) -> bool {
    let end = CHILD_START_OUT + core::mem::size_of::<XiStart>() as u64;
    [
        (reg.xr_ctx, core::mem::size_of::<XiCtx>() as u64),
        (reg.xr_slot, u64::from(XI_HOST_SLOT_SIZE)),
        (
            reg.xr_host_stack_lo.saturating_sub(4096),
            u64::from(XI_HOST_STACK_SIZE) + 8192,
        ),
        (descriptor, core::mem::size_of::<XiRegistration>() as u64),
        (reg.xr_upcall, 1),
        (reg.xr_trampoline, 1),
    ]
    .into_iter()
    .all(|(lo, size)| {
        lo.checked_add(size)
            .is_some_and(|hi| lo >= end || hi <= CHILD_START_OUT)
    })
}

/// C initial-exec TLS holds a pointer to this fixed-address, preallocated slot.
/// Never put an owning Arc or a vCPU pointer here. Mirror: host_signal.h.
#[repr(C, align(64))]
pub struct Slot {
    fault: AtomicUsize,
    exit: AtomicUsize,
    pending: AtomicU32,
    depth: AtomicU32,
    tid: AtomicU64,
    sequence: AtomicU64,
    fatal_reason: AtomicU32,
    fatal_count: AtomicU32,
    async_enabled: AtomicU32,
    service: AtomicU32,
    reserved: [u8; 8],
}

#[cfg_attr(not(target_os = "freebsd"), allow(dead_code))]
impl Slot {
    pub(crate) fn new(tid: u64) -> Self {
        Self {
            fault: AtomicUsize::new(0),
            exit: AtomicUsize::new(0),
            pending: AtomicU32::new(0),
            depth: AtomicU32::new(0),
            tid: AtomicU64::new(tid),
            sequence: AtomicU64::new(0),
            fatal_reason: AtomicU32::new(0),
            fatal_count: AtomicU32::new(0),
            async_enabled: AtomicU32::new(0),
            service: AtomicU32::new(1), // startup must first visit K
            reserved: [0; 8],
        }
    }

    pub(crate) fn restricted_child() -> Self {
        let mut slot = Self::new(0); // K publishes the real child TID before runnable.
        slot.reserved[0] = 1;
        slot
    }

    pub(crate) fn child_rip(&self, rip: *const u64) {
        // Child slots use fault as a pointer to their plain guest RIP for fatal
        // transport diagnostics, never an engine FaultHandle.
        self.fault.store(rip as usize, Ordering::Relaxed);
    }

    pub fn service_pending(&self) -> bool {
        self.service.load(Ordering::Acquire) != 0 || self.pending.load(Ordering::Acquire) != 0
    }

    /// Only after this slot's owner has returned from CHECKPOINT. ASYNC is
    /// attention, not durable service: failed exec or a completed suspension
    /// can leave a hint after K has released the request. The restricted child
    /// checkpoints every instruction, so a late hint gets another boundary.
    pub(crate) fn child_service_pending(&self) -> bool {
        self.service.load(Ordering::Acquire) != 0
    }

    pub fn take_pending(&self) -> bool {
        // Coalesced host attention, including suspend-only notifications. This
        // consumes neither the engine exit word nor the kernel's durable gate.
        self.pending.swap(0, Ordering::AcqRel) != 0
    }

    fn clear(&self) {
        self.fault.store(0, Ordering::Release);
        self.exit.store(0, Ordering::Release);
    }

    fn bind(&self, vcpu: &x86jit_core::Vcpu, request: &ExitRequest, confirmed: bool) {
        self.async_enabled
            .store(u32::from(confirmed), Ordering::Relaxed);
        self.exit
            .store(core::ptr::from_ref(request) as usize, Ordering::Release);
        self.fault
            .store(vcpu.fault_handle().as_usize(), Ordering::Release);
        // ASYNC may have arrived while the old handles were cleared. Publish
        // the new request first, then transfer that attention without consuming
        // the hint. Later callbacks see the request and set it themselves.
        if self.pending.load(Ordering::Acquire) != 0 {
            request.request_exit();
        }
    }
}

const _: () = assert!(core::mem::offset_of!(Slot, service) == XI_SERVICE_WORD_OFFSET);
const _: () = assert!(core::mem::size_of::<Slot>() == XI_HOST_SLOT_SIZE as usize);
const _: () = assert!(core::mem::size_of::<HostRegisters>() == 184);

pub fn fault_kind(signo: u32, code: i32) -> HostFaultKind {
    // Pinned stable/15 signal.h and vm_fault_trap, not code > 0.
    match (signo, code) {
        (11, 1 | 2) | (10, 12) => HostFaultKind::Access,
        (10, 1) => HostFaultKind::Alignment,
        _ => HostFaultKind::Unsupported,
    }
}

/// FreeBSD amd64 ucontext prefix, verified against stable/15 ucontext.h.
/// C asserts these offsets against native types in host_signal.c. Read before
/// classify rewrites the saved registers; xh_* carries copied ksiginfo si_*.
/// # Safety
/// The event names the live, initialized native ucontext for this callback.
#[cfg(any(test, target_arch = "x86_64"))]
unsafe fn raw_amd64_fault(event: &XiHostEvent) -> RawHostFault {
    let mc = (event.xh_host_context as *const u8).add(16);
    let mut raw = RawHostFault::new(HostFaultPlatform::FreeBsdX86_64);
    raw.trap_number = Some(u64::from(core::ptr::read_unaligned(
        mc.add(128).cast::<u32>(),
    )));
    raw.error_code = Some(core::ptr::read_unaligned(mc.add(152).cast::<u64>()));
    raw.fault_address = Some(core::ptr::read_unaligned(mc.add(136).cast::<u64>()));
    raw.signal = Some(event.xh_signo as i32);
    raw.signal_code = Some(event.xh_code);
    raw.signal_address = Some(event.xh_addr);
    raw
}

// Private K transport adds ESR/FAR to arm64 mc_spare[0..1].
// Offsets are asserted against native types in host_signal.c.
#[cfg(any(test, target_arch = "aarch64"))]
unsafe fn raw_arm64_fault(event: &XiHostEvent) -> RawHostFault {
    let mc = (event.xh_host_context as *const u8).add(16);
    let mut raw = RawHostFault::new(HostFaultPlatform::FreeBsdAarch64);
    raw.esr = Some(core::ptr::read_unaligned(mc.add(816).cast::<u64>()));
    raw.fault_address = Some(core::ptr::read_unaligned(mc.add(824).cast::<u64>()));
    raw.signal = Some(event.xh_signo as i32);
    raw.signal_code = Some(event.xh_code);
    raw.signal_address = Some(event.xh_addr);
    raw
}
unsafe fn raw_host_fault(event: &XiHostEvent) -> RawHostFault {
    #[cfg(target_arch = "aarch64")]
    {
        raw_arm64_fault(event)
    }
    #[cfg(target_arch = "x86_64")]
    {
        raw_amd64_fault(event)
    }
}

/// Diagnose only a refused classification. The immutable codemap queries are
/// signal-safe. The pin exposes no active-record/frame rejection accessor;
/// keep that final category explicit rather than inventing an engine reason.
fn rejected_fault_reason(handle: usize, pc: usize, kind: HostFaultKind) -> u32 {
    if kind == HostFaultKind::Unsupported {
        0
    } else if handle == 0 {
        1
    } else if !x86jit_core::codemap::contains(pc) {
        2 // Runtime text may be a helper/interpreter; no public fixup lookup.
    } else if x86jit_core::codemap::lookup_trap(pc).is_none() {
        3
    } else if x86jit_core::codemap::lookup_recovery(pc).is_none() {
        4
    } else {
        5
    }
}

fn report_rejected_fault(handle: usize, pc: u64, kind: HostFaultKind, raw: RawHostFault) {
    if raw.platform != HostFaultPlatform::FreeBsdAarch64 {
        return;
    }
    let reason = rejected_fault_reason(handle, pc as usize, kind);
    #[cfg(all(target_os = "freebsd", target_arch = "aarch64", not(test)))]
    crate::sys::report(
        XI_REPORT_A1_HOST_FAULT_BASE + reason,
        pc,
        raw.esr.unwrap_or(0),
        raw.fault_address.unwrap_or(0),
    );
    #[cfg(not(all(target_os = "freebsd", target_arch = "aarch64", not(test))))]
    let _ = reason;
}

/// Called only by the native adapter, on this slot's owner thread. Bounded
/// integer/atomic work; no TLS, allocation, formatting, locking or vCPU borrow.
/// # Safety
/// All pointers are live exclusive native callback storage. Any nonzero handle
/// belongs to a live vCPU on this thread, retained through landing/normal return.
#[no_mangle]
pub unsafe extern "C" fn orbis_xlate_host_event(
    slot: *const Slot,
    event: *const XiHostEvent,
    regs: *mut HostRegisters,
) -> u32 {
    let slot = &*slot;
    if slot.depth.swap(1, Ordering::AcqRel) != 0 {
        return XI_HOST_RECURSION;
    }
    let e = &*event;
    let previous = slot.sequence.load(Ordering::Relaxed);
    if e.xh_size as usize != core::mem::size_of::<XiHostEvent>()
        || e.xh_version != XI_VERSION
        || e.xh_flags != 0
        || e.xh_token == 0
        || e.xh_tid != slot.tid.load(Ordering::Relaxed)
        || previous == u64::MAX
        || e.xh_sequence != previous + 1
        || e.xh_host_context == 0
    {
        return XI_HOST_BAD_EVENT;
    }
    slot.sequence.store(e.xh_sequence, Ordering::Relaxed);
    match e.xh_reason {
        XI_HOST_ASYNC => {
            if e.xh_signo != 0 || e.xh_code != 0 || e.xh_addr != 0 {
                return XI_HOST_BAD_EVENT;
            }
            slot.pending.store(1, Ordering::Release);
            let request = slot.exit.load(Ordering::Acquire) as *const ExitRequest;
            if !request.is_null() {
                // X1 is an explicit build-time acceptance gate. An unbound
                // startup slot needs no engine call: the first drain sees it.
                if slot.async_enabled.load(Ordering::Relaxed) == 0 {
                    return XI_ASYNC_EXIT_UNCONFIRMED;
                }
                (*request).request_exit();
            }
            if slot.reserved[0] == 0 && !regs.is_null() {
                crate::m3_witness::async_site((*regs).pc, e.xh_token);
            }
            0
        }
        XI_HOST_FAULT => {
            let kind = fault_kind(e.xh_signo, e.xh_code);
            if regs.is_null() {
                return XI_HOST_NOT_OURS;
            }
            let regs = &mut *regs;
            let host_pc = regs.pc;
            let raw = raw_host_fault(e);
            if slot.reserved[0] == 1 {
                return if kind != HostFaultKind::Unsupported
                    && x86jit_core::child::classify(host_pc as usize, regs, raw)
                {
                    0
                } else {
                    XI_HOST_NOT_OURS
                };
            }
            let witness = crate::m3_witness::enabled();
            let handle = slot.fault.load(Ordering::Acquire);
            if kind == HostFaultKind::Unsupported {
                report_rejected_fault(handle, host_pc, kind, raw);
                return XI_HOST_NOT_OURS;
            }
            if classify_with_raw_fault(
                handle,
                regs.pc as usize,
                e.xh_addr as usize,
                kind,
                regs,
                raw,
            ) {
                // Exact codemap sites prove materialized compiled execution.
                // A successful non-codemap classification is a routed fixup;
                // this pin cannot distinguish helper Drop from lifter fetch.
                if witness {
                    let site = crate::m3_witness::compiled_fault_site(host_pc);
                    crate::m3_witness::orbis_xlate_m3_recovered(
                        host_pc,
                        site.unwrap_or(0),
                        u64::from(site.is_some()),
                    );
                }
                0
            } else {
                report_rejected_fault(handle, host_pc, kind, raw);
                XI_HOST_NOT_OURS
            }
        }
        _ => XI_HOST_BAD_EVENT,
    }
}

#[cfg(any(test, target_os = "freebsd"))]
#[cfg_attr(test, allow(dead_code))]
mod native {
    use super::*;
    use crate::sys;
    use x86jit_core::Vcpu;

    extern "C" {
        fn orbis_xlate_set_slot(slot: *const Slot);
        fn orbis_xlate_host_upcall(event: *const XiHostEvent);
        fn orbis_xlate_host_trampoline();
    }

    pub struct Transport {
        context: Option<Box<XiCtx>>,
        anchor: Option<Box<u64>>,
        slot: Box<Slot>,
        request: Option<Box<ExitRequest>>,
        mapping: u64,
        registration: Box<XiRegistration>,
        start_out_reservation: Option<(u64, u64)>,
        // A successful registration stays live until guest431/native teardown.
        // On any other terminal path native_exit ends the process without Drop.
    }

    impl Transport {
        pub fn new(ctx: *mut XiCtx) -> Result<Self, u64> {
            let mut tid = 0u64;
            let (err, _, failed) =
                unsafe { sys::syscall6(432, [&raw mut tid as u64, 0, 0, 0, 0, 0]) };
            if failed {
                return Err(err);
            }
            // amd64 FreeBSD PAGE_SIZE is 4096. Guards remain PROT_NONE.
            let (mapping, _, failed) = unsafe {
                sys::syscall6(
                    477,
                    [
                        0,
                        u64::from(XI_HOST_STACK_SIZE) + 8192,
                        0,
                        0x1002,
                        u64::MAX,
                        0,
                    ],
                )
            };
            if failed {
                return Err(mapping);
            }
            let (err, _, failed) = unsafe {
                sys::syscall6(
                    74,
                    [mapping + 4096, u64::from(XI_HOST_STACK_SIZE), 3, 0, 0, 0],
                )
            };
            if failed {
                unsafe {
                    sys::syscall6(
                        73,
                        [mapping, u64::from(XI_HOST_STACK_SIZE) + 8192, 0, 0, 0, 0],
                    );
                }
                return Err(err);
            }
            let slot = Box::new(Slot::new(tid));
            let registration = Box::new(XiRegistration {
                xr_size: core::mem::size_of::<XiRegistration>() as u32,
                xr_version: XI_VERSION,
                xr_ctx: ctx as u64,
                xr_upcall: orbis_xlate_host_upcall as *const () as u64,
                xr_trampoline: orbis_xlate_host_trampoline as *const () as u64,
                xr_host_stack_lo: mapping + 4096,
                xr_host_stack_size: u64::from(XI_HOST_STACK_SIZE),
                xr_slot: core::ptr::from_ref(slot.as_ref()) as u64,
                xr_slot_size: u64::from(XI_HOST_SLOT_SIZE),
                ..XiRegistration::default()
            });
            unsafe {
                orbis_xlate_set_slot(slot.as_ref());
            }
            Ok(Self {
                context: None,
                anchor: None,
                slot,
                request: None,
                mapping,
                registration,
                start_out_reservation: None,
            })
        }

        pub fn new_child(ctx: *mut XiCtx) -> Result<Self, u64> {
            let mut transport = Self::new(ctx)?;
            if !child_start_out_disjoint(
                transport.registration(),
                core::ptr::from_ref(transport.registration()) as u64,
            ) {
                return Err(22);
            }
            // Inventory owns the reservation with this transport. Reclaiming
            // absent sibling resources never unmaps the inherited image stack.
            transport.start_out_reservation =
                Some((CHILD_START_OUT, core::mem::size_of::<XiStart>() as u64));
            Ok(transport)
        }

        pub fn with_anchor(mut self, anchor: Box<u64>) -> Self {
            self.anchor = Some(anchor);
            self
        }

        pub fn with_context(mut self, ctx: Box<XiCtx>) -> Self {
            assert_eq!(
                self.registration.xr_ctx,
                core::ptr::from_ref(ctx.as_ref()) as u64
            );
            self.context = Some(ctx);
            self
        }

        pub fn registration(&self) -> &XiRegistration {
            &self.registration
        }

        pub fn bind(&mut self, vcpu: &Vcpu) {
            assert!(self.request.is_none());
            let request = Box::new(vcpu.exit_request());
            // build.sh records X1 confirmation for its exact reviewed pin.
            let confirmed = option_env!("XLATE_SIGNAL_SAFE_EXIT_CONFIRMED")
                == Some(include_str!("../../X86JIT_COMMIT").trim());
            self.slot.bind(vcpu, &request, confirmed);
            self.request = Some(request);
        }

        pub fn take_pending(&self) -> bool {
            self.slot.take_pending()
        }

        // Must precede vCPU destruction, including normal thread return.
        pub fn clear_handles(&mut self) {
            self.slot.clear();
            self.request = None;
        }
    }

    impl crate::lifecycle::Resources for Transport {
        fn tokens_drained(&self) -> bool {
            self.slot.depth.load(Ordering::Acquire) == 0
        }

        fn context(&self) -> u64 {
            self.registration.xr_ctx
        }
        fn bind(&mut self, cpu: &Vcpu) {
            Transport::bind(self, cpu);
        }
        fn clear_handles(&mut self) {
            Transport::clear_handles(self);
        }
        fn take_pending(&self) -> bool {
            Transport::take_pending(self)
        }
        fn service_pending(&self) -> bool {
            self.slot.service_pending()
        }
        fn registration(&self) -> &XiRegistration {
            Transport::registration(self)
        }
        fn attach_current(&self) {
            unsafe {
                orbis_xlate_set_slot(self.slot.as_ref());
            }
        }
        fn detach_current(&self) {
            unsafe {
                orbis_xlate_set_slot(core::ptr::null());
            }
        }
    }

    impl Drop for Transport {
        fn drop(&mut self) {
            // Caller may drop only before registration/after failed PREPARE,
            // or after successful guest431 has revoked kernel eligibility.
            self.clear_handles();
            unsafe {
                sys::syscall6(
                    73,
                    [
                        self.mapping,
                        u64::from(XI_HOST_STACK_SIZE) + 8192,
                        0,
                        0,
                        0,
                        0,
                    ],
                );
            }
        }
    }
}

#[cfg(any(test, target_os = "freebsd"))]
#[cfg_attr(test, allow(dead_code))]
pub use native::Transport;

#[cfg(test)]
mod tests {
    use super::*;
    use x86jit_core::{Exit, InterpreterBackend, Prot, Reg, RegionKind, Vm, VmConfig};

    #[test]
    fn service_snapshot_and_async_hint_have_independent_lifetimes() {
        let slot = Slot::new(17);
        assert!(slot.service_pending()); // fail closed until first K return
        slot.service.store(0, Ordering::Release);
        assert!(!slot.service_pending());
        // Late ASYNC cannot be lost by a zero snapshot publication.
        slot.pending.store(1, Ordering::Release);
        slot.service.store(0, Ordering::Release);
        assert!(slot.service_pending());
        assert!(slot.take_pending());
        assert!(!slot.service_pending());
        // Consuming a callback hint cannot release a durable ready632 hold.
        slot.service.store(1, Ordering::Release);
        slot.pending.store(1, Ordering::Release);
        assert!(slot.take_pending());
        assert!(slot.service_pending());
    }

    #[test]
    fn shared_child_service_is_owned_and_hints_are_not_requests() {
        let parent = Box::new(Slot::new(17));
        let child = Box::new(Slot::restricted_child());
        assert_ne!(
            parent.as_ref() as *const Slot,
            child.as_ref() as *const Slot
        );
        assert!(child.child_service_pending()); // K must publish before stepping
        child.service.store(0, Ordering::Release); // child's idle CHECKPOINT
        parent.service.store(1, Ordering::Release);
        parent.pending.store(1, Ordering::Release);
        assert!(!child.child_service_pending());
        assert!(!child.take_pending());

        // A child-directed ASYNC can outlive its lifecycle request: the
        // failed exec return releases K's gate but leaves callback attention.
        child.tid.store(19, Ordering::Relaxed);
        let event = XiHostEvent {
            xh_size: core::mem::size_of::<XiHostEvent>() as u32,
            xh_version: XI_VERSION,
            xh_reason: XI_HOST_ASYNC,
            xh_token: 123,
            xh_sequence: 1,
            xh_tid: 19,
            xh_host_context: 0x1000,
            ..XiHostEvent::default()
        };
        assert_eq!(
            unsafe { orbis_xlate_host_event(child.as_ref(), &event, core::ptr::null_mut()) },
            0
        );
        child.service.store(0, Ordering::Release);
        assert!(child.take_pending());
        assert!(!child.child_service_pending());
        // Real child service remains terminal even with no callback hint.
        child.service.store(1, Ordering::Release);
        assert!(!child.take_pending());
        assert!(child.child_service_pending());
        // A hint arriving after the zero snapshot survives to the next
        // per-instruction checkpoint; it cannot modify the parent's slot.
        child.service.store(0, Ordering::Release);
        child.pending.store(1, Ordering::Release);
        assert!(!child.child_service_pending());
        assert!(child.take_pending());
        assert!(parent.take_pending());
        assert!(parent.service_pending());
    }

    #[test]
    fn child_transport_keeps_inherited_host_ap_output_reserved() {
        let reg = XiRegistration {
            xr_ctx: XI_AMD64_BAND_LO,
            xr_slot: XI_AMD64_BAND_LO + 4096,
            xr_host_stack_lo: XI_AMD64_BAND_LO + 16384,
            ..XiRegistration::default()
        };
        assert!(child_start_out_disjoint(&reg, XI_AMD64_BAND_LO + 8192));
        assert!(!child_start_out_disjoint(
            &XiRegistration {
                xr_ctx: CHILD_START_OUT - 64,
                ..reg
            },
            0
        ));
        assert!(!child_start_out_disjoint(&reg, CHILD_START_OUT));
        assert!(!child_start_out_disjoint(
            &XiRegistration {
                xr_slot: u64::MAX - 8,
                ..reg
            },
            0
        ));
    }

    fn hint(sequence: u64) -> XiHostEvent {
        XiHostEvent {
            xh_size: 64,
            xh_version: XI_VERSION,
            xh_reason: XI_HOST_ASYNC,
            xh_token: 0x123,
            xh_sequence: sequence,
            xh_tid: 17,
            xh_host_context: 0x1000,
            ..XiHostEvent::default()
        }
    }

    unsafe fn notify(slot: &Slot, sequence: u64) -> u32 {
        let result = orbis_xlate_host_event(slot, &hint(sequence), core::ptr::null_mut());
        // Model the native CTL5 boundary, which retains K's recursion exclusion.
        slot.depth.store(0, Ordering::Release);
        result
    }

    #[test]
    fn host_event_requires_exact_v5_before_consuming_sequence_or_hint() {
        assert_eq!(XI_VERSION, 5);
        for version in [0, 1, 2, 3, 4, 6, u32::MAX] {
            let slot = Slot::new(17);
            let mut event = hint(1);
            event.xh_version = version;
            unsafe {
                assert_eq!(
                    orbis_xlate_host_event(&slot, &event, core::ptr::null_mut()),
                    XI_HOST_BAD_EVENT
                );
            }
            assert_eq!(slot.sequence.load(Ordering::Relaxed), 0);
            assert!(!slot.take_pending());
            slot.depth.store(0, Ordering::Release);
            unsafe {
                assert_eq!(notify(&slot, 1), 0);
            }
            assert!(slot.take_pending());
        }
    }

    #[test]
    fn raw_freebsd_context_keeps_zero_high_bits_and_distinct_signal_address() {
        let mut context = [0u8; 16 + 160];
        context[16 + 128..16 + 132].copy_from_slice(&12u32.to_ne_bytes());
        context[16 + 136..16 + 144].copy_from_slice(&0xfedc_ba98_7654_3210u64.to_ne_bytes());
        context[16 + 152..16 + 160].copy_from_slice(&0x8000_0000_0000_0003u64.to_ne_bytes());
        let mut event = hint(1);
        event.xh_signo = 10;
        event.xh_code = 12;
        event.xh_addr = 0x1234;
        event.xh_host_context = context.as_ptr() as u64;
        let raw = unsafe { raw_amd64_fault(&event) };
        assert_eq!(raw.platform, HostFaultPlatform::FreeBsdX86_64);
        assert_eq!(raw.trap_number, Some(12));
        assert_eq!(raw.error_code, Some(0x8000_0000_0000_0003));
        assert_eq!(raw.fault_address, Some(0xfedc_ba98_7654_3210));
        assert_eq!(
            (raw.signal, raw.signal_code, raw.signal_address),
            (Some(10), Some(12), Some(0x1234))
        );
        context.fill(0);
        let raw = unsafe { raw_amd64_fault(&event) };
        assert_eq!(
            (raw.trap_number, raw.error_code, raw.fault_address),
            (Some(0), Some(0), Some(0))
        );
    }

    #[test]
    fn raw_arm64_context_retains_esr_far_without_x86_metadata() {
        let mut context = [0u8; 16 + 832];
        context[16 + 816..16 + 824].copy_from_slice(&0x9200_004fu64.to_ne_bytes());
        context[16 + 824..16 + 832].copy_from_slice(&0x1234_5678u64.to_ne_bytes());
        let mut event = hint(1);
        event.xh_host_context = context.as_ptr() as u64;
        event.xh_signo = 11;
        event.xh_code = 2;
        event.xh_addr = 0x9999;
        let raw = unsafe { raw_arm64_fault(&event) };
        assert_eq!(raw.platform, HostFaultPlatform::FreeBsdAarch64);
        assert_eq!(raw.esr, Some(0x9200_004f));
        assert_eq!(raw.fault_address, Some(0x1234_5678));
        assert_eq!(raw.signal_address, Some(0x9999));
        assert_eq!((raw.trap_number, raw.error_code), (None, None));
    }

    #[test]
    fn arm64_compat_protection_fault_reaches_exact_engine_recovery() {
        use x86jit_core::jit_abi::{fault::EntryRecord, fault::FrameRecipe, MemCtx};
        use x86jit_core::{CpuState, GuestAccessKind, GuestTrapSite, Memory, MemoryModel};
        static CODE: [u8; 16] = [0; 16];
        let pc = CODE.as_ptr() as usize;
        let site = GuestTrapSite {
            host_offset: 4,
            guest_rip: 0x1000,
            access: GuestAccessKind::Read,
            width: 8,
        };
        x86jit_core::codemap::register_with_recovery(
            pc,
            16,
            Box::new([]),
            Box::new([]),
            vec![site],
            Some(FrameRecipe {
                prologue_end: 4,
                return_auth: 0,
                caller_sp: 16,
                saved_fp: 0,
                saved_return: 8,
                gpr: [None; 10],
                simd: [None; 8],
            }),
        )
        .unwrap();
        let memory = Memory::new(MemoryModel::Flat { size: 0x4000 });
        let mut cpu = CpuState::new();
        let mut ctx = MemCtx::for_memory(&memory);
        let far = ctx.base + 0x2000;
        let mut context = [0u8; 16 + 832];
        context[16 + 816..16 + 824].copy_from_slice(&0x9200_000fu64.to_ne_bytes());
        context[16 + 824..16 + 832].copy_from_slice(&far.to_ne_bytes());
        let mut event = hint(1);
        event.xh_host_context = context.as_ptr() as u64;
        event.xh_signo = 10;
        event.xh_code = 12; // vm_fault_trap's compatibility protection signal
        event.xh_addr = far;
        let raw = unsafe { raw_arm64_fault(&event) };
        let frame = [0u64, 0x3300]; // Live readable synthetic outermost frame.
        let mut regs = HostRegisters {
            pc: (pc + 4) as u64,
            sp: frame.as_ptr() as u64,
            fp: frame.as_ptr() as u64,
            ..Default::default()
        };
        let mut record = EntryRecord::default();
        unsafe {
            record.activate(&mut cpu, &mut ctx);
            assert_eq!(
                rejected_fault_reason(record.handle().as_usize(), pc + 4, HostFaultKind::Access,),
                5
            );
            assert!(classify_with_raw_fault(
                record.handle().as_usize(),
                pc + 4,
                far as usize,
                fault_kind(event.xh_signo, event.xh_code),
                &mut regs,
                raw,
            ));
            assert_eq!(record.raw_fault(), Some(raw));
            record.deactivate();
        }
        assert_eq!(cpu.rip, site.guest_rip);
        assert_eq!(ctx.fault_addr, 0x2000);
        assert_ne!(regs.pc, (pc + 4) as u64);
    }

    #[test]
    fn refused_fault_diagnostic_distinguishes_compiled_metadata_gaps() {
        use x86jit_core::{GuestAccessKind, GuestTrapSite};
        static CODE: [u8; 16] = [0; 16];
        let pc = CODE.as_ptr() as usize;
        x86jit_core::codemap::register_with_traps(
            pc,
            16,
            Box::new([]),
            Box::new([]),
            vec![GuestTrapSite {
                host_offset: 4,
                guest_rip: 0x1000,
                access: GuestAccessKind::Read,
                width: 8,
            }],
        )
        .unwrap();
        assert_eq!(rejected_fault_reason(1, pc, HostFaultKind::Unsupported), 0);
        assert_eq!(rejected_fault_reason(0, pc, HostFaultKind::Access), 1);
        assert_eq!(rejected_fault_reason(1, 0, HostFaultKind::Access), 2);
        assert_eq!(rejected_fault_reason(1, pc + 3, HostFaultKind::Access), 3);
        assert_eq!(rejected_fault_reason(1, pc + 4, HostFaultKind::Access), 4);
        assert_eq!(
            XI_REPORT_A1_HOST_FAULT_LAST - XI_REPORT_A1_HOST_FAULT_BASE,
            5
        );
    }

    #[test]
    fn positive_user_codes_and_unsupported_bus_are_never_recovery() {
        for signal in [10, 11] {
            for code in [0, -1, 0x10001, 0x10002, 0x10007, 100] {
                assert_eq!(fault_kind(signal, code), HostFaultKind::Unsupported);
            }
        }
        for code in [2, 3] {
            assert_eq!(fault_kind(10, code), HostFaultKind::Unsupported);
        }
        assert_eq!(fault_kind(10, 1), HostFaultKind::Alignment);
        assert_eq!(fault_kind(10, 12), HostFaultKind::Access);
        assert_eq!(fault_kind(11, 1), HostFaultKind::Access);
        assert_eq!(fault_kind(11, 2), HostFaultKind::Access);
    }

    #[test]
    fn hint_before_binding_and_racing_consumption_is_retained() {
        let slot = Slot::new(17);
        unsafe {
            assert_eq!(notify(&slot, 1), 0); // before resources/vCPU bind
            assert!(slot.take_pending());
            assert!(!slot.take_pending());
            assert_eq!(notify(&slot, 2), 0); // immediately after consumption
            assert!(slot.take_pending());
        }
    }

    #[test]
    fn async_in_each_rebinding_gap_requests_exit_before_execution() {
        let mut vm = Vm::with_backend(VmConfig::flat(0x4000), Box::new(InterpreterBackend));
        vm.map(0x1000, 4096, Prot::RWX, RegionKind::Ram).unwrap();
        vm.write_bytes(0x1000, &[0xeb, 0xfe]).unwrap();
        let mut cpu = vm.new_vcpu();
        cpu.set_reg(Reg::Rip, 0x1000);
        let slot = Slot::new(17);
        for sequence in 1..=4 {
            slot.clear();
            slot.service.store(0, Ordering::Release);
            assert!(!slot.service_pending()); // just passed the idle check
                                              // Deterministically interrupt the handle-free interval, including
                                              // first bind. The native callback reports successful coverage.
            unsafe { assert_eq!(notify(&slot, sequence), 0) };
            assert!(slot.service_pending());
            let request = Box::new(cpu.exit_request());
            slot.bind(&cpu, &request, true);
            assert!(slot.take_pending()); // bind must not consume attention
            assert!(matches!(cpu.run(&vm, Some(8)), Exit::Interrupted));
            assert_eq!(cpu.reg(Reg::Rip), 0x1000);
            assert!(!slot.take_pending());
            slot.clear();
        }
    }

    #[test]
    fn preobtained_request_survives_run_entry_and_repeated_consumption() {
        let mut vm = Vm::with_backend(VmConfig::flat(0x4000), Box::new(InterpreterBackend));
        vm.map(0x1000, 4096, Prot::RWX, RegionKind::Ram).unwrap();
        vm.write_bytes(0x1000, &[0xeb, 0xfe]).unwrap(); // own bounded spin witness
        let mut vcpu = vm.new_vcpu();
        vcpu.set_reg(Reg::Rip, 0x1000);
        let request = Box::new(vcpu.exit_request());
        let slot = Slot::new(17);
        slot.async_enabled.store(1, Ordering::Relaxed); // test-only X1 model
        slot.exit.store(
            core::ptr::from_ref(request.as_ref()) as usize,
            Ordering::Release,
        );
        slot.fault
            .store(vcpu.fault_handle().as_usize(), Ordering::Release);
        for sequence in 1..=3 {
            unsafe {
                assert_eq!(notify(&slot, sequence), 0);
            }
            assert!(slot.take_pending());
            // Clearing our hint must never clear the engine's independent word.
            assert!(matches!(vcpu.run(&vm, Some(8)), Exit::Interrupted));
            assert_eq!(vcpu.reg(Reg::Rip), 0x1000);
        }
        slot.clear();
        assert_eq!(slot.fault.load(Ordering::Acquire), 0);
        assert_eq!(slot.exit.load(Ordering::Acquire), 0);
        drop(request);
        drop(vcpu);
    }

    #[test]
    fn recursion_stale_owner_sequence_and_not_ours_have_named_failures() {
        let slot = Slot::new(17);
        unsafe {
            assert_eq!(
                orbis_xlate_host_event(&slot, &hint(1), core::ptr::null_mut()),
                0
            );
            assert_eq!(
                orbis_xlate_host_event(&slot, &hint(2), core::ptr::null_mut()),
                XI_HOST_RECURSION
            );
            slot.depth.store(0, Ordering::Release);
            assert_eq!(notify(&slot, 1), XI_HOST_BAD_EVENT); // replay
            let mut event = hint(2);
            event.xh_tid = 18;
            assert_eq!(
                orbis_xlate_host_event(&slot, &event, core::ptr::null_mut()),
                XI_HOST_BAD_EVENT
            );
            slot.depth.store(0, Ordering::Release);
            event = hint(2);
            event.xh_reason = XI_HOST_FAULT;
            event.xh_signo = 11;
            event.xh_code = 0x10001;
            let context = [0u8; 16 + 832];
            event.xh_host_context = context.as_ptr() as u64;
            let mut regs = HostRegisters {
                pc: 0x1234,
                sp: 0x5678,
                scratch: 0x9abc,
                ..HostRegisters::default()
            };
            let original = regs;
            assert_eq!(
                orbis_xlate_host_event(&slot, &event, &mut regs),
                XI_HOST_NOT_OURS
            );
            assert_eq!(regs, original);
        }
    }

    #[test]
    fn x1_is_a_real_enablement_gate_and_slot_offsets_match_c() {
        let slot = Slot::new(17);
        let vm = Vm::with_backend(VmConfig::flat(4096), Box::new(InterpreterBackend));
        let vcpu = vm.new_vcpu();
        let request = vcpu.exit_request();
        slot.exit
            .store(core::ptr::from_ref(&request) as usize, Ordering::Release);
        unsafe {
            assert_eq!(notify(&slot, 1), XI_ASYNC_EXIT_UNCONFIRMED);
        }
        assert!(slot.take_pending());
        assert_eq!(core::mem::offset_of!(Slot, fault), 0);
        assert_eq!(core::mem::offset_of!(Slot, exit), 8);
        assert_eq!(core::mem::offset_of!(Slot, pending), 16);
        assert_eq!(core::mem::offset_of!(Slot, depth), 20);
        assert_eq!(core::mem::offset_of!(Slot, tid), 24);
        assert_eq!(core::mem::offset_of!(Slot, sequence), 32);
        assert_eq!(core::mem::offset_of!(Slot, fatal_reason), 40);
        assert_eq!(core::mem::offset_of!(Slot, fatal_count), 44);
        assert_eq!(core::mem::offset_of!(Slot, async_enabled), 48);
        slot.clear();
    }

    #[test]
    fn notification_during_materialization_returns_through_embedder_test_lock() {
        use std::sync::{Arc, Mutex};
        use x86jit_core::cache::CachedBlock;
        use x86jit_core::ir::IrBlock;
        use x86jit_core::{Backend, MemConsistency};
        struct Compiler {
            slot: Arc<Slot>,
            completed: Arc<Mutex<bool>>,
        }
        impl Backend for Compiler {
            fn materialize(
                &self,
                ir: &IrBlock,
                _: MemConsistency,
                _: Option<(u64, u64)>,
                _: u64,
            ) -> CachedBlock {
                let mut lock = self.completed.lock().unwrap();
                // Model the callback interrupting a translator critical section.
                // It touches only the slot and the pre-obtained ExitRequest.
                unsafe {
                    assert_eq!(notify(&self.slot, 1), 0);
                }
                *lock = true;
                CachedBlock::Interpreted(Arc::new(ir.clone()))
            }
        }
        let slot = Arc::new(Slot::new(17));
        let completed = Arc::new(Mutex::new(false));
        let mut vm = Vm::with_backend(
            VmConfig::flat(0x4000),
            Box::new(Compiler {
                slot: Arc::clone(&slot),
                completed: Arc::clone(&completed),
            }),
        );
        vm.map(0x1000, 4096, Prot::RWX, RegionKind::Ram).unwrap();
        vm.write_bytes(0x1000, &[0xeb, 0xfe]).unwrap();
        let mut vcpu = vm.new_vcpu();
        vcpu.set_reg(Reg::Rip, 0x1000);
        let request = vcpu.exit_request();
        slot.exit
            .store(core::ptr::from_ref(&request) as usize, Ordering::Release);
        slot.async_enabled.store(1, Ordering::Relaxed);
        assert!(matches!(vcpu.run(&vm, Some(8)), Exit::Interrupted));
        assert!(*completed.try_lock().unwrap());
        assert!(slot.take_pending());
        slot.clear();
    }
}
