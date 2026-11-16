// SPDX-License-Identifier: BSD-2-Clause
//! Plain FreeBSD execution, before XI: isolate the static runtime and JIT.
use crate::sys;
use x86jit_core::{
    BlockKey, CachedBlock, CpuMode, Exit, HostRam, Prot, Reg, RegionKind, Vm, VmConfig,
};
use x86jit_cranelift::JitBackend;

// fld1; fchs; mov eax, 42; hlt. Exercise the x87 JIT helper on either host ISA.
const CODE: [u8; 10] = [0xd9, 0xe8, 0xd9, 0xe0, 0xb8, 0x2a, 0, 0, 0, 0xf4];

fn check_syscalls(mut syscall6: impl FnMut(u64, [u64; 6]) -> (u64, u64, bool)) -> bool {
    // READ: FreeBSD sys/sys/{syscall.h,errno.h}: getpid=20, close=6, EBADF=9.
    // Use a valid syscall for the error probe: arm64 elf_machdep.c:103 sets
    // SV_SIGSYS, and kern_sig.c:3759-3780 signals nonexistent syscalls.
    // Both numbers have XI_TAG_NATIVE (zero) in bits 63..32 on either host ISA.
    let (pid, _, error) = syscall6(20, [0; 6]);
    let (errno, _, failed) = syscall6(6, [u64::MAX, 0, 0, 0, 0, 0]);
    !error && pid != 0 && failed && errno == 9
}

pub fn main() -> i32 {
    const BASE: u64 = 0x1000_0000;
    const LEN: u64 = 0x10000;
    const SYS_MMAP: u64 = 477;
    const FLAGS: u64 = 0x0010 | 0x4000 | 0x1000 | 0x0002; // FIXED|EXCL|ANON|PRIVATE

    // Exercise both raw-syscall return paths in the actual guest smoke run.
    if !check_syscalls(|number, args| unsafe { sys::syscall6(number, args) }) {
        eprintln!("orbis-xlate smoke: syscall convention failed");
        return 1;
    }
    let (addr, _, error) = unsafe { sys::syscall6(SYS_MMAP, [BASE, LEN, 3, FLAGS, u64::MAX, 0]) };
    if error || addr != BASE {
        eprintln!("orbis-xlate smoke: mmap failed: value={addr:#x}, error={error}");
        return 1;
    }
    unsafe {
        core::ptr::copy_nonoverlapping(CODE.as_ptr(), BASE as *mut u8, CODE.len());
    }
    let vm = match smoke_vm(BASE, LEN) {
        Ok(vm) => vm,
        Err(error) => {
            eprintln!("orbis-xlate smoke: VM setup failed: {error}");
            return 1;
        }
    };
    if !run(&vm, BASE) {
        return 1;
    }
    println!("orbis-xlate smoke: jit ok");
    0
}

