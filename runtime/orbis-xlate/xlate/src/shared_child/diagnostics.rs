// SPDX-License-Identifier: BSD-2-Clause
//! Allocation-free, numeric decision-14 evidence for private REPORT58.
use x86jit_core::{
    AddressPrecision, AddressSpace, ChildFault, CpuState, ErrorCode, FaultAccess, FaultCause,
    FaultClass, FaultOrigin, HostFaultPlatform, Knowledge, MemoryEffects, RegisterProgress,
    TransferUnit,
};
use xi_abi::{XiChildFault, XI_CHILD_FAULT_VERSION};

fn known<T>(out: &mut XiChildFault, bit: u8, value: Knowledge<T>, f: impl FnOnce(T) -> u64) -> u64 {
    match value {
        Knowledge::Known(v) => {
            out.known |= 1 << bit;
            f(v)
        }
        Knowledge::Unknown => 0,
        Knowledge::NotApplicable => {
            out.not_applicable |= 1 << bit;
            0
        }
    }
}
fn access(a: FaultAccess) -> u64 {
    match a {
        FaultAccess::Read => 1,
        FaultAccess::Write => 2,
        FaultAccess::ReadWrite => 3,
        FaultAccess::Execute => 4,
    }
}
fn error(e: ErrorCode) -> (u64, u64, u64) {
    match e {
        ErrorCode::NoCode => (1, 0, 0),
        ErrorCode::Bits {
            value, known_mask, ..
        } if value & !known_mask == 0 => (2, u64::from(value), u64::from(known_mask)),
        _ => (0, 0, 0),
    }
}

/// Guest calls actually forwarded by this child, including failed syscalls.
/// Runtime CHECKPOINT/REPORT/exec controls never contribute to these counters.
#[derive(Clone, Copy, Default)]
pub(super) struct Syscalls {
    count: u64,
    last: u64,
    entry_fs: u64,
    fs_change_index: u64,
    fs_change_syscall: u64,
    fs_change_value: u64,
    fs_change_args: [u64; 2],
    fs_change_result: [u64; 2],
    set_parm_value: u64,
    last_result: [u64; 2],
}
impl Syscalls {
    /// Record the first completion that changed the child's FS base.
    /// The 8 bytes at the parms of the last successful sysarch SET_FSBASE, read
    /// by the runtime after the kernel's copyin, through the identity mapping.
    pub(super) fn set_parm(&mut self, value: u64) {
        self.set_parm_value = value;
    }
    /// `args` are the first two syscall arguments, `result` the completion's
    /// RAX and RFLAGS (CF set means an errno in RAX).
    pub(super) fn completed(&mut self, code: u64, args: [u64; 2], result: [u64; 2], before: u64, after: u64) {
        self.last_result = result;
        if before != after && self.fs_change_index == 0 {
            self.fs_change_index = self.count;
            self.fs_change_syscall = code;
            self.fs_change_value = after;
            self.fs_change_args = args;
            self.fs_change_result = result;
        }
    }
    /// The FS base the child CpuState held when child_entry started.
    pub(super) fn at_entry(fs_base: u64) -> Self {
        Self { entry_fs: fs_base, ..Self::default() }
    }
    pub(super) fn forwarded(&mut self, code: u64) {
        self.count = self.count.saturating_add(1);
        self.last = code;
    }
}

