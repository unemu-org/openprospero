// SPDX-License-Identifier: BSD-2-Clause
//! Shared XI publication; used by dispatch and the native C1 proxy.
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use x86jit_core::x87::{exec_fxstate, FpMem};
use x86jit_core::Vcpu;
use xi_abi::*;

/// Private, bounded view of canonical guest FXSAVE bytes.
struct ContextFp(*mut u8);

impl FpMem for ContextFp {
    fn load(&self, addr: u64, buf: &mut [u8]) -> bool {
        if addr
            .checked_add(buf.len() as u64)
            .is_none_or(|end| end > 512)
        {
            return false;
        }
        for (i, byte) in buf.iter_mut().enumerate() {
            *byte = unsafe { read_volatile(self.0.add(addr as usize + i)) };
        }
        true
    }

    fn store(&self, addr: u64, bytes: &[u8]) -> bool {
        if addr
            .checked_add(bytes.len() as u64)
            .is_none_or(|end| end > 512)
        {
            return false;
        }
        for (i, byte) in bytes.iter().enumerate() {
            unsafe { write_volatile(self.0.add(addr as usize + i), *byte) };
        }
        true
    }
}

/// No reference to the shared block survives publication or a kernel call.
/// READ: x86jit-core/src/state.rs:46-60 uses x86 encoding order for cpu.gpr.
///
/// # Safety
/// `ctx` must point to a live, initialized, XI_CTX_ALIGN-aligned XiCtx owned
/// exclusively by this thread for the duration of publication. No shared-block
/// reference may survive this call or a subsequent synchronous kernel call.
pub unsafe fn publish(ctx: *mut XiCtx, vcpu: &mut Vcpu, _flags: u32, rip: u64, syscall: bool) {
    publish_cpu(ctx, &mut vcpu.cpu, rip, syscall);
}

