// SPDX-License-Identifier: BSD-2-Clause
//! Private probe sites for packet H. Scalars are runtime IDs/counts, never guest
//! bytes/addresses. These sites alone prove neither an engine path nor a worker.
pub const SNAPSHOT: u32 = 1;
pub const LEASE_RELEASED: u32 = 2;
pub const CALL_ENTER: u32 = 3;
pub const COMPLETION_READY: u32 = 4;
pub const COMPLETION_IMPORTED: u32 = 5;
pub const DISPOSED: u32 = 6;
pub const REBUILT: u32 = 7;
pub const COPY_WINDOW_FROZEN: u32 = 8;
pub const COPY_WINDOW_THAWED: u32 = 9;
pub const RUN_RETURN: u32 = 10;
pub const SHUTDOWN_WORKERS: u32 = 11;
pub const SHUTDOWN_CANCELLED: u32 = 12;
pub const SHUTDOWN_HANDLES: u32 = 13;
pub const RESTORED_SOURCE: u32 = 14;
pub const RESTORED_POLICY: u32 = 15;
pub const RESTORED_CONFIG: u32 = 16;
pub const MEMBERS: u32 = 17;
pub const LEASES: u32 = 18;
pub const EXECUTED: u32 = 19;
pub const ROLE: u32 = 20;
pub const GUARD: u32 = 21;
pub const PRODUCTS: u32 = 22;
pub const CONTROL_ERROR: u32 = 23;
pub const HOST_ATFORK: u32 = 24;
pub const HOST_ACTIVITY: u32 = 25;

// EXECUTED's high slot bit distinguishes syscall-exit evidence from the older
// interruption/fault descriptor. The remaining slot bits hold the guest number;
// detail is the engine's SYSCALL instruction RIP. RUN_RETURN carries the saved
// RIP past it in slot and the validated encoding length in detail (0 without a
// qualifying path). Syscall evidence has no chain-link flag. No inferred path
// is emitted.
pub const SYSCALL_EXIT_PATH: u64 = 1 << 63;

fn syscall_path(vcpu: &x86jit_core::Vcpu) -> Option<(x86jit_core::FaultPath, u64)> {
    // Owned metadata for the Syscall just returned, cleared on the next run's
    // entry (including unwind). Never infer a path from flags or compilation.
    let e = vcpu.syscall_evidence()?;
    Some((e.path(), e.rip()))
}

fn syscall_encoding(vm: &x86jit_core::Vm, instruction_rip: u64, saved_rip: u64) -> Option<u64> {
    // x86 instructions are at most 15 bytes. Accept exactly legacy prefixes
    // followed by 0F 05: no REX, INT, SYSENTER or preceding instructions.
    let Some(len @ 2..=15) = saved_rip.checked_sub(instruction_rip) else {
        return None;
    };
    let mut bytes = [0; 15];
    let bytes = &mut bytes[..len as usize];
    (vm.read_bytes(instruction_rip, bytes).is_ok()
        && bytes[len as usize - 2..] == [0x0f, 0x05]
        && bytes[..len as usize - 2].iter().all(|b| {
            matches!(
                b,
                0xf0 | 0xf2 | 0xf3 | 0x2e | 0x36 | 0x3e | 0x26 | 0x64 | 0x65 | 0x66 | 0x67
            )
        }))
    .then_some(len)
}

fn syscall_path_row(
    vm: &x86jit_core::Vm,
    evidence: Option<(x86jit_core::FaultPath, u64)>,
    code: u64,
    saved_rip: u64,
) -> Option<(u32, u64, u64, u64, u64)> {
    use x86jit_core::FaultPath as P;
    let (path, instruction_rip) = evidence?;
    let len = syscall_encoding(vm, instruction_rip, saved_rip)?;
    // Checked exits use a function entry, which can precede all exact transfer
    // sites. Validate the owned key and optional site without inventing a site
    // or deriving an execution path from a code-map lookup.
    let mapped = |host_pc, site| {
        host_pc != 0
            && x86jit_core::codemap::contains(host_pc)
            && x86jit_core::codemap::lookup_trap(host_pc) == site
    };
    let kind = match path {
        P::Interpreter => 1,
        P::CompiledBlock { host_pc, site } if mapped(host_pc, site) => 2,
        P::Region {
            entry_rip,
            host_pc,
            site,
        } if entry_rip != 0 && mapped(host_pc, site) => 3,
        _ => return None,
    };
    Some((
        EXECUTED,
        kind,
        SYSCALL_EXIT_PATH | code,
        instruction_rip,
        len,
    ))
}

