// SPDX-License-Identifier: BSD-2-Clause
//! Test-profile XI REPORT witnesses. Ordinary execution emits nothing.
//! Reports are synchronous raw syscalls; recovery uses scalars only, with no
//! allocation, formatting, locks, TLS resolution or guest state access.
#[cfg(not(test))]
use core::sync::atomic::{AtomicBool, Ordering};
use xi_abi::*;
#[cfg(not(test))]
static ENABLED: AtomicBool = AtomicBool::new(false);
// Keep injected host-test reports and profile gates local to the test thread;
// independent engine/profile tests may run concurrently.
#[cfg(test)]
std::thread_local! {
    static ENABLED: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    static REPORTS: core::cell::RefCell<Vec<(u32, u64, u64, u64)>> = const {
        core::cell::RefCell::new(Vec::new())
    };
}
pub fn enable(flags: u32) {
    #[cfg(not(test))]
    ENABLED.store(flags & XI_START_M3_WITNESS != 0, Ordering::Relaxed);
    #[cfg(test)]
    ENABLED.set(flags & XI_START_M3_WITNESS != 0);
}
pub fn enabled() -> bool {
    #[cfg(not(test))]
    {
        ENABLED.load(Ordering::Relaxed)
    }
    #[cfg(test)]
    {
        ENABLED.get()
    }
}

pub(crate) fn report(kind: u32, a: u64, b: u64, c: u64) {
    if !enabled() {
        return;
    }
    // The tagged raw syscall boundary implements both native host ABIs. The
    // same validated XI reports feed sce:xi::m3-runtime on amd64 and arm64.
    #[cfg(all(target_os = "freebsd", not(test)))]
    crate::sys::report(kind, a, b, c);
    #[cfg(test)]
    REPORTS.with(|rows| rows.borrow_mut().push((kind, a, b, c)));
    #[cfg(all(not(test), not(target_os = "freebsd")))]
    let _ = (kind, a, b, c);
}

#[cfg(test)]
pub(crate) fn take_reports() -> Vec<(u32, u64, u64, u64)> {
    REPORTS.with(|rows| core::mem::take(&mut *rows.borrow_mut()))
}

pub fn compiled_unit(code: x86jit_cranelift::CompiledCode) {
    report(
        XI_REPORT_M3_COMPILED_UNIT,
        code.guest_rip,
        code.host_start as u64,
        u64::from(code.host_len),
    );
}

pub fn orbis_xlate_m3_recovered(host_pc: u64, guest_pc: u64, landing: u64) {
    report(XI_REPORT_M3_RECOVERED, host_pc, guest_pc, landing);
}

/// Called only AFTER successful classify_with_raw_fault. A codemap access
/// site proves compiled execution, whereas a routed usercopy PC does not.
pub fn compiled_fault_site(host_pc: u64) -> Option<u64> {
    x86jit_core::codemap::lookup_recovery(usize::try_from(host_pc).ok()?)
        .map(|(site, _)| site.guest_rip)
}

/// REPORT13's final fault provenance. Fetch refusals carry the installed
/// policy's is_fetch/denial evidence, independently of host recovery and hardware P.
/// The observer must
/// ALSO pair a compiled site with its successful owning host return and this
/// exact exit RIP. GuestMap/GuestException alone never prove a compiled tier.
pub fn fault_provenance(vm: &x86jit_core::Vm, exit: &x86jit_core::Exit, fetch_policy: bool) -> u32 {
    if fetch_policy {
        match crate::run::fetch_policy_refusal(vm, exit) {
            Some(XI_FETCH_NOT_PRESENT) => return XI_M3_FETCH_ABSENT,
            Some(XI_FETCH_PROTECTION) => return XI_M3_FETCH_PROTECTION,
            _ => {}
        }
    }
    if exit.fault_metadata().is_some_and(|m| {
        m.origin() == x86jit_core::FaultOrigin::HostAccess && m.raw_host_fault().is_some()
    }) {
        XI_M3_FAULT_HOST
    } else {
        XI_M3_FAULT_TRAP
    }
}