pub(super) fn evidence(f: &ChildFault, cpu: &CpuState, history: Syscalls) -> XiChildFault {
    let mut d = XiChildFault {
        size: core::mem::size_of::<XiChildFault>() as u32,
        version: XI_CHILD_FAULT_VERSION,
        fs_base: cpu.fs_base,
        gs_base: cpu.gs_base,
        rsp: cpu.gpr[4],
        instruction_rip: f.instruction_rip,
        syscall_count: history.count,
        last_syscall: history.last,
        entry_fs_base: history.entry_fs,
        fs_change_index: history.fs_change_index,
        fs_change_syscall: history.fs_change_syscall,
        fs_change_value: history.fs_change_value,
        fs_change_arg0: history.fs_change_args[0],
        fs_change_arg1: history.fs_change_args[1],
        fs_change_rax: history.fs_change_result[0],
        fs_change_rflags: history.fs_change_result[1],
        set_parm_value: history.set_parm_value,
        last_rax: history.last_result[0],
        last_rflags: history.last_result[1],
        ..XiChildFault::default()
    };
    if let Some((path, host, entry, site)) = crate::m3_witness::path_fields(f.path) {
        d.path = path;
        d.path_host = host;
        d.path_entry = entry;
        if let Some(site) = site {
            d.site_rip = site.guest_rip;
            d.site_width = u64::from(site.width);
        }
    }
    (d.origin, d.cause) = match f.origin {
        FaultOrigin::GuestException(c) => (
            1,
            match c {
                FaultCause::Divide => 1,
                FaultCause::InvalidOpcode => 2,
                FaultCause::InstructionLength => 3,
                FaultCause::NonCanonical => 4,
                FaultCause::RequiredAlignment => 5,
                FaultCause::InvalidMxcsr => 6,
                FaultCause::IretNt => 7,
                FaultCause::IretSelector => 8,
                FaultCause::PendingX87 => 9,
                FaultCause::Breakpoint => 10,
                FaultCause::DebugTrap => 11,
                _ => 0,
            },
        ),
        FaultOrigin::GuestMap => (2, 0),
        FaultOrigin::TrapFetch => (3, 0),
        FaultOrigin::HostAccess => (4, 0),
        FaultOrigin::SoftwareInterrupt => (5, 0),
        _ => (0, 0),
    };
    d.class = match f.class {
        FaultClass::Fault => 1,
        FaultClass::Trap => 2,
        FaultClass::Unknown => 0,
    };
    d.vector = known(&mut d, 0, f.vector, u64::from);
    (d.error_kind, d.error, d.error_mask) = error(f.error_code);
    d.instruction_len = known(&mut d, 1, f.instruction_len, u64::from);
    d.address = known(&mut d, 2, f.address, |a| a.value());
    if let Knowledge::Known(a) = f.address {
        d.precision = match a.precision() {
            AddressPrecision::ExactByte => 1,
            AddressPrecision::TransferAddress => 2,
        };
        d.space = match a.space() {
            AddressSpace::Linear => 1,
            AddressSpace::RealModePhysical => 2,
        };
    }
    d.operand_base = known(&mut d, 3, f.operand_base, |a| a);
    d.operand_size = known(&mut d, 4, f.operand_size, u64::from);
    d.access = known(&mut d, 5, f.access, access);
    d.transfer_access = known(&mut d, 6, f.transfer_access, access);
    d.transfer_size = known(&mut d, 7, f.transfer_size, u64::from);
    d.transfer_unit = match f.transfer_unit {
        TransferUnit::Bytes => 1,
        TransferUnit::FetchByte => 2,
    };
    if let Some(p) = f.projection {
        d.projection = 1;
        (d.projection_kind, d.projection_error, d.projection_mask) = error(p.error_code());
        d.projection_fetch = u64::from(p.is_fetch());
    }
    if let Some(raw) = f.raw_host_fault {
        d.raw = 1;
        d.raw_platform = match raw.platform {
            HostFaultPlatform::LinuxX86_64 => 1,
            HostFaultPlatform::FreeBsdX86_64 => 2,
            HostFaultPlatform::MacOsX86_64 => 3,
            HostFaultPlatform::LinuxAarch64 => 4,
            HostFaultPlatform::FreeBsdAarch64 => 5,
            HostFaultPlatform::MacOsAarch64 => 6,
            _ => 0,
        };
        for (bit, (dst, value)) in [
            (&mut d.raw_trap, raw.trap_number),
            (&mut d.raw_error, raw.error_code),
            (&mut d.raw_address, raw.fault_address),
            (&mut d.raw_esr, raw.esr),
            (&mut d.raw_signal, raw.signal.map(|v| v as i64 as u64)),
            (
                &mut d.raw_signal_code,
                raw.signal_code.map(|v| v as i64 as u64),
            ),
            (&mut d.raw_signal_address, raw.signal_address),
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(value) = value {
                d.raw_known |= 1 << bit;
                *dst = value;
            }
        }
    }
    d.registers = match f.registers {
        RegisterProgress::InstructionEntry => 1,
        RegisterProgress::CompletedInstruction => 2,
        RegisterProgress::RepRestart => 3,
        RegisterProgress::Unknown => 0,
    };
    d.ram = match f.ram {
        MemoryEffects::None => 1,
        MemoryEffects::PossiblyPartial => 2,
        MemoryEffects::Unknown => 0,
    };
    if let Some(rep) = &f.rep {
        use x86jit_core::ir::StrOp;
        d.rep = 1;
        d.rep_source = rep.source();
        d.rep_destination = rep.destination();
        d.rep_remaining = rep.remaining();
        d.rep_address_bits = u64::from(rep.address_bits());
        d.rep_element_size = u64::from(rep.element_size());
        d.rep_df = u64::from(rep.direction_flag());
        d.rep_flags = rep.flags();
        d.rep_op = match rep.operation() {
            StrOp::Movs => 1,
            StrOp::Stos => 2,
            StrOp::Lods => 3,
            StrOp::Cmps => 4,
            StrOp::Scas => 5,
            StrOp::Ins => 6,
            StrOp::Outs => 7,
        };
    }
    d
}