/// Runs at the actual validated SYSCALL exit, before BEGIN/exec/wait forwarding
/// and before the next run can clear engine-owned metadata. Ordinary runs emit
/// nothing. Boundary observations alone never establish a compiled path.
pub fn syscall_exit(
    vm: &x86jit_core::Vm,
    vcpu: &x86jit_core::Vcpu,
    flags: u32,
    code: u64,
    rip: u64,
) {
    if flags & xi_abi::XI_START_M3_WITNESS == 0 || !matches!(code, 2 | 251 | 59 | 7) {
        return;
    }
    let mut encoding_len = 0;
    if let Some((stage, kind, call, instruction_rip, len)) =
        syscall_path_row(vm, syscall_path(vcpu), code, rip)
    {
        record(stage, kind, call, instruction_rip);
        encoding_len = len;
    }
    record(RUN_RETURN, code, rip, encoding_len);
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn orbis_xlate_m3t3_runtime(stage: u32, generation: u64, slot: u64, detail: u64) {
    #[cfg(test)]
    CAPTURE.with(|c| {
        if let Some(rows) = &mut *c.borrow_mut() {
            rows.push((stage, generation, slot, detail));
        }
    });
    if crate::m3_witness::enabled() {
        crate::m3_witness::report(
            xi_abi::XI_REPORT_M3T3_BASE + stage,
            generation,
            slot,
            detail,
        );
    }
}
pub use orbis_xlate_m3t3_runtime as record;

/// Only engine-owned execution evidence, copied before the next run clears it.
pub fn executed(vcpu: &x86jit_core::Vcpu, exit: &x86jit_core::Exit, flags: u32) {
    use x86jit_core::FaultPath as P;
    if !crate::m3_witness::enabled() {
        return;
    }
    let interruption = vcpu.interruption_evidence();
    if let Some((_, deferred, kinds, count)) = crate::m3_witness::interruption_report(vcpu) {
        record(GUARD, kinds, count, deferred);
    }
    let path = interruption
        .map(|e| e.path())
        .or_else(|| exit.fault_metadata().map(|e| e.path()));
    let kind = match path {
        Some(P::Interpreter) => 1,
        Some(P::CompiledBlock { .. }) => 2,
        Some(P::Region { .. }) => 3,
        Some(path @ P::Helper { .. }) => match crate::m3_witness::path_fields(path) {
            Some((kind, _, _, _)) => kind,
            None => return,
        },
        // Exclusive backend plus an actual returned run, never configuration alone.
        None if flags & xi_abi::XI_START_M3_INTERPRETER != 0 => 1,
        _ => return,
    };
    let chain = interruption.is_some_and(|e| e.chain_link());
    let deferred = interruption.is_some_and(|e| e.deferred());
    record(EXECUTED, kind, u64::from(chain), u64::from(deferred));
}

#[cfg(test)]
thread_local! {
    static CAPTURE: std::cell::RefCell<Option<Vec<(u32,u64,u64,u64)>>> = const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
pub fn capture<T>(f: impl FnOnce() -> T) -> (T, Vec<(u32, u64, u64, u64)>) {
    CAPTURE.with(|c| {
        assert!(c.borrow().is_none());
        *c.borrow_mut() = Some(Vec::new());
    });
    let result = f();
    (result, CAPTURE.with(|c| c.borrow_mut().take().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use x86jit_core::{
        Backend, Exit, FaultPath, InterpreterBackend, Prot, Reg, RegionCaps, RegionKind, Vm,
        VmConfig,
    };
    use x86jit_cranelift::JitBackend;

    fn mapped(backend: Box<dyn Backend>, bytes: &[u8]) -> Vm {
        let mut vm = Vm::with_backend(VmConfig::flat(0x4000), backend);
        vm.map(0x1000, 4096, Prot::RX, RegionKind::Ram).unwrap();
        vm.write_bytes(0x1000, bytes).unwrap();
        vm
    }

    #[test]
    fn syscall_exit_requires_current_owned_path_and_explicit_profile() {
        let caps = RegionCaps {
            max_blocks: 8,
            max_icount: 64,
        };
        for kind in 1..=3 {
            for gate in [&[0x0f, 0x05][..], &[0x66, 0x0f, 0x05][..]] {
                let backend: Box<dyn Backend> = match kind {
                    1 => Box::new(InterpreterBackend),
                    2 => Box::new(JitBackend::new()),
                    _ => Box::new(JitBackend::with_superblocks(caps)),
                };
                // Authored two-block loop so the region is actually multi-block.
                let mut code = vec![0xeb, 0, 0x90];
                let instruction_rip = 0x1000 + code.len() as u64;
                code.extend_from_slice(gate);
                let saved_rip = 0x1000 + code.len() as u64;
                let displacement = -(code.len() as i8 + 2);
                code.extend_from_slice(&[0xeb, displacement as u8]);
                let mut vm = mapped(backend, &code);
                if kind == 3 {
                    vm.test_support_force_region(0x1000, caps, 0x1f80).unwrap();
                }
                let mut cpu = vm.new_vcpu();
                cpu.set_reg(Reg::Rip, 0x1000);
                assert!(syscall_path(&cpu).is_none());
                for code in [2, 251, 59, 7, 7] {
                    assert!(matches!(cpu.run(&vm, Some(32)), Exit::Syscall));
                    assert_eq!(cpu.cpu.rip, saved_rip);
                    assert_eq!(cpu.syscall_evidence().unwrap().rip(), instruction_rip);
                    assert!(cpu.interruption_evidence().is_none());
                    let (_, rows) = capture(|| syscall_exit(&vm, &cpu, 0, code, saved_rip));
                    assert!(rows.is_empty());
                    let (_, rows) = capture(|| {
                        syscall_exit(&vm, &cpu, xi_abi::XI_START_M3_WITNESS, 3, saved_rip)
                    });
                    assert!(rows.is_empty());
                    let (_, rows) = capture(|| {
                        syscall_exit(&vm, &cpu, xi_abi::XI_START_M3_WITNESS, code, saved_rip)
                    });
                    assert_eq!(
                        rows,
                        [
                            (EXECUTED, kind, SYSCALL_EXIT_PATH | code, instruction_rip),
                            (RUN_RETURN, code, saved_rip, gate.len() as u64),
                        ]
                    );
                }
                assert!(matches!(cpu.run(&vm, Some(0)), Exit::BudgetExhausted));
                assert!(syscall_path(&cpu).is_none());
                let (_, rows) =
                    capture(|| syscall_exit(&vm, &cpu, xi_abi::XI_START_M3_WITNESS, 2, saved_rip));
                assert_eq!(rows, [(RUN_RETURN, 2, saved_rip, 0)]); // no invented path
            }
        }
    }

    #[test]
    fn syscall_path_requires_complete_encoding_and_code_map_identity() {
        let mut vm = mapped(Box::new(InterpreterBackend), &[0x0f, 0x05]);
        assert_eq!(syscall_path_row(&vm, None, 2, 0x1002), None);
        let site = x86jit_core::GuestTrapSite {
            host_offset: 0,
            guest_rip: 0x1000,
            access: x86jit_core::GuestAccessKind::Read,
            width: 1,
        };
        for path in [
            FaultPath::Unknown,
            FaultPath::CompiledBlock {
                host_pc: 1,
                site: None,
            },
            FaultPath::CompiledBlock {
                host_pc: 0,
                site: Some(site),
            },
            FaultPath::Region {
                host_pc: 1,
                entry_rip: 0,
                site: Some(site),
            },
            FaultPath::Region {
                host_pc: 0,
                entry_rip: 0x1000,
                site: Some(site),
            },
            FaultPath::Region {
                host_pc: 1,
                entry_rip: 0x1000,
                site: None,
            },
        ] {
            assert_eq!(syscall_path_row(&vm, Some((path, 0x1000)), 2, 0x1002), None);
        }
        for saved_rip in [0, 0x0fff, 0x1000, 0x1001, 0x1003, u64::MAX] {
            assert_eq!(
                syscall_path_row(&vm, Some((FaultPath::Interpreter, 0x1000)), 2, saved_rip),
                None
            );
        }
        // Equal post-SYSCALL evidence was the prepared adapter's wrong contract.
        assert_eq!(
            syscall_path_row(&vm, Some((FaultPath::Interpreter, 0x1002)), 2, 0x1002),
            None
        );
        // Unmapped and overflow/wrap spans cannot bind, even with owned identity.
        for (start, end) in [
            (0x3000, 0x3002),
            (u64::MAX - 1, 1),
            (u64::MAX - 2, u64::MAX),
        ] {
            assert_eq!(
                syscall_path_row(&vm, Some((FaultPath::Interpreter, start)), 2, end),
                None
            );
        }
        let valid: &[&[u8]] = &[
            &[0x0f, 0x05],
            &[
                0xf0, 0xf2, 0xf3, 0x2e, 0x36, 0x3e, 0x26, 0x64, 0x65, 0x66, 0x67, 0x0f, 0x05,
            ],
            &[
                0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x0f,
                0x05,
            ],
        ];
        let invalid: &[&[u8]] = &[
            &[0x90, 0x0f, 0x05],       // preceding instruction
            &[0x0f, 0x05, 0x0f, 0x05], // two syscalls
            &[0x48, 0x0f, 0x05],       // REX is not a legacy prefix
            &[0xcd, 0x80],             // INT 80
            &[0x0f, 0x34],             // SYSENTER
            &[0x0f, 0x05, 0x90],       // trailing byte
            &[
                0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66,
                0x0f, 0x05,
            ],
        ];
        for (encodings, accepted) in [(valid, true), (invalid, false)] {
            for bytes in encodings {
                vm.write_bytes(0x1000, bytes).unwrap();
                let row = syscall_path_row(
                    &vm,
                    Some((FaultPath::Interpreter, 0x1000)),
                    2,
                    0x1000 + bytes.len() as u64,
                );
                assert_eq!(row.is_some(), accepted, "encoding {bytes:x?}");
                if accepted {
                    assert_eq!(
                        row,
                        Some((
                            EXECUTED,
                            1,
                            SYSCALL_EXIT_PATH | 2,
                            0x1000,
                            bytes.len() as u64
                        ))
                    );
                }
            }
        }
    }
}