/// An interrupted PC inside published compiled code proves execution there.
/// Unlike a recovery site, it need not be a faultable instruction. Lookup is
/// the engine's lock-free immutable codemap lookup, safe in a host callback.
pub fn compiled_async_site(host_pc: u64) -> Option<u64> {
    x86jit_core::codemap::lookup(usize::try_from(host_pc).ok()?)
}

pub fn async_site(host_pc: u64, token: u64) {
    if enabled() {
        if let Some(guest_pc) = compiled_async_site(host_pc) {
            report(XI_REPORT_M3_EXEC_SITE, host_pc, guest_pc, token);
        }
    }
}

// Stable wire descriptor shared by fault and owned interruption paths.
pub(crate) fn path_fields(
    path: x86jit_core::FaultPath,
) -> Option<(u64, u64, u64, Option<x86jit_core::GuestTrapSite>)> {
    use x86jit_core::{FaultHelper as H, FaultPath as P, HelperCaller as C};
    Some(match path {
        P::Interpreter => (1, 0, 0, None),
        P::CompiledBlock { host_pc, site } => (2, host_pc as u64, 0, site),
        P::Region {
            entry_rip,
            host_pc,
            site,
        } => (3, host_pc as u64, entry_rip, site),
        P::Helper { family, caller } => {
            let family = match family {
                H::X87 => 1,
                H::FxState => 2,
                H::String => 3,
                H::Divide => 4,
                H::CompareExchangePair => 5,
                _ => return None,
            };
            let (caller, host, entry) = match caller {
                C::Interpreter => (1, 0, 0),
                C::CompiledBlock { host_pc } => (2, host_pc as u64, 0),
                C::Region { entry_rip, host_pc } => (3, host_pc as u64, entry_rip),
                _ => return None,
            };
            (4 | family << 8 | caller << 16, host, entry, None)
        }
        P::LifterFetch { first_unavailable } => (5, 0, first_unavailable, None),
        P::Unknown => (0, 0, 0, None),
        _ => return None,
    })
}

/// Owned fault evidence only; SITE and PATH precede the owning REPORT13.
/// Checked compiled exits have identity without an exact host transfer site.
pub fn fault_path_reports(exit: &x86jit_core::Exit) -> Option<[(u32, u64, u64, u64); 2]> {
    use x86jit_core::Knowledge;
    let m = exit.fault_metadata()?;
    let rip = match m.instruction_rip() {
        Knowledge::Known(rip) => rip,
        _ => 0,
    };
    let (kind, host, entry, site) = path_fields(m.path())?;
    if kind == 0 {
        return None;
    }
    // Do not claim a compiled identity unless the immutable map agrees.
    if host != 0
        && (rip == 0 || x86jit_core::codemap::lookup_fault_info(host as usize, rip).is_none())
    {
        return None;
    }
    if let Some(site) = site {
        if site.guest_rip != rip || x86jit_core::codemap::lookup_trap(host as usize) != Some(site) {
            return None;
        }
    }
    Some([
        (
            XI_REPORT_M3_PATH_SITE,
            rip,
            site.map_or(0, |s| s.guest_rip),
            site.map_or(0, |s| u64::from(s.width)),
        ),
        (XI_REPORT_M3_PATH, kind, host, entry),
    ])
}

pub fn fault_path(exit: &x86jit_core::Exit) {
    if enabled() {
        if let Some(rows) = fault_path_reports(exit) {
            for (kind, a, b, c) in rows {
                report(kind, a, b, c);
            }
        }
    }
}

/// Only a valid explicit M3 hold profile may delay engine materialization.
/// The flag is a test rendezvous opportunity; it supplies no acceptance evidence.
pub fn configure_compile_hold(
    vm: &mut x86jit_core::Vm,
    flags: u32,
) -> Option<std::sync::Arc<core::sync::atomic::AtomicBool>> {
    (start_flags_valid(flags & !(XI_START_RET_IRET | XI_START_SERVICE_WORD))
        && flags & (XI_START_M3_WITNESS | XI_START_M3_COMPILE_HOLD)
            == XI_START_M3_WITNESS | XI_START_M3_COMPILE_HOLD)
        .then(|| vm.test_support_hold_compile(std::time::Duration::from_millis(100)))
}

