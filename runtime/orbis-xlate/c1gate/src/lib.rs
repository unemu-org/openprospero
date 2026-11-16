// SPDX-License-Identifier: BSD-2-Clause
//! Native publication/syscall proxy planning and signed timing arithmetic.
#[path = "../../xlate/src/c1_config.rs"]
pub mod config;
pub mod options;
pub mod report;
#[path = "../../c1run/src/sha256.rs"]
pub mod sha256;
pub mod state;

// Exactly the dispatcher implementation, without constructing a JIT/backend.
#[cfg(feature = "engine")]
#[path = "../../xlate/src/publication.rs"]
pub mod publication;
#[cfg(all(
    feature = "engine",
    target_os = "freebsd",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[path = "../../xlate/src/syscall.rs"]
pub mod syscall;

#[cfg(all(test, feature = "engine"))]
mod engine_tests {
    use super::{publication, state};
    use x86jit_core::{InterpreterBackend, Vm, VmConfig};

    #[test]
    fn xi_round_trips_nonzero_engine_metadata_and_handler_edits() {
        let vm = Vm::with_backend(VmConfig::flat(4096), Box::new(InterpreterBackend));
        let mut vcpu = vm.new_vcpu();
        vcpu.cpu.fpu_fop = state::FP_FOP;
        vcpu.cpu.fpu_fip = state::FP_FIP;
        vcpu.cpu.fpu_fdp = state::FP_FDP;
        vcpu.cpu.fpu_fcs = 0x33;
        vcpu.cpu.fpu_fds = 0x2b;
        let mut ctx = publication::new_context();
        unsafe { publication::publish(&raw mut ctx, &mut vcpu, 0, 0, false) };
        assert_eq!(ctx.xc_fx[6..8], state::FP_FOP.to_le_bytes());
        assert_eq!(ctx.xc_fx[8..16], state::FP_FIP.to_le_bytes());
        assert_eq!(ctx.xc_fx[16..24], state::FP_FDP.to_le_bytes());
        assert_eq!((vcpu.cpu.fpu_fcs, vcpu.cpu.fpu_fds), (0x33, 0x2b));
        // A signal handler's edits must reach the engine and survive re-export.
        ctx.xc_fx[6..8].copy_from_slice(&0x321u16.to_le_bytes());
        ctx.xc_fx[8..16].copy_from_slice(&0xfedc_ba98_0000_1234u64.to_le_bytes());
        ctx.xc_fx[16..24].copy_from_slice(&0x1234_5678_ffff_0000u64.to_le_bytes());
        let expected = ctx.xc_fx;
        unsafe {
            publication::import(
                &raw mut ctx,
                &mut vcpu,
                publication::ImportReason::SignalContext,
            )
            .unwrap();
            publication::publish(&raw mut ctx, &mut vcpu, 0, 0, false);
        }
        assert_eq!(ctx.xc_fx, expected);
        // REX.W carries 64-bit offsets in the selector slots.
        assert_eq!((vcpu.cpu.fpu_fcs, vcpu.cpu.fpu_fds), (0, 0));
    }
}
