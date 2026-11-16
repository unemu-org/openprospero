// SPDX-License-Identifier: BSD-2-Clause
//! Native FreeBSD proxy adapter. Building/running this is a supervisor action.
#[cfg(all(
    target_os = "freebsd",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod native {
    use c1gate::{
        options::Options,
        publication::{new_context, publish},
        report::{validate_native_returns, Cell, Timing},
        sha256, state, syscall,
    };
    use std::{cell::RefCell, hint::black_box, time::Instant};
    use x86jit_core::{
        x87::{exec_fxstate, FpMem},
        Flags, InterpreterBackend, Reg, Vcpu, Vm, VmConfig,
    };
    use xi_abi::{XiCtx, XI_START_PUBLISH_FP, XI_VERSION};

    type Reply = (u64, u64, bool);

    fn seed(vcpu: &mut Vcpu) {
        vcpu.cpu.gpr = state::gpr();
        vcpu.set_reg(Reg::Rip, state::RIP);
        vcpu.set_reg(Reg::FsBase, state::FSBASE);
        vcpu.set_reg(Reg::GsBase, state::GSBASE);
        let mut flags = Flags::default();
        flags.set_flags16(state::RFLAGS as u16);
        vcpu.set_flags(flags);
        vcpu.cpu.fpu_cw = state::FP_CW;
        vcpu.cpu.fpu_sw = state::FP_SW;
        vcpu.cpu.fpu_top = state::FP_TOP as _;
        vcpu.cpu.fpu_empty = state::FP_EMPTY;
        vcpu.cpu.fpu_fop = state::FP_FOP;
        vcpu.cpu.fpu_fip = state::FP_FIP;
        vcpu.cpu.fpu_fdp = state::FP_FDP;
        vcpu.cpu.mxcsr = state::MXCSR;
        for i in 0..8 {
            vcpu.cpu.fpr[i] = state::fpr(i);
        }
        for i in 0..16 {
            vcpu.set_xmm(i, state::xmm(i));
            vcpu.set_ymm_hi(i, state::ymm_hi(i));
        }
    }

    fn check_seed(vcpu: &Vcpu) -> Result<(), &'static str> {
        if vcpu.cpu.gpr != state::gpr()
            || vcpu.reg(Reg::Rip) != state::RIP
            || (vcpu.flags().to_rflags() | 0x200) != state::RFLAGS
            || vcpu.reg(Reg::FsBase) != state::FSBASE
            || vcpu.reg(Reg::GsBase) != state::GSBASE
            || vcpu.cpu.fpu_cw != state::FP_CW
            || vcpu.cpu.fpu_sw != state::FP_SW
            || vcpu.cpu.fpu_top as usize != state::FP_TOP
            || vcpu.cpu.fpu_empty != state::FP_EMPTY
            || vcpu.cpu.fpu_fop != state::FP_FOP
            || vcpu.cpu.fpu_fip != state::FP_FIP
            || vcpu.cpu.fpu_fdp != state::FP_FDP
            || vcpu.cpu.mxcsr != state::MXCSR
        {
            return Err("publication mutated seeded CPU/control state");
        }
        for i in 0..8 {
            if vcpu.cpu.fpr[i] != state::fpr(i) {
                return Err("publication mutated x87 state");
            }
        }
        for i in 0..16 {
            if vcpu.xmm(i) != state::xmm(i) || vcpu.ymm_hi(i) != state::ymm_hi(i) {
                return Err("publication mutated vector state");
            }
        }
        Ok(())
    }

    fn context() -> XiCtx {
        let mut ctx = new_context();
        ctx.xc_flags = u32::MAX;
        ctx.xc_ret = u32::MAX;
        ctx.xc_aux = [u64::MAX; 2];
        ctx.xc_fx.fill(state::POISON);
        ctx.xc_ymmh.fill(state::POISON);
        ctx
    }

    // Canonical serialization is an untimed reference for all 512 bytes,
    // including padding/reserved behavior. state.rs independently checks the
    // significant control/x87/XMM fields; it checks all YMM high halves directly.
    struct ReferenceFx(RefCell<[u8; 512]>);
    impl FpMem for ReferenceFx {
        fn load(&self, _: u64, _: &mut [u8]) -> bool {
            false
        }
        fn store(&self, addr: u64, bytes: &[u8]) -> bool {
            let Ok(start) = usize::try_from(addr) else {
                return false;
            };
            let Some(end) = start.checked_add(bytes.len()).filter(|end| *end <= 512) else {
                return false;
            };
            self.0.borrow_mut()[start..end].copy_from_slice(bytes);
            true
        }
    }
    fn reference_fx(vcpu: &Vcpu) -> Result<[u8; 512], &'static str> {
        let mem = ReferenceFx(RefCell::new([state::POISON; 512]));
        let mut cpu = vcpu.cpu.clone();
        if exec_fxstate(&mut cpu, &mem, 0, false).is_some() {
            return Err("canonical FXSAVE failed");
        }
        let fx = mem.0.into_inner();
        state::validate_fx_fields(&fx)?;
        Ok(fx)
    }

    fn host_fp_control() -> u64 {
        #[cfg(target_arch = "aarch64")]
        unsafe {
            let fpcr: u64;
            core::arch::asm!("mrs {}, fpcr", out(reg) fpcr, options(nomem, nostack));
            fpcr
        }
        #[cfg(target_arch = "x86_64")]
        unsafe {
            let mut mxcsr = 0u32;
            core::arch::asm!("stmxcsr [{}]", in(reg) &mut mxcsr, options(nostack));
            // MXCSR exception status is not numerical control.
            u64::from(mxcsr & !0x3f)
        }
    }

    fn batch(
        iterations: u64,
        expected: u64,
        vcpu: &mut Vcpu,
        ctx: *mut XiCtx,
        mut operation: impl FnMut(&mut Vcpu, *mut XiCtx) -> Reply,
    ) -> Result<u64, &'static str> {
        let mut failures = 0u64;
        let mut checksum = 0u64;
        let start = Instant::now();
        for i in 0..iterations {
            black_box(i);
            let result = black_box(operation(black_box(&mut *vcpu), black_box(ctx)));
            failures += u64::from(result.2 || result.0 != expected);
            checksum = checksum.wrapping_add(result.0);
        }
        let end = Instant::now();
        let elapsed = end.checked_duration_since(start).ok_or("clock reversal")?;
        black_box((failures, checksum));
        if failures != 0 || checksum != expected.wrapping_mul(iterations) {
            return Err("native return mismatch inside timed batch");
        }
        elapsed
            .as_nanos()
            .try_into()
            .map_err(|_| "batch duration overflow")
    }

    fn operations(
        cell: Cell,
        iterations: u64,
        pid: u64,
        vcpu: &mut Vcpu,
        ctx: *mut XiCtx,
    ) -> Result<u64, &'static str> {
        let flags = if cell.fp() { XI_START_PUBLISH_FP } else { 0 };
        match cell {
            Cell::PublishOff | Cell::PublishOn => batch(iterations, 0, vcpu, ctx, |vcpu, ctx| {
                // ctx is initialized, aligned and private to this thread.
                unsafe {
                    publish(ctx, vcpu, black_box(flags), state::RIP, true);
                }
                (0, 0, false)
            }),
            Cell::Native => batch(iterations, pid, vcpu, ctx, |_, _| {
                // Native untagged FreeBSD getpid, never XI registration/forwarding.
                unsafe { syscall::syscall6(20, black_box([0; 6])) }
            }),
            Cell::CombinedOff | Cell::CombinedOn => {
                batch(iterations, pid, vcpu, ctx, |vcpu, ctx| unsafe {
                    publish(ctx, vcpu, black_box(flags), state::RIP, true);
                    syscall::syscall6(20, black_box([0; 6]))
                })
            }
        }
    }

    fn empty(
        iterations: u64,
        expected: u64,
        vcpu: &mut Vcpu,
        ctx: *mut XiCtx,
    ) -> Result<u64, &'static str> {
        batch(iterations, expected, vcpu, ctx, |_, _| (expected, 0, false))
    }

    pub fn run() -> Result<(), String> {
        let options = Options::parse(std::env::args().skip(1))?;
        options.validate_target(std::env::consts::OS, std::env::consts::ARCH)?;
        // Interpreter backend only constructs state; no guest instruction runs.
        let vm = Vm::with_backend(VmConfig::flat(4096), Box::new(InterpreterBackend));
        let mut vcpu = vm.new_vcpu();
        seed(&mut vcpu);
        let host_control = host_fp_control();
        check_seed(&vcpu)?;
        let canonical_fx = reference_fx(&vcpu)?;
        let mut fp_bytes = [0u8; 768];
        for fp in [false, true] {
            let mut ctx = context();
            unsafe {
                publish(
                    &raw mut ctx,
                    &mut vcpu,
                    if fp { XI_START_PUBLISH_FP } else { 0 },
                    state::RIP,
                    true,
                );
            }
            state::validate_context(&ctx, fp, &canonical_fx)?;
            check_seed(&vcpu)?;
            if fp {
                fp_bytes[..512].copy_from_slice(&ctx.xc_fx);
                fp_bytes[512..].copy_from_slice(&ctx.xc_ymmh);
            }
        }
        let fp_sha256 = sha256::digest(&fp_bytes);
        let pid = u64::from(std::process::id());
        // Both are harmless untagged native calls; no pointers or descriptors
        // owned by the harness are passed to the intentional EBADF test.
        let success = unsafe { syscall::syscall6(20, [0; 6]) };
        let error = unsafe { syscall::syscall6(6, [u64::MAX, 0, 0, 0, 0, 0]) };
        validate_native_returns(pid, success, error)?;
        let mut results = Vec::with_capacity(5);
        for cell in Cell::order(options.fp_on_first) {
            let mut ctx = context();
            let ctx_ptr = &raw mut ctx;
            let expected = if cell.calls() { pid } else { 0 };
            let (raw, control_ns) = if options.control_first {
                let control_ns = empty(options.iterations, expected, &mut vcpu, ctx_ptr)?;
                let raw = operations(cell, options.iterations, pid, &mut vcpu, ctx_ptr)?;
                (raw, control_ns)
            } else {
                let raw = operations(cell, options.iterations, pid, &mut vcpu, ctx_ptr)?;
                let control_ns = empty(options.iterations, expected, &mut vcpu, ctx_ptr)?;
                (raw, control_ns)
            };
            if cell.publishes() {
                state::validate_context(&ctx, cell.fp(), &canonical_fx)?;
            }
            check_seed(&vcpu)?;
            results.push((cell, Timing::new(options.iterations, raw, control_ns)?));
        }
        if host_fp_control() != host_control {
            return Err("host FP numerical control changed".into());
        }
        // Emit only after every validation succeeds. Failed attempts have no
        // valid timing rows and must be retained with their stderr/exit status.
        println!("schema=openprospero.c1gate.v1\nvalid=true");
        println!(
            "boundary=publication-native-proxy\nreal_xi_ns=UNKNOWN\nadditional_xi_cost_ns=UNKNOWN"
        );
        println!("native_call_tag=untagged\nkernel_handler=included-in-native-roundtrip\nhvf_exit_cost_ns=UNMEASURED");
        println!(
            "environment_asserted={}\ntarget_os=freebsd\ntarget_arch={}",
            options.environment.name(),
            std::env::consts::ARCH
        );
        println!(
            "x86jit_commit={}\nxi_version={}\nctx_bytes=960\nfp_bytes_validated=768",
            env!("C1_X86JIT_COMMIT"),
            XI_VERSION
        );
        println!("fp_state_sha256={fp_sha256}");
        println!("mode={}\nmode_applies=false\ncount=off\nobserver=off\nordering_requested={}\nordering_action=none-no-guest-execution", options.config.mode.name(), options.config.ordering.name());
        println!(
            "timing={}\nclock=std-instant-monotonic\niterations={}",
            if options.config.primary {
                "primary"
            } else {
                "diagnostic"
            },
            options.iterations
        );
        println!(
            "pair_order={}\nfp_order={}",
            if options.control_first {
                "control-ops"
            } else {
                "ops-control"
            },
            if options.fp_on_first {
                "on-off"
            } else {
                "off-on"
            }
        );
        println!("pid={pid}\nsuccess_ret0={}\nsuccess_ret1_raw={}\nsuccess_carry={}\nerror_ret0={}\nerror_ret1_raw={}\nerror_carry={}", success.0, success.1, success.2, error.0, error.1, error.2);
        for (cell, timing) in &results {
            let prefix = cell.name();
            println!("{prefix}_raw_ns={}\n{prefix}_empty_ns={}\n{prefix}_corrected_ns={}\n{prefix}_per_operation_ns={:.6}", timing.raw_ns, timing.empty_ns, timing.corrected_ns(), timing.per_operation_ns());
        }
        for (name, on, off) in [
            ("publication", Cell::PublishOn, Cell::PublishOff),
            ("combined", Cell::CombinedOn, Cell::CombinedOff),
        ] {
            let get = |cell| results.iter().find(|r| r.0 == cell).unwrap().1;
            let delta = Timing::fp_delta_ns(get(on), get(off))?;
            println!(
                "{name}_fp_delta_batch_ns={delta}\n{name}_fp_delta_per_operation_ns={:.6}",
                delta as f64 / options.iterations as f64
            );
        }
        Ok(())
    }
}

fn main() {
    #[cfg(all(
        target_os = "freebsd",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    let result = native::run();
    #[cfg(not(all(
        target_os = "freebsd",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )))]
    let result: Result<(), String> =
        Err("c1gate execution requires native FreeBSD arm64 or amd64".into());
    if let Err(error) = result {
        println!("schema=openprospero.c1gate.v1\nvalid=false");
        eprintln!("c1gate: {error}");
        std::process::exit(1);
    }
}