/// Copy immediately after Interrupted, before another run clears the accessor.
/// Stable wire bits are assigned here, independently of the engine enum layout.
pub fn interruption_report(vcpu: &x86jit_core::Vcpu) -> Option<(u32, u64, u64, u64)> {
    use x86jit_core::CriticalSectionKind as K;
    let e = vcpu.interruption_evidence()?;
    let mut kinds = 0;
    for (kind, bit) in [
        (K::Lift, 1),
        (K::Compile, 2),
        (K::Publish, 4),
        (K::TierUpWait, 8),
        (K::RegionBuild, 16),
    ] {
        if e.contains(kind) {
            kinds |= bit;
        }
    }
    Some((
        XI_REPORT_M3_INTERRUPTION,
        u64::from(e.deferred()),
        kinds,
        e.deferral_count(),
    ))
}

/// Copy owned path before another run clears it. The unit RIP comes from the
/// immutable code map, when available. Function prologues may lack a source
/// location; REPORT25 independently binds their host range to the compiled entry.
pub fn interruption_path_reports(vcpu: &x86jit_core::Vcpu) -> Option<[(u32, u64, u64, u64); 3]> {
    let e = vcpu.interruption_evidence()?;
    let (kind, host, entry, site) = path_fields(e.path())?;
    let unit = if host == 0 {
        0
    } else {
        x86jit_core::codemap::lookup(host as usize).unwrap_or(0)
    };
    Some([
        (
            XI_REPORT_M3_INTERRUPTED_SITE,
            e.rip(),
            site.map_or(0, |s| s.guest_rip),
            site.map_or(0, |s| u64::from(s.width)),
        ),
        (XI_REPORT_M3_INTERRUPTED_PATH, kind, host, entry),
        (
            XI_REPORT_M3_INTERRUPTED_BOUNDARY,
            u64::from(e.chain_link()),
            unit,
            0,
        ),
    ])
}

pub fn orbis_xlate_m3_exit(vm: &x86jit_core::Vm, flags: u32, ctx: *const XiCtx, fault: u32) {
    report(
        XI_REPORT_M3_POLICY,
        u64::from(vm.precise_split_stores()),
        0,
        0,
    );
    report(
        XI_REPORT_M3_EXIT,
        u64::from(flags),
        ctx as u64,
        u64::from(fault),
    );
}

pub fn orbis_xlate_m3_resume(ctx: *const XiCtx) {
    report(
        XI_REPORT_M3_RESUME,
        ctx as u64,
        core::mem::size_of::<XiCtx>() as u64,
        0,
    );
}

/// Observation only, immediately after exporting the retained CpuState at a
/// guard-free checkpoint. Kernel copies it synchronously; never imports it.
pub fn suspend_boundary(ctx: *const XiCtx) {
    report(
        XI_REPORT_M3T2_BOUNDARY,
        ctx as u64,
        core::mem::size_of::<XiCtx>() as u64,
        0,
    );
}

/// Observe K's intact completion mailbox, without exporting the old CpuState.
/// REPORT17 kind 1 starts a distinct completion-gate transaction on every retry.
pub fn completion_boundary(ctx: *const XiCtx) {
    report(
        XI_REPORT_M3T2_BOUNDARY,
        ctx as u64,
        core::mem::size_of::<XiCtx>() as u64,
        1,
    );
}

