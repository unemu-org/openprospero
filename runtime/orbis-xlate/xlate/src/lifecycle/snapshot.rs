// SPDX-License-Identifier: BSD-2-Clause
//! Runtime schema 4, fieldwise Long64 continuation, independent of XI/FXSAVE.
//! No CpuSource/CpuidTable Arc, recovery entry, code address, or thread handle.
use x86jit_core::CpuState;

#[derive(Clone, Debug)]
pub struct CpuSnapshot {
    pub schema_version: u32,
    pub saved_fields: u32,
    pub complete: bool,
    pub gpr: [u64; 16],
    pub rip: u64,
    pub fs_base: u64,
    pub gs_base: u64,
    pub flags: x86jit_core::Flags,
    pub xmm: [u128; 32],
    pub ymm_hi: [u128; 32],
    pub zmm_hi: [[u128; 2]; 32],
    pub kmask: [u64; 8],
    pub fpr: [[u8; 10]; 8],
    pub fpu_top: u32,
    pub fpu_cw: u16,
    pub fpu_pad: u16,
    pub pending_mmio: Option<u64>,
    pub pending_mmio_write: bool,
    pub pending_port_in: Option<u8>,
    pub port_string_in: Option<x86jit_core::state::PortStringIn>,
    pub features: x86jit_core::GuestCpuFeatures,
    pub x87_precision: x86jit_core::X87Precision,
    pub cs: u16,
    pub ds: u16,
    pub es: u16,
    pub ss: u16,
    pub fpu_empty: u8,
    pub fpu_sw: u16,
    pub fpu_fip: u64,
    pub fpu_fdp: u64,
    pub fpu_fop: u16,
    pub fpu_fcs: u16,
    pub fpu_fds: u16,
    pub mmio_parts: [(u64, u64); 64],
    pub mmio_parts_len: u8,
    pub mmio_parts_rip: u64,
    pub mmio_retry_active: bool,
    pub mmio_retry_cs: u16,
    pub cpuid_overrides: x86jit_core::CpuidOverrides,
    pub source_id: u64,
    pub random_state: u64,
    pub rflags_system: u64,
    pub fs: u16,
    pub gs: u16,
    pub mxcsr: u32,
    pub fpu_model: x86jit_core::FpuModel,
    pub fpu_emulation: bool,
    pub legacy: x86jit_core::legacy::LegacyCpuState,
    pub x87_pointer_model: x86jit_core::X87PointerModel,
}

impl CpuSnapshot {
    pub fn save(cpu: &CpuState) -> Self {
        // Exhaustive destructuring deliberately breaks on any new upstream field.
        // Configuration owners are reconstructed from frozen process policy.
        let CpuState {
            gpr,
            rip,
            fs_base,
            gs_base,
            flags,
            xmm,
            ymm_hi,
            zmm_hi,
            kmask,
            fpr,
            fpu_top,
            fpu_cw,
            fpu_pad: _,
            pending_mmio,
            pending_mmio_write,
            pending_port_in,
            port_string_in,
            features,
            x87_precision,
            cs,
            ds,
            es,
            ss,
            fpu_empty,
            fpu_sw,
            fpu_fip,
            fpu_fdp,
            fpu_fop,
            fpu_fcs,
            fpu_fds,
            mmio_parts,
            mmio_parts_len,
            mmio_parts_rip,
            mmio_retry_active,
            mmio_retry_cs,
            cpuid_overrides,
            source_id,
            random_state,
            rflags_system,
            fs,
            gs,
            mxcsr,
            fpu_model,
            fpu_emulation,
            legacy,
            x87_pointer_model,
            cpuid_table: _,
            cpu_source: _,
        } = cpu;
        Self {
            schema_version: super::SCHEMA_VERSION,
            saved_fields: 46,
            complete: true,
            gpr: *gpr,
            rip: *rip,
            fs_base: *fs_base,
            gs_base: *gs_base,
            flags: *flags,
            xmm: *xmm,
            ymm_hi: *ymm_hi,
            zmm_hi: *zmm_hi,
            kmask: *kmask,
            fpr: *fpr,
            fpu_top: *fpu_top,
            fpu_cw: *fpu_cw,
            fpu_pad: 0,
            pending_mmio: *pending_mmio,
            pending_mmio_write: *pending_mmio_write,
            pending_port_in: *pending_port_in,
            port_string_in: *port_string_in,
            features: *features,
            x87_precision: *x87_precision,
            cs: *cs,
            ds: *ds,
            es: *es,
            ss: *ss,
            fpu_empty: *fpu_empty,
            fpu_sw: *fpu_sw,
            fpu_fip: *fpu_fip,
            fpu_fdp: *fpu_fdp,
            fpu_fop: *fpu_fop,
            fpu_fcs: *fpu_fcs,
            fpu_fds: *fpu_fds,
            mmio_parts: *mmio_parts,
            mmio_parts_len: *mmio_parts_len,
            mmio_parts_rip: *mmio_parts_rip,
            mmio_retry_active: *mmio_retry_active,
            mmio_retry_cs: *mmio_retry_cs,
            cpuid_overrides: cpuid_overrides.clone(),
            source_id: *source_id,
            random_state: *random_state,
            rflags_system: *rflags_system,
            fs: *fs,
            gs: *gs,
            mxcsr: *mxcsr,
            fpu_model: *fpu_model,
            fpu_emulation: *fpu_emulation,
            legacy: *legacy,
            x87_pointer_model: *x87_pointer_model,
        }
    }