fn run(vm: &Vm, base: u64) -> bool {
    let mut vcpu = vm.new_vcpu();
    vcpu.set_reg(Reg::Rip, base);
    vcpu.cpu.fpu_fop = 0x5ab;
    vcpu.cpu.fpu_fdp = 0x1234_5678_9abc_def0;
    vcpu.cpu.fpu_fds = 0x2b;
    vcpu.cpu.cs = 0x33;
    let exit = vcpu.run(vm, None);
    if !matches!(exit, Exit::Hlt) || vcpu.reg(Reg::Rax) != 42 {
        eprintln!(
            "orbis-xlate smoke: exit={exit:?}, rax={}",
            vcpu.reg(Reg::Rax)
        );
        return false;
    }
    // Masked register operations update FIP/FCS, retain FOP and FDP/FDS.
    // This checks engine behavior, without asserting a native AMD pointer policy.
    if vcpu.cpu.fpu_fip != base + 2
        || vcpu.cpu.fpu_fcs != 0x33
        || vcpu.cpu.fpu_fop != 0x5ab
        || vcpu.cpu.fpu_fdp != 0x1234_5678_9abc_def0
        || vcpu.cpu.fpu_fds != 0x2b
    {
        eprintln!("orbis-xlate smoke: x87 metadata failed");
        return false;
    }
    let mut ctx = crate::run::new_context();
    unsafe { crate::run::publication::publish(&raw mut ctx, &mut vcpu, 0, base, false) };
    if ctx.xc_fx[6..8] != 0x5abu16.to_le_bytes()
        || ctx.xc_fx[8..16] != (base + 2).to_le_bytes()
        || ctx.xc_fx[16..24] != 0x1234_5678_9abc_def0u64.to_le_bytes()
    {
        eprintln!("orbis-xlate smoke: XI x87 export failed");
        return false;
    }
    let expected = ctx.xc_fx;
    vcpu.cpu.fpu_fop = 0;
    vcpu.cpu.fpu_fip = 0;
    vcpu.cpu.fpu_fdp = 0;
    unsafe {
        if crate::run::publication::import(
            &raw mut ctx,
            &mut vcpu,
            crate::run::publication::ImportReason::SignalContext,
        )
        .is_err()
        {
            eprintln!("orbis-xlate smoke: XI x87 import failed");
            return false;
        }
        crate::run::publication::publish(&raw mut ctx, &mut vcpu, 0, base, false);
    }
    // SDM Vol. 1, "x87 FPU Instruction and Operand (Data) Pointers":
    // FXRSTOR in 64-bit mode with REX.W=1 clears FCS/FDS. XI's signal
    // image uses that format; only ordinary syscall imports retain selectors.
    if ctx.xc_fx != expected || (vcpu.cpu.fpu_fcs, vcpu.cpu.fpu_fds) != (0, 0) {
        eprintln!("orbis-xlate smoke: XI x87 round trip failed");
        return false;
    }
    if !matches!(
        vm.cache.get(BlockKey::new(base, CpuMode::Long64)),
        Some(CachedBlock::Compiled { .. })
    ) {
        eprintln!("orbis-xlate smoke: no compiled JIT block");
        return false;
    }
    true
}

fn smoke_vm(base: u64, len: u64) -> Result<Vm, &'static str> {
    let mut vm = Vm::with_backend_host_ram(
        VmConfig::reserved(base + len),
        Box::new(JitBackend::new()),
        HostRam {
            ptr: base as *mut u8,
            len: len as usize,
            guest_base: base,
            dtor: Box::new(|_, _| {}),
            protect: None,
        },
    )
    .map_err(|_| "host RAM")?;
    vm.set_precise_split_stores(true);
    vm.map(base, len as usize, Prot::RWX, RegionKind::Ram)
        .map_err(|_| "map")?;
    Ok(vm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke_syscalls_encode_native_numbers_and_arguments() {
        let mut calls = Vec::new();
        assert!(check_syscalls(|number, args| {
            assert_eq!(
                number >> xi_abi::XI_TAG_SHIFT,
                u64::from(xi_abi::XI_TAG_NATIVE)
            );
            calls.push((number, args));
            match number {
                20 => (123, 0, false),
                6 => (9, 0, true),
                _ => panic!("smoke must use implemented native syscalls"),
            }
        }));
        assert_eq!(calls, [(20, [0; 6]), (6, [u64::MAX, 0, 0, 0, 0, 0])]);
    }

    #[test]
    fn smoke_syscalls_check_carry_and_errno() {
        for pid in [(0, 0, false), (9, 0, true)] {
            assert!(!check_syscalls(|number, _| if number == 20 {
                pid
            } else {
                (9, 0, true)
            }));
        }
        for error in [(9, 0, false), (78, 0, true), (0, 0, false)] {
            assert!(!check_syscalls(|number, _| if number == 20 {
                (123, 0, false)
            } else {
                error
            }));
        }
    }

    #[test]
    fn shared_smoke_factory_enables_precise_split_stores() {
        #[repr(align(4096))]
        struct Page([u8; 4096]);
        let mut memory = Box::new(Page([0; 4096]));
        let base = memory.0.as_mut_ptr() as u64;
        let vm = smoke_vm(base, 0x1000).unwrap();
        assert!(vm.precise_split_stores());
        drop(vm);
        drop(memory);
    }

    #[test]
    fn jit_smoke_reaches_hlt_with_42() {
        let mut vm = Vm::with_backend(VmConfig::flat(0x4000), Box::new(JitBackend::new()));
        vm.map(0x1000, 0x1000, Prot::RWX, RegionKind::Ram).unwrap();
        vm.write_bytes(0x1000, &CODE).unwrap();
        assert!(run(&vm, 0x1000));
    }
}