/// Allocation-free publication for the restricted child. No vCPU or engine owner.
/// # Safety
/// Same exclusive XI context contract as `publish`.
pub unsafe fn publish_cpu(
    ctx: *mut XiCtx,
    cpu: &mut x86jit_core::CpuState,
    rip: u64,
    syscall: bool,
) {
    let rflags = cpu.rflags() | 0x200;
    let mut gpr = cpu.gpr;
    if syscall {
        gpr[XI_GPR_RCX as usize] = cpu.gpr[10];
        gpr[XI_GPR_R11 as usize] = rflags;
    }
    write_volatile(addr_of_mut!((*ctx).xc_gpr), gpr);
    write_volatile(addr_of_mut!((*ctx).xc_rip), rip);
    write_volatile(addr_of_mut!((*ctx).xc_rflags), rflags);
    write_volatile(addr_of_mut!((*ctx).xc_fsbase), cpu.fs_base);
    write_volatile(addr_of_mut!((*ctx).xc_gsbase), cpu.gs_base);
    write_volatile(addr_of_mut!((*ctx).xc_ret), 0);
    write_volatile(addr_of_mut!((*ctx).xc_aux), [0; 2]);
    // The owned XI block retains fault_addr/err/trapno/mc_flags: CpuState has
    // no equivalents. Preserve the last imported handler/417 metadata so the
    // next queued signal saves that complete image. Dispatch replaces trap
    // metadata on a new fault; new_context seeds initial mc_flags once.
    // FreeBSD fast_syscall_common sets tf_err=2. The Orbis argument-fetch
    // hook initializes its otherwise undefined trapno/addr slots to zero
    // before any AST can export them. Mirror that syscall image, including
    // after a previous trap/417. Non-syscall publication preserves imports.
    if syscall {
        write_volatile(addr_of_mut!((*ctx).xc_err), 2);
        write_volatile(addr_of_mut!((*ctx).xc_trapno), 0);
        write_volatile(addr_of_mut!((*ctx).xc_fault_addr), 0);
    }
    write_volatile(addr_of_mut!((*ctx).xc_cs), cpu.cs);
    write_volatile(addr_of_mut!((*ctx).xc_ss), cpu.ss);
    write_volatile(addr_of_mut!((*ctx).xc_ds), cpu.ds);
    write_volatile(addr_of_mut!((*ctx).xc_es), cpu.es);
    write_volatile(addr_of_mut!((*ctx).xc_fs), cpu.fs);
    write_volatile(addr_of_mut!((*ctx).xc_gs), cpu.gs);
    write_volatile(
        addr_of_mut!((*ctx).xc_state_kind),
        if syscall {
            XI_STATE_SYSCALL
        } else {
            XI_STATE_ASYNC
        },
    );
    write_volatile(
        addr_of_mut!((*ctx).xc_xstate_bv),
        u64::from(XI_GUEST_XSTATE_MASK),
    );
    write_volatile(addr_of_mut!((*ctx).xc_reserved), 0);
    // xc_event_seq is the current image's provenance, preserved across calls.
    {
        // XI carries the canonical REX.W image: the engine owns FOP and the
        // full 64-bit FIP/FDP. Selectors have no slots in this image format.
        let mem = ContextFp(addr_of_mut!((*ctx).xc_fx).cast());
        assert!(exec_fxstate(cpu, &mem, 0, false).is_none());
        for i in 0..16 {
            let bytes = cpu.ymm_hi[i].to_le_bytes();
            for (j, byte) in bytes.into_iter().enumerate() {
                write_volatile(
                    addr_of_mut!((*ctx).xc_ymmh).cast::<u8>().add(i * 16 + j),
                    byte,
                );
            }
        }
        write_volatile(addr_of_mut!((*ctx).xc_flags), XI_CTX_FP);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ImportError {
    Malformed,
    Fp,
}

/// Only ordinary syscall completions preserve selectors absent from XI v3.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportReason {
    SyscallReturn,
    SignalContext,
}

/// Stage the complete image before changing the vCPU. No host FP/TLS is touched.
/// Metadata absent from CpuState stays in the owned XI block across publication.
/// # Safety
/// The block obeys the same exclusive synchronous-call contract as publish.
pub unsafe fn import(
    ctx: *mut XiCtx,
    vcpu: &mut Vcpu,
    reason: ImportReason,
) -> Result<(), ImportError> {
    let mut image = read_volatile(ctx);
    if image.xc_size as usize != core::mem::size_of::<XiCtx>()
        || image.xc_flags != XI_CTX_FP
        || image.xc_pad0 != 0
        || image.xc_reserved != 0
        || image.xc_mc_flags & !XI_GUEST_MC_FLAGS_MASK != 0
        || image.xc_xstate_bv & !u64::from(XI_GUEST_XSTATE_MASK) != 0
        || !matches!(image.xc_state_kind, XI_STATE_SYSCALL | XI_STATE_ASYNC)
    {
        return Err(ImportError::Malformed);
    }
    let mut cpu = vcpu.cpu.clone();
    // XI v3 is a wide FXSAVE image: it has full FIP/FDP but no FCS/FDS
    // slots. The engine's wide restore clears them; a syscall must not.
    // Handler entry and 417 may initialize/reset FP; never retain stale local
    // selectors there. Selector edits in 417 still need an ABI extension.
    let selectors = (cpu.fpu_fcs, cpu.fpu_fds);
    // AMD's ES-clear FXSAVE image contains zeros even when FNSTENV would
    // reveal recorded pointers. A syscall does not execute FXRSTOR natively;
    // retain that latent environment across its otherwise complete XI image.
    let pointers = (cpu.fpu_fip, cpu.fpu_fdp, cpu.fpu_fop);
    let amd_latent =
        cpu.x87_pointer_model == x86jit_core::X87PointerModel::Amd && cpu.fpu_sw & 0x80 == 0;
    if exec_fxstate(&mut cpu, &ContextFp(image.xc_fx.as_mut_ptr()), 0, true).is_some() {
        return Err(ImportError::Fp);
    }
    if reason == ImportReason::SyscallReturn {
        (cpu.fpu_fcs, cpu.fpu_fds) = selectors;
        if amd_latent && cpu.fpu_sw & 0x80 == 0 {
            (cpu.fpu_fip, cpu.fpu_fdp, cpu.fpu_fop) = pointers;
        }
    }
    for i in 0..16 {
        cpu.ymm_hi[i] = u128::from_le_bytes(image.xc_ymmh[i * 16..i * 16 + 16].try_into().unwrap());
    }
    cpu.gpr = image.xc_gpr;
    cpu.rip = image.xc_rip;
    cpu.flags.set_flags16(image.xc_rflags as u16);
    cpu.rflags_system = image.xc_rflags & x86jit_core::state::RFLAGS_SYSTEM_MASK;
    cpu.fs_base = image.xc_fsbase;
    cpu.gs_base = image.xc_gsbase;
    cpu.cs = image.xc_cs;
    cpu.ss = image.xc_ss;
    cpu.ds = image.xc_ds;
    cpu.es = image.xc_es;
    cpu.fs = image.xc_fs;
    cpu.gs = image.xc_gs;
    vcpu.cpu = cpu;
    Ok(())
}

pub fn new_context() -> XiCtx {
    XiCtx {
        xc_size: core::mem::size_of::<XiCtx>() as u32,
        xc_flags: 0,
        xc_gpr: [0; 16],
        xc_rip: 0,
        xc_rflags: 0,
        xc_fsbase: 0,
        xc_gsbase: 0,
        xc_ret: 0,
        xc_pad0: 0,
        xc_aux: [0; 2],
        xc_fx: [0; 512],
        xc_ymmh: [0; 256],
        xc_fault_addr: 0,
        xc_err: 0,
        xc_trapno: 0,
        // FreeBSD amd64 exec_setregs initializes TF_HASSEGS, not the mask.
        xc_mc_flags: 1,
        xc_cs: 0,
        xc_ss: 0,
        xc_ds: 0,
        xc_es: 0,
        xc_fs: 0,
        xc_gs: 0,
        xc_state_kind: 0,
        xc_event_seq: 0,
        xc_xstate_bv: 0,
        xc_reserved: 0,
    }
}
