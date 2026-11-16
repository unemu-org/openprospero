// SPDX-License-Identifier: BSD-2-Clause
//! Ordered shutdown and logical identity reconstruction, re-audited at x86jit 00400e9.
use x86jit_core::{CpuidOverrides, ShutdownError, SourceIdError, Vcpu, Vm};

#[derive(Debug, PartialEq, Eq)]
pub enum Unavailable {
    OwnersRemain,
    IdentityExhausted,
    SourceId(SourceIdError),
    Shutdown(ShutdownError),
    InvalidShutdownReport,
}

pub use x86jit_core::ShutdownReport as JoinReport;

pub trait RuntimeAdapter {
    fn available(&self) -> Result<(), Unavailable>;
    /// Consume the sole Vm after all vCPUs/handles/metrics owners are gone;
    /// cancel queued work, finish in-flight work, join BEFORE mem/cache disposal.
    fn shutdown(&mut self, vm: Vm) -> Result<JoinReport, Unavailable>;
    fn reserve_source_ids(&mut self, vm: &Vm, next_unused: u64) -> Result<(), Unavailable>;
    fn new_vcpu_with_source_id(
        &mut self,
        vm: &Vm,
        source_id: u64,
        overrides: CpuidOverrides,
    ) -> Result<Vcpu, Unavailable>;
}

// API unchanged since 4995c39; pin audit: docs/research/s32-m3t4-child.md.
pub struct Pinned4995c39;
impl RuntimeAdapter for Pinned4995c39 {
    fn available(&self) -> Result<(), Unavailable> {
        Ok(())
    }
    fn shutdown(&mut self, vm: Vm) -> Result<JoinReport, Unavailable> {
        let report = vm.shutdown().map_err(Unavailable::Shutdown)?;
        // Ok certifies every started worker was joined, even if none was ever
        // spawned. Cancelled jobs are accounted for, not a teardown failure.
        if report.outstanding_handles != 0 {
            return Err(Unavailable::InvalidShutdownReport);
        }
        Ok(report)
    }
    fn reserve_source_ids(&mut self, vm: &Vm, next: u64) -> Result<(), Unavailable> {
        vm.set_next_source_id(next).map_err(Unavailable::SourceId)
    }
    fn new_vcpu_with_source_id(
        &mut self,
        vm: &Vm,
        id: u64,
        overrides: CpuidOverrides,
    ) -> Result<Vcpu, Unavailable> {
        let mut cpu = vm
            .new_vcpu_with_source_id(id)
            .map_err(Unavailable::SourceId)?;
        // Explicit source IDs set neither CPUID topology nor TSC_AUX. The VM
        // factory installs CpuSource; the saved overrides preserve logical IDs
        // and XCR0 without reinitializing architectural continuation state.
        cpu.cpu.cpuid_overrides = overrides;
        Ok(cpu)
    }
}