pub fn delivered(ctx: *const XiCtx, sequence: u64) {
    report(
        XI_REPORT_M3_DELIVER,
        ctx as u64,
        core::mem::size_of::<XiCtx>() as u64,
        sequence,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn witness_gate_preserves_delivery_resume_and_recovery_payloads() {
        let ctx: XiCtx = unsafe { core::mem::zeroed() };
        let pointer = &ctx as *const XiCtx;
        let size = core::mem::size_of::<XiCtx>() as u64;
        let vm = x86jit_core::Vm::new(x86jit_core::VmConfig::flat(0x2000));
        take_reports();
        for flags in [0, XI_START_M3_WITNESS] {
            enable(flags);
            delivered(pointer, 7);
            orbis_xlate_m3_resume(pointer);
            orbis_xlate_m3_recovered(0x1234, 0x5678, 1);
            orbis_xlate_m3_exit(&vm, flags, pointer, XI_M3_FAULT_HOST);
            let rows = take_reports();
            if flags == 0 {
                assert!(rows.is_empty());
            } else {
                assert_eq!(
                    rows,
                    vec![
                        (XI_REPORT_M3_DELIVER, pointer as u64, size, 7),
                        (XI_REPORT_M3_RESUME, pointer as u64, size, 0),
                        (XI_REPORT_M3_RECOVERED, 0x1234, 0x5678, 1),
                        (XI_REPORT_M3_POLICY, u64::from(vm.precise_split_stores()), 0, 0),
                        (
                            XI_REPORT_M3_EXIT,
                            u64::from(flags),
                            pointer as u64,
                            u64::from(XI_M3_FAULT_HOST),
                        ),
                    ]
                );
            }
        }
        enable(0);
    }

    #[test]
    fn checked_null_load_retains_compiled_identity_without_host_transfer() {
        use x86jit_core::{Exit, FaultOrigin, Prot, Reg, RegionKind, Vm, VmConfig};
        for (flags, kind) in [
            (XI_START_M3_WITNESS, 2),
            (XI_START_M3_WITNESS | XI_START_M3_REGION, 3),
        ] {
            let (backend, _) = crate::c1_embed::backend(flags).unwrap();
            let ptr = Box::into_raw(Box::new([0u128; 0x300])).cast::<u8>();
            let mut vm = Vm::with_backend_host_ram(
                VmConfig::reserved(0x4000),
                backend,
                x86jit_core::HostRam {
                    ptr,
                    len: 0x3000,
                    guest_base: 0x1000,
                    dtor: Box::new(|p, _| unsafe {
                        drop(Box::from_raw(p.cast::<[u128; 0x300]>()));
                    }),
                    protect: None,
                },
            )
            .unwrap();
            crate::c1_embed::configure(&mut vm, flags);
            vm.map(0x1000, 4096, Prot::RWX, RegionKind::Ram).unwrap();
            // Authored fatal policy: xor eax,eax; mov eax,[rax].
            vm.write_bytes(0x1000, &[0x31, 0xc0, 0x8b, 0x00, 0xf4])
                .unwrap();
            let mut cpu = vm.new_vcpu();
            cpu.set_reg(Reg::Rip, 0x1000);
            let exit = cpu.run(&vm, None);
            assert!(!matches!(exit, Exit::Interrupted));
            assert_eq!(
                exit.fault_metadata().unwrap().origin(),
                FaultOrigin::GuestMap
            );
            let rows = fault_path_reports(&exit).unwrap();
            assert_eq!(rows[0], (XI_REPORT_M3_PATH_SITE, 0x1002, 0, 0));
            assert_eq!(rows[1].1, kind);
            assert_ne!(rows[1].2, 0);
            assert_eq!(rows[1].3, if kind == 3 { 0x1000 } else { 0 });
        }
    }

    #[test]
    fn interruption_wire_preserves_self_links_and_returned_x87_boundaries() {
        use std::sync::Arc;
        use std::time::{Duration, Instant};
        use x86jit_core::{Exit, Prot, Reg, RegionKind, Vm, VmConfig};
        for x87 in [false, true] {
            for (flags, kind) in [
                (XI_START_M3_WITNESS | XI_START_M3_INTERPRETER, 1),
                (XI_START_M3_WITNESS, 2),
                (XI_START_M3_WITNESS | XI_START_M3_REGION, 3),
            ] {
                let (backend, _) = crate::c1_embed::backend(flags).unwrap();
                let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
                crate::c1_embed::configure(&mut vm, flags);
                vm.map(0x1000, 0x3000, Prot::RWX, RegionKind::Ram).unwrap();
                // Atomic progress: mov r11,256; xchg [0x3000],r11; [fnop]; jmp entry.
                let mut code = vec![
                    0x49, 0xc7, 0xc3, 0, 1, 0, 0, 0x4c, 0x87, 0x1c, 0x25, 0, 0x30, 0, 0,
                ];
                if x87 {
                    code.extend_from_slice(&[0xd9, 0xd0]);
                }
                let disp = -(code.len() as i8 + 2);
                code.extend_from_slice(&[0xeb, disp as u8]);
                vm.write_bytes(0x1000, &code).unwrap();
                let mut cpu = vm.new_vcpu();
                cpu.set_reg(Reg::Rip, 0x1000);
                assert!(matches!(cpu.run(&vm, Some(64)), Exit::BudgetExhausted));
                vm.mem.write(0x3000, 0, 8).unwrap();
                let vm = Arc::new(vm);
                let running = vm.clone();
                let request = cpu.exit_request();
                let worker = std::thread::spawn(move || {
                    assert!(matches!(cpu.run(&running, None), Exit::Interrupted));
                    cpu
                });
                let deadline = Instant::now() + Duration::from_secs(5);
                while vm.mem.read(0x3000, 8).unwrap() == 0 {
                    assert!(Instant::now() < deadline, "no authored loop progress");
                    std::thread::yield_now();
                }
                request.request_exit();
                let mut cpu = worker.join().unwrap();
                let rows = interruption_path_reports(&cpu).unwrap();
                assert_eq!(rows[0].1, cpu.reg(Reg::Rip));
                assert_eq!(rows[1].1, kind); // never Helper/X87 after FNOP returned
                assert_eq!(rows[1].3, if kind == 3 { 0x1000 } else { 0 });
                // A prologue may have no source location; the independently
                // published host range binds the unit in the host oracle.
                if rows[2].2 != 0 {
                    assert_eq!(rows[2].2, 0x1000);
                }
                if kind == 2 {
                    assert_eq!(rows[2].1, 1);
                } // resolved self-link
                assert!(matches!(cpu.run(&vm, Some(0)), Exit::BudgetExhausted));
                assert!(interruption_path_reports(&cpu).is_none());
                assert_eq!(rows[1].1, kind); // owned scalar copy survives clearing
            }
        }
    }

    #[test]
    fn real_compile_deferral_reports_owned_sections_then_clears_and_allows_peer_progress() {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};
        use x86jit_core::{Exit, Prot, Reg, RegionKind, Vm, VmConfig};
        for mode in [0, XI_START_M3_INTERPRETER, XI_START_M3_REGION] {
            let flags = XI_START_M3_WITNESS | XI_START_M3_COMPILE_HOLD | mode;
            let (backend, _) = crate::c1_embed::backend(flags).unwrap();
            let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
            vm.map(0x1000, 4096, Prot::RWX, RegionKind::Ram).unwrap();
            // Own loop, then a separate cold HLT for a second vCPU.
            vm.write_bytes(0x1000, &[0xeb, 0xfe]).unwrap();
            vm.write_bytes(0x1100, &[0xf4]).unwrap();
            for ordinary in [
                0,
                XI_START_M3_WITNESS,
                XI_START_M3_COMPILE_HOLD,
                flags | XI_START_C1,
            ] {
                assert!(configure_compile_hold(&mut vm, ordinary).is_none());
            }
            let held =
                configure_compile_hold(&mut vm, flags | XI_START_RET_IRET | XI_START_SERVICE_WORD)
                    .unwrap();
            let mut cpu = vm.new_vcpu();
            cpu.set_reg(Reg::Rip, 0x1000);
            assert!(interruption_report(&cpu).is_none());
            let request = cpu.exit_request();
            let (tx, rx) = std::sync::mpsc::channel();
            let worker = std::thread::spawn(move || {
                let exit = cpu.run(&vm, None);
                tx.send((vm, cpu, exit)).unwrap();
            });
            let deadline = Instant::now() + Duration::from_secs(5);
            while !held.load(Ordering::Acquire) {
                assert!(Instant::now() < deadline, "compile hold not entered");
                std::thread::yield_now();
            }
            request.request_exit();
            let (vm, mut cpu, exit) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            worker.join().unwrap();
            assert!(matches!(exit, Exit::Interrupted));
            assert!(!held.load(Ordering::Acquire));
            let owned = interruption_report(&cpu).unwrap();
            assert_eq!((owned.0, owned.1), (XI_REPORT_M3_INTERRUPTION, 1));
            assert_eq!(owned.2 & 6, 6); // compile + publish; not request counts
            assert!(owned.3 >= 2);
            request.request_exit();
            assert!(matches!(cpu.run(&vm, Some(0)), Exit::Interrupted));
            assert_eq!(
                interruption_report(&cpu),
                Some((XI_REPORT_M3_INTERRUPTION, 0, 0, 0))
            );
            assert!(matches!(cpu.run(&vm, Some(0)), Exit::BudgetExhausted));
            assert!(interruption_report(&cpu).is_none());
            let mut peer = vm.new_vcpu();
            peer.set_reg(Reg::Rip, 0x1100);
            assert!(matches!(peer.run(&vm, None), Exit::Hlt));
            assert_eq!(owned.1, 1); // independent copy survives all subsequent runs
        }
    }

    #[test]
    fn metadata_reports_retain_helper_caller_and_never_invent_success_evidence() {
        use x86jit_core::{Exit, Prot, Reg, RegionKind, Vm, VmConfig};
        for (flags, caller) in [
            (XI_START_M3_WITNESS | XI_START_M3_INTERPRETER, 1),
            (XI_START_M3_WITNESS, 2),
            (XI_START_M3_WITNESS | XI_START_M3_REGION, 3),
        ] {
            let (backend, _) = crate::c1_embed::backend(flags).unwrap();
            let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
            crate::c1_embed::configure(&mut vm, flags);
            vm.map(0x1000, 4096, Prot::RWX, RegionKind::Ram).unwrap();
            vm.write_bytes(0x1000, &[0xdb, 0x2e, 0xf4]).unwrap(); // own fld tbyte [rsi]; hlt
            let mut cpu = vm.new_vcpu();
            cpu.set_reg(Reg::Rip, 0x1000);
            cpu.set_reg(Reg::Rsi, 0x5000); // checked failure, no host signal
            if caller == 3 {
                vm.test_support_force_region(
                    0x1000,
                    crate::c1_embed::M3_REGION_CAPS,
                    cpu.cpu.mxcsr,
                )
                .unwrap();
            }
            let exit = cpu.run(&vm, None);
            let reports = fault_path_reports(&exit).unwrap();
            assert_eq!(reports[0], (XI_REPORT_M3_PATH_SITE, 0x1000, 0, 0));
            assert_eq!(reports[1].1, 4 | 1 << 8 | caller << 16);
            assert_eq!(reports[1].2 != 0, caller != 1);
            assert_eq!(reports[1].3, if caller == 3 { 0x1000 } else { 0 });
        }
        assert!(fault_path_reports(&Exit::Hlt).is_none());
        assert!(fault_path_reports(&Exit::Interrupted).is_none());
        assert!(fault_path_reports(&Exit::exception(0x1000, 6)).is_none());
    }

    #[test]
    fn compiled_fault_witness_requires_an_exact_access_site() {
        use std::sync::{Arc, Mutex};
        use x86jit_core::{Exit, FaultCause, FaultMetadata, Prot, Reg, RegionKind, Vm, VmConfig};
        use x86jit_cranelift::JitBackend;
        let published = Arc::new(Mutex::new(Vec::new()));
        let output = Arc::clone(&published);
        let backend = JitBackend::new();
        backend.set_compiled_code_observer(move |code| output.lock().unwrap().push(code));
        let mut vm = Vm::with_backend(VmConfig::flat(0x4000), Box::new(backend));
        vm.map(0x1000, 0x2000, Prot::RWX, RegionKind::Ram).unwrap();
        // Own mov rax,[rsi]; hlt. Execute to materialize the immutable table;
        // the live producer additionally requires successful classification.
        vm.write_bytes(0x1000, &[0x48, 0x8b, 0x06, 0xf4]).unwrap();
        let mut vcpu = vm.new_vcpu();
        vcpu.set_reg(Reg::Rip, 0x1000);
        vcpu.set_reg(Reg::Rsi, 0x2000);
        assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
        let codes = published.lock().unwrap();
        assert!(codes
            .iter()
            .any(|code| (0..code.host_len).any(|off| compiled_fault_site(
                (code.host_start + off as usize) as u64
            ) == Some(0x1000))));
        assert_eq!(compiled_fault_site(0x1000), None);
        assert_eq!(compiled_fault_site(0), None);
        assert_eq!(compiled_fault_site(u64::MAX), None);
        // GuestException and GuestMap cannot by themselves distinguish a
        // compiled exit from an interpreted one.
        let exception = Exit::exception(0x1000, 6).with_fault_metadata(FaultMetadata::exception(
            0x1000,
            0x1000,
            6,
            FaultCause::InvalidOpcode,
        ));
        assert_eq!(fault_provenance(&vm, &exception, true), XI_M3_FAULT_TRAP);
        let unknown = Exit::unmapped_memory(0, x86jit_core::AccessKind::Read);
        assert_eq!(fault_provenance(&vm, &unknown, true), XI_M3_FAULT_TRAP);
    }

    #[test]
    fn async_site_requires_a_real_published_compiled_pc() {
        use std::sync::{Arc, Mutex};
        use x86jit_core::{Exit, Prot, Reg, RegionKind, Vm, VmConfig};
        use x86jit_cranelift::JitBackend;
        let published = Arc::new(Mutex::new(Vec::new()));
        let output = Arc::clone(&published);
        let backend = JitBackend::new();
        backend.set_compiled_code_observer(move |code| output.lock().unwrap().push(code));
        let mut vm = Vm::with_backend(VmConfig::flat(0x4000), Box::new(backend));
        vm.map(0x1000, 4096, Prot::RWX, RegionKind::Ram).unwrap();
        // Own mov eax,17; hlt. Materialization alone is not a runtime witness:
        // the live producer additionally requires an interrupted host PC.
        vm.write_bytes(0x1000, &[0xb8, 17, 0, 0, 0, 0xf4]).unwrap();
        let mut vcpu = vm.new_vcpu();
        vcpu.set_reg(Reg::Rip, 0x1000);
        assert!(matches!(vcpu.run(&vm, None), Exit::Hlt));
        assert_eq!(vcpu.reg(Reg::Rax), 17);
        let codes = published.lock().unwrap();
        assert!(!codes.is_empty());
        assert!(codes
            .iter()
            .any(|code| (0..code.host_len).any(|off| compiled_async_site(
                (code.host_start + off as usize) as u64
            ) == Some(0x1000))));
        assert_eq!(compiled_async_site(0), None);
        assert_eq!(compiled_async_site(u64::MAX), None);
        // A guest address, cache count or marker is not a compiled host PC.
        assert_eq!(compiled_async_site(0x1000), None);
    }

    #[test]
    fn m3_flags_are_exclusive_and_ordinary_is_explicit() {
        assert!(start_flags_valid(0));
        for mode in [
            XI_START_M3_WITNESS,
            (XI_START_M3_WITNESS | XI_START_M3_INTERPRETER),
        ] {
            assert!(start_flags_valid(mode | XI_START_PUBLISH_FP));
            for other in [XI_START_SELFTEST, XI_START_C1, XI_START_C1_DIAGNOSTIC] {
                assert!(!start_flags_valid(mode | other));
            }
        }
        assert!(!start_flags_valid(XI_START_M3_INTERPRETER));
    }
}