    /// Restore into a fresh vCPU made by the runtime adapter. Keep its freshly
    /// built table/source owners; every semantic value comes from this record.
    /// Do not call seed_process_fp, start_thread, or assign_context afterwards.
    pub fn restore(&self, cpu: &mut CpuState) {
        assert!(
            self.complete
                && self.schema_version == super::SCHEMA_VERSION
                && self.saved_fields == 46
        );
        cpu.gpr = self.gpr;
        cpu.rip = self.rip;
        cpu.fs_base = self.fs_base;
        cpu.gs_base = self.gs_base;
        cpu.flags = self.flags;
        cpu.xmm = self.xmm;
        cpu.ymm_hi = self.ymm_hi;
        cpu.zmm_hi = self.zmm_hi;
        cpu.kmask = self.kmask;
        cpu.fpr = self.fpr;
        cpu.fpu_top = self.fpu_top;
        cpu.fpu_cw = self.fpu_cw;
        cpu.fpu_pad = self.fpu_pad;
        cpu.pending_mmio = self.pending_mmio;
        cpu.pending_mmio_write = self.pending_mmio_write;
        cpu.pending_port_in = self.pending_port_in;
        cpu.port_string_in = self.port_string_in;
        cpu.features = self.features;
        cpu.x87_precision = self.x87_precision;
        cpu.cs = self.cs;
        cpu.ds = self.ds;
        cpu.es = self.es;
        cpu.ss = self.ss;
        cpu.fpu_empty = self.fpu_empty;
        cpu.fpu_sw = self.fpu_sw;
        cpu.fpu_fip = self.fpu_fip;
        cpu.fpu_fdp = self.fpu_fdp;
        cpu.fpu_fop = self.fpu_fop;
        cpu.fpu_fcs = self.fpu_fcs;
        cpu.fpu_fds = self.fpu_fds;
        cpu.mmio_parts = self.mmio_parts;
        cpu.mmio_parts_len = self.mmio_parts_len;
        cpu.mmio_parts_rip = self.mmio_parts_rip;
        cpu.mmio_retry_active = self.mmio_retry_active;
        cpu.mmio_retry_cs = self.mmio_retry_cs;
        cpu.cpuid_overrides = self.cpuid_overrides.clone();
        cpu.source_id = self.source_id;
        cpu.random_state = self.random_state;
        cpu.rflags_system = self.rflags_system;
        cpu.fs = self.fs;
        cpu.gs = self.gs;
        cpu.mxcsr = self.mxcsr;
        cpu.fpu_model = self.fpu_model;
        cpu.fpu_emulation = self.fpu_emulation;
        cpu.legacy = self.legacy;
        cpu.x87_pointer_model = self.x87_pointer_model;
    }
}
