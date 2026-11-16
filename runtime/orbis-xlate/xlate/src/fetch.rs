// SPDX-License-Identifier: BSD-2-Clause
//! Host-map fetch approval and sparse revocation shared by every guest thread.
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use x86jit_core::{FetchVerdict, Vm};

#[derive(Default)]
pub struct FetchPages(Mutex<BTreeSet<u64>>);

impl FetchPages {
    /// Parent-side superset of code tags, including in-flight fetches. The
    /// restricted child owns a copy; it never locks or reads this tracker.
    pub fn child_code_pages(&self) -> Vec<u64> {
        self.0.lock().unwrap().iter().copied().collect()
    }

    pub fn install(
        vm: &mut Vm,
        query: impl Fn(u64) -> FetchVerdict + Send + Sync + 'static,
    ) -> Arc<Self> {
        let pages = Arc::new(Self::default());
        let tracked = Arc::clone(&pages);
        // Install before running: set_fetch_policy's initial whole-cache clear
        // then touches no code tags in the sparse identity address space.
        vm.set_fetch_policy(Box::new(move |page| {
            // Track in-flight queries as well as approvals. The engine's policy
            // generation discards a verdict if invalidation raced this query.
            tracked.0.lock().unwrap().insert(page);
            query(page)
        }));
        pages
    }

    pub fn invalidate(&self, vm: &Vm) {
        self.invalidate_range(vm, 0, u64::MAX, false);
    }

    pub fn invalidate_range(&self, vm: &Vm, start: u64, end: u64, only_if_tracked: bool) {
        let mut pages = self.0.lock().unwrap();
        if only_if_tracked && pages.range(start..end).next().is_none() {
            return;
        }
        crate::run::invalidate_code_range(vm, start, end, || {
            // Visit only tracked pages in this range; retain all other approvals.
            while let Some(page) = pages.range(start..end).next().copied() {
                pages.remove(&page);
                vm.mem.clear_code_page(page >> 12);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::{Forwarder, PageErrorFailure};
    use x86jit_core::{AccessKind, Exit, InterpreterBackend, Prot, Reg, RegionKind, VmConfig};

    #[test]
    fn child_code_snapshot_retains_fetched_pages_independently_of_parent_invalidation() {
        let mut vm = Vm::with_backend(VmConfig::flat(0x4000), Box::new(InterpreterBackend));
        vm.map(0x1000, 0x2000, Prot::RWX, RegionKind::Ram).unwrap();
        vm.write_bytes(0x1000, &[0xf4]).unwrap();
        let tracker = FetchPages::install(&mut vm, |_| FetchVerdict::Allow);
        let mut cpu = vm.new_vcpu();
        cpu.set_reg(Reg::Rip, 0x1000);
        assert!(matches!(cpu.run(&vm, None), Exit::Hlt));
        let pages = tracker.child_code_pages();
        assert_eq!(pages, [0x1000]); // untouched W+X data is not code
        tracker.invalidate(&vm);
        assert!(tracker.child_code_pages().is_empty());
        assert_eq!(pages, [0x1000]);
    }

    struct Policy(Option<u64>, u64, bool);
    impl Forwarder for Policy {
        fn has_fetch_policy(&self) -> bool {
            true
        }
        fn fetch_page_present(&mut self, page: u64, _: u32) -> Result<bool, PageErrorFailure> {
            assert_eq!(page, 0x2000);
            Ok(self.2)
        }
        fn native_exit(&mut self, _: u64) -> ! {
            unreachable!()
        }
        fn forward(&mut self, _: u64, _: [u64; 6], _: *mut xi_abi::XiCtx) -> (u64, u64, bool) {
            unreachable!()
        }
        fn raise_trap(
            &mut self,
            form: u32,
            detail: u32,
            addr: u64,
            ctx: *mut xi_abi::XiCtx,
        ) -> Result<(), u64> {
            assert_eq!(
                (form, detail, addr),
                (xi_abi::XI_TRAP_PGFLT, xi_abi::XI_ACC_EXEC, 0x2000)
            );
            unsafe {
                assert_eq!((*ctx).xc_err, self.0.unwrap());
                assert_eq!((*ctx).xc_rip, self.1);
                assert_eq!((*ctx).xc_fault_addr, 0x2000);
                assert_eq!((*ctx).xc_trapno, 12);
            }
            Err(45) // modeled terminal kernel stop, after inspecting the guest #PF
        }
        fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {}
    }

    #[test]
    fn straddle_refusal_witness_requires_fetch_metadata_and_installed_policy() {
        use xi_abi::*;
        for mode in [0, XI_START_M3_INTERPRETER, XI_START_M3_REGION] {
            let flags = XI_START_M3_WITNESS | mode;
            for (case, denial, provenance, present, pf) in [
                (
                    "unmapped",
                    FetchVerdict::DenyNotPresent,
                    XI_M3_FETCH_ABSENT,
                    false,
                    20,
                ),
                (
                    "PROT_NONE",
                    FetchVerdict::DenyProtection,
                    XI_M3_FETCH_PROTECTION,
                    false,
                    20,
                ),
                (
                    "PROT_READ resident",
                    FetchVerdict::DenyProtection,
                    XI_M3_FETCH_PROTECTION,
                    true,
                    21,
                ),
                (
                    "PROT_READ untouched",
                    FetchVerdict::DenyProtection,
                    XI_M3_FETCH_PROTECTION,
                    false,
                    20,
                ),
            ] {
                let (backend, _) = crate::c1_embed::backend(flags).unwrap();
                let mut vm = Vm::with_backend(VmConfig::flat(0x10000), backend);
                crate::c1_embed::configure(&mut vm, flags);
                vm.map(0x1000, 0x2000, Prot::RWX, RegionKind::Ram).unwrap();
                // Own MOV immediate crosses from the last allowed page byte.
                vm.write_bytes(0x1fff, &[0xb8, 17, 0, 0, 0, 0xf4]).unwrap();
                FetchPages::install(&mut vm, move |page| {
                    if page == 0x2000 {
                        denial
                    } else {
                        FetchVerdict::Allow
                    }
                });
                let mut cpu = vm.new_vcpu();
                cpu.set_reg(Reg::Rip, 0x1fff);
                cpu.set_reg(Reg::Rax, 99);
                let exit = cpu.run(&vm, None);
                assert!(matches!(
                    exit,
                    Exit::UnmappedMemory {
                        addr: 0x2000,
                        access: AccessKind::Execute,
                        ..
                    }
                ));
                assert_eq!(cpu.reg(Reg::Rip), 0x1fff);
                let reports = crate::m3_witness::fault_path_reports(&exit).unwrap();
                assert_eq!(reports[0], (XI_REPORT_M3_PATH_SITE, 0x1fff, 0, 0));
                assert_eq!(reports[1], (XI_REPORT_M3_PATH, 5, 0, 0x2000));
                assert_eq!(cpu.reg(Reg::Rax), 99);
                assert_eq!(
                    Policy(None, 0x1fff, present).page_error(&vm, &exit, true),
                    Ok(Some(pf)),
                    "{case}"
                );
                assert_eq!(
                    crate::m3_witness::fault_provenance(&vm, &exit, true),
                    provenance
                );
                assert_eq!(
                    crate::m3_witness::fault_provenance(&vm, &exit, false),
                    XI_M3_FAULT_TRAP
                );
                // Neither an unqualified execute exit nor any data access can
                // claim refusal evidence just because a policy is installed.
                for access in [AccessKind::Read, AccessKind::Write, AccessKind::Execute] {
                    let unknown = Exit::unmapped_memory(0x2000, access);
                    assert_eq!(
                        crate::m3_witness::fault_provenance(&vm, &unknown, true),
                        XI_M3_FAULT_TRAP
                    );
                }
                let data = Exit::unmapped_memory(0x2000, AccessKind::Read)
                    .with_fault_metadata(exit.fault_metadata().unwrap().clone());
                assert_eq!(
                    crate::m3_witness::fault_provenance(&vm, &data, true),
                    XI_M3_FAULT_TRAP
                );
                assert_eq!(
                    Policy(None, 0x1fff, present).page_error(&vm, &data, false),
                    Err(PageErrorFailure::InvalidGuestMap)
                );
                let mut ctx = crate::run::new_context();
                let stop = unsafe {
                    crate::run::dispatch(
                        &vm,
                        &mut cpu,
                        &raw mut ctx,
                        flags,
                        &mut Policy(Some(pf), 0x1fff, present),
                    )
                };
                assert_eq!(
                    (stop.kind, stop.rip, stop.detail),
                    (XI_EXIT_EXCEPTION, 0x1fff, 0x2000)
                );

                // A real data read from that same denied-execute page succeeds.
                vm.write_bytes(0x1000, &[0x48, 0x8b, 0x06, 0xf4]).unwrap();
                vm.write_bytes(0x2100, &42u64.to_le_bytes()).unwrap();
                cpu.set_reg(Reg::Rip, 0x1000);
                cpu.set_reg(Reg::Rsi, 0x2100);
                assert!(matches!(cpu.run(&vm, None), Exit::Hlt));
                assert_eq!(cpu.reg(Reg::Rax), 42);
                // A real data miss remains a data exit with no fetch witness.
                cpu.set_reg(Reg::Rip, 0x1000);
                cpu.set_reg(Reg::Rsi, 0x10000);
                let data = cpu.run(&vm, None);
                assert!(
                    matches!(
                        data,
                        Exit::UnmappedMemory {
                            access: AccessKind::Read,
                            ..
                        }
                    ),
                    "{data:?}"
                );
                assert_eq!(
                    crate::m3_witness::fault_provenance(&vm, &data, true),
                    XI_M3_FAULT_TRAP
                );
            }
        }
    }

    #[test]
    fn fetch_verdict_projects_pf_and_revocation_rechecks_warm_code_in_both_tiers() {
        use std::sync::atomic::{AtomicU32, Ordering};
        for jit in [false, true] {
            let backend: Box<dyn x86jit_core::Backend> = if jit {
                Box::new(x86jit_cranelift::JitBackend::new())
            } else {
                Box::new(InterpreterBackend)
            };
            let mut vm = Vm::with_backend(VmConfig::flat(0x10000), backend);
            vm.map(0x1000, 0x3000, Prot::RWX, RegionKind::Ram).unwrap();
            // Branch from a separate page; target has valid executable bytes.
            vm.write_bytes(0x1000, &[0xb8, 0, 0x20, 0, 0, 0xff, 0xe0])
                .unwrap();
            vm.write_bytes(0x2000, &[0xbb, 0x42, 0, 0, 0, 0xf4])
                .unwrap();
            let verdict = Arc::new(AtomicU32::new(0));
            let calls = Arc::new(AtomicU32::new(0));
            let v = verdict.clone();
            let c = calls.clone();
            let pages = FetchPages::install(&mut vm, move |page| {
                assert_eq!(page & 4095, 0);
                if page != 0x2000 {
                    return FetchVerdict::Allow;
                }
                c.fetch_add(1, Ordering::SeqCst);
                match v.load(Ordering::SeqCst) {
                    0 => FetchVerdict::Allow,
                    1 => FetchVerdict::DenyProtection,
                    _ => FetchVerdict::DenyNotPresent,
                }
            });
            let mut cpu = vm.new_vcpu();
            for (mode, present, pf) in [
                (0, false, None),
                (1, true, Some(21)),
                (1, false, Some(20)),
                (2, false, Some(20)),
                (0, false, None),
            ] {
                verdict.store(mode, Ordering::SeqCst);
                pages.invalidate(&vm); // same path as guest mmap/mprotect/munmap
                let before = calls.load(Ordering::SeqCst);
                cpu.set_reg(Reg::Rip, 0x1000);
                cpu.set_reg(Reg::Rbx, 0);
                let exit = cpu.run(&vm, None);
                assert!(calls.load(Ordering::SeqCst) > before);
                if let Some(pf) = pf {
                    assert!(matches!(
                        exit,
                        Exit::UnmappedMemory {
                            addr: 0x2000,
                            access: AccessKind::Execute,
                            ..
                        }
                    ));
                    assert_eq!(cpu.reg(Reg::Rip), 0x2000);
                    assert_eq!(cpu.reg(Reg::Rbx), 0); // denied code never executed
                    assert_eq!(
                        Policy(None, 0x2000, present).page_error(&vm, &exit, true),
                        Ok(Some(pf))
                    );
                    assert_eq!(
                        Policy(None, 0x2000, present).page_error(&vm, &exit, false),
                        Err(PageErrorFailure::InvalidGuestMap)
                    );
                    let mut ctx = crate::run::new_context();
                    cpu.set_reg(Reg::Rip, 0x1000);
                    let stop = unsafe {
                        crate::run::dispatch(
                            &vm,
                            &mut cpu,
                            &raw mut ctx,
                            0,
                            &mut Policy(Some(pf), 0x2000, present),
                        )
                    };
                    assert_eq!(
                        (stop.kind, stop.rip, stop.detail),
                        (xi_abi::XI_EXIT_EXCEPTION, 0x2000, 0x2000)
                    );
                } else {
                    assert!(matches!(exit, Exit::Hlt));
                    assert_eq!(cpu.reg(Reg::Rbx), 0x42);
                }
            }
        }
    }
}
