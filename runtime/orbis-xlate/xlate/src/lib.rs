// SPDX-License-Identifier: BSD-2-Clause
//! S32 XI v5 prototype with process-owned engine generations.
//! Ordered engine shutdown and independent copying-fork reconstruction.
pub mod c1_config;
pub mod c1_embed;
pub mod c1_metrics;
pub mod cpu;
mod coherence;
pub mod fetch;
pub mod lifecycle;
mod m3_compile;
mod memory_report;
pub mod m3_witness;
pub mod run;
#[cfg(any(test, target_os = "freebsd"))]
pub mod shared_child;
pub mod signals;
#[cfg(any(test, target_os = "freebsd"))]
mod sparse_alloc;
pub mod view;
mod worker;

#[cfg(any(test, target_os = "freebsd"))]
#[cfg_attr(test, allow(dead_code))]
mod smoke;
#[cfg(any(test, target_os = "freebsd"))]
#[cfg_attr(test, allow(dead_code))] // Host tests use the injected self-test boundary only.
mod sys;

#[cfg(any(test, target_os = "freebsd"))]
#[cfg_attr(test, allow(dead_code))]
mod threads;

#[cfg(all(target_os = "freebsd", not(test)))]
mod entry {
    use super::{c1_embed, cpu, fetch, run, signals, smoke, sys, view};
    use core::ffi::{c_char, c_int};
    use std::sync::Arc;
    use x86jit_core::{CpuidOverrides, HostRam, HostRamError, Prot, RegionKind, Vm, VmConfig};
    use xi_abi::*;

    // The guest view stops at min(vm_map_max, 2^47), leaving hole/band untagged.
    // Compiled/helper data accesses still reach their host backing (oracle only).
    const SPAN_CAP: u64 = 1 << 47;

    extern "C" {
        static __ehdr_start: u8;
        static _end: u8;
    }

    /// The kernel owns the sparse identity window. This deliberately accepts the
    /// HostRam safety gap documented in XI.md section 9 (oracle only).
    pub(super) fn identity_vm(
        lo: u64,
        hi: u64,
        start: &XiStart,
        backend: Box<dyn x86jit_core::Backend>,
    ) -> Result<Vm, u64> {
        let regions = view::guest_regions(
            lo,
            hi,
            (start.xs_hole_lo, start.xs_hole_hi),
            (start.xs_band_lo, start.xs_band_hi),
        )?;
        let mut vm_config = VmConfig::reserved(hi);
        vm_config.consistency = c1_embed::consistency();
        let mut vm = Vm::with_backend_host_ram(
            vm_config,
            backend,
            HostRam {
                ptr: lo as *mut u8,
                len: (hi - lo) as usize,
                guest_base: lo,
                dtor: Box::new(|_, _| {}),
                protect: None,
            },
        )
        .map_err(|error| match error {
            HostRamError::Misaligned => 1u64,
            HostRamError::GuestBaseOutOfBounds => 2,
            HostRamError::BackingTooSmall => 3,
            HostRamError::NonCanonicalSpan => 4,
        })?;
        for (begin, end) in regions {
            if begin == end {
                continue;
            }
            vm.map(begin, (end - begin) as usize, Prot::RWX, RegionKind::Ram)
                .map_err(|_| 22u64)?;
        }
        // Ordinary execution stays eager. C1 changes require explicit test flags.
        c1_embed::configure(&mut vm, start.xs_flags);
        // Interpreter/helper/fetch accesses must return through upstream fixups.
        vm.mem.set_host_fault_recovery(true);
        Ok(vm)
    }

    fn rebuild_generation(start: &XiStart) -> Result<super::lifecycle::Generation, u64> {
        let (backend, metrics) = c1_embed::backend(start.xs_flags).map_err(|_| 22u64)?;
        let mut vm = identity_vm(
            start.xs_w_lo.max(xi_abi::XI_GUEST_MINUSER),
            start.xs_w_hi.min(SPAN_CAP),
            start,
            backend,
        )?;
        let reference = cpu::ReferenceCpu::embedded().map_err(|_| 22u64)?;
        #[cfg(target_arch = "x86_64")]
        let table = reference
            .validate_host(
                cpu::host_cpuid,
                cpu::HostCpuSource::default().xcr0().ok_or(78u64)?,
            )
            .map_err(|error| {
                eprintln!("orbis-xlate: {error}");
                22u64
            })?;
        #[cfg(target_arch = "aarch64")]
        let table = reference.table;
        vm.set_cpuid_table(Some(table));
        vm.set_x87_pointer_model(x86jit_core::X87PointerModel::Amd);
        vm.set_cpu_source(Some(Arc::new(cpu::HostCpuSource::default())));
        let fetch = fetch::FetchPages::install(&mut vm, super::threads::fetch_verdict);
        Ok(super::lifecycle::Generation {
            vm: Arc::new(vm),
            fetch,
            metrics,
        })
    }

    fn init_failed(code: u32, error: u64) -> ! {
        sys::report(XI_REPORT_INIT, u64::from(code), error, 0);
        sys::native_exit(70)
    }

    fn check_band<T>(start: &XiStart, value: &T) {
        let addr = core::ptr::from_ref(value) as u64;
        if !run::in_band(start, addr, core::mem::size_of::<T>()) {
            init_failed(XI_INIT_BAND, addr);
        }
    }

    // The C main trampoline calls this without Rust lang_start (signal changes).
    #[no_mangle]
    pub extern "C" fn orbis_xlate_main(
        argc: c_int,
        _argv: *const *const c_char,
        _envp: *const *const c_char,
    ) -> c_int {
        if argc != 0 {
            return smoke::main();
        }
        super::memory_report::PROCESS.reset(super::memory_report::monotonic_ns, std::process::id);
        // Keep the first heap allocation alive until native_exit so its address
        // remains meaningful after registration supplies the band boundaries.
        let first_heap = Box::new(0u64);
        let mut ctx = Box::new(run::new_context());
        let ctx_ptr = core::ptr::from_mut(ctx.as_mut());
        std::panic::set_hook(Box::new(|info| {
            let line = info
                .location()
                .map_or(0, |location| u64::from(location.line()));
            sys::report(XI_REPORT_PANIC, line, 0, 0);
            sys::native_exit(70);
        }));
        let mut start = XiStart {
            xs_band_lo: XI_HOST_BAND_LO,
            xs_band_hi: XI_HOST_BAND_HI,
            ..XiStart::default()
        };
        // Registration itself rejects an out-of-band block. Name that failure
        // before calling it, using the frozen host placement constants.
        check_band(&start, first_heap.as_ref());
        check_band(&start, ctx.as_ref());
        let mut transport = signals::Transport::new(ctx_ptr)
            .unwrap_or_else(|error| init_failed(XI_INIT_REGISTER, error));
        if let Err(error) = sys::register_process(&mut start, transport.registration()) {
            init_failed(XI_INIT_REGISTER, error);
        }
        if !start.header_valid() {
            init_failed(XI_INIT_START, 22);
        }
        let lo = start.xs_w_lo.max(xi_abi::XI_GUEST_MINUSER);
        let hi = start.xs_w_hi.min(SPAN_CAP);
        if start.xs_anon_base >= hi {
            init_failed(XI_INIT_SPAN, start.xs_anon_base);
        }
        check_band(&start, first_heap.as_ref());
        check_band(&start, ctx.as_ref());
        let image_lo = core::ptr::addr_of!(__ehdr_start) as u64;
        let image_hi = core::ptr::addr_of!(_end) as u64;
        let stack = core::ptr::addr_of!(start) as u64;
        assert!(start.xs_hole_lo == XI_HOST_HOLE_LO && start.xs_hole_hi == XI_HOST_HOLE_HI);
        assert!(start.xs_band_lo == XI_HOST_BAND_LO && start.xs_band_hi == XI_HOST_BAND_HI);
        assert!(lo < hi);
        assert!(
            start.xs_hole_lo <= image_lo && image_lo < image_hi && image_hi <= XI_HOST_IMAGE_HI
        );
        assert!(
            start.xs_hole_lo <= XI_HOST_STACK_TOP - XI_HOST_MAIN_STACK_SIZE
                && XI_HOST_STACK_TOP <= start.xs_hole_hi
        );
        assert!((XI_HOST_STACK_TOP - XI_HOST_MAIN_STACK_SIZE..XI_HOST_STACK_TOP).contains(&stack));
        let (backend, metrics) =
            c1_embed::backend(start.xs_flags).unwrap_or_else(|_| init_failed(XI_INIT_START, 22));
        let mut vm = Box::new(
            identity_vm(lo, hi, &start, backend)
                .unwrap_or_else(|error| init_failed(XI_INIT_MAP, error)),
        );
        sys::report(
            XI_REPORT_CONFIG,
            hi,
            run::x86jit_commit(),
            (if start.xs_flags & XI_START_PUBLISH_FP != 0 {
                u64::from(XI_CFG_FP_PUBLISH)
            } else {
                0
            }) | (if vm.precise_split_stores() {
                u64::from(XI_CFG_PRECISE_SPLIT_STORES)
            } else {
                0
            }) | u64::from(start.xs_flags & XI_START_C1_MASK),
        );
        let source = cpu::HostCpuSource::default();
        let reference = cpu::ReferenceCpu::embedded().unwrap_or_else(|error| {
            eprintln!("orbis-xlate: {error}");
            init_failed(XI_INIT_MAP, 22)
        });
        #[cfg(target_arch = "x86_64")]
        let (xcr0, table) = {
            let xcr0 = source.xcr0().unwrap_or_else(|| init_failed(XI_INIT_MAP, 78));
            let table = reference.validate_host(cpu::host_cpuid, xcr0).unwrap_or_else(|error| {
                for mismatch in error.lines() {
                    eprintln!("orbis-xlate: {mismatch}");
                }
                init_failed(XI_INIT_MAP, 22)
            });
            (xcr0, table)
        };
        #[cfg(target_arch = "aarch64")]
        let (xcr0, table) = (reference.xcr0, reference.table); // modeled x86 state
        vm.set_cpuid_table(Some(table));
        vm.set_x87_pointer_model(x86jit_core::X87PointerModel::Amd);
        let fetch = fetch::FetchPages::install(&mut vm, super::threads::fetch_verdict);
        vm.set_cpu_source(Some(Arc::new(source)));
        check_band(&start, vm.as_ref());
        if start.xs_flags & XI_START_M3_REGION != 0 {
            vm.test_support_force_region(start.xs_rip, c1_embed::M3_REGION_CAPS, start.xs_mxcsr)
                .unwrap_or_else(|_| init_failed(XI_INIT_MAP, 22));
        }
        let vm: Arc<Vm> = Arc::from(vm);
        let mut vcpu = vm.new_vcpu_with_cpuid_overrides(CpuidOverrides {
            xcr0: Some(xcr0),
            ..CpuidOverrides::default()
        });
        cpu::assign_context(&mut vcpu.cpu);
        cpu::seed_selectors(&mut vcpu.cpu);
        run::start_process(&mut vcpu, &start);
        transport.bind(&vcpu);
        if start.xs_flags & XI_START_SELFTEST != 0 {
            unsafe { sys::run_selftest(&start, &mut vcpu, ctx_ptr) };
        }
        // Test-only rendezvous: H attaches pid probes to this stopped image,
        // then SIGCONT resumes before the first guest instruction. No runtime
        // signal disposition is installed. Ordinary/C1 execution never stops.
        if start.xs_flags & (XI_START_M3_WITNESS | XI_START_M3_PREATTACHED) == XI_START_M3_WITNESS {
            let (pid, _, failed) = unsafe { sys::syscall6(20, [0; 6]) };
            if failed {
                init_failed(XI_INIT_START, pid);
            }
            let (error, _, failed) = unsafe { sys::syscall6(37, [pid, 17, 0, 0, 0, 0]) };
            if failed {
                init_failed(XI_INIT_START, error);
            }
        }
        transport.clear_handles();
        let process = super::threads::PROCESS.get_or_init(|| {
            super::lifecycle::Process::new(super::lifecycle::Generation { vm, fetch, metrics })
        });
        // amd64 inherits FreeBSD's executable shared trampoline page; ARM64
        // installs a private authored x86 page instead (sce_xi.c).
        #[cfg(target_arch = "x86_64")]
        process.startup_shared_code();
        let tid = u64::from(start.xs_tid);
        let slot = process
            .insert(
                tid,
                vcpu,
                Box::new(transport.with_context(ctx).with_anchor(first_heap)),
            )
            .unwrap_or_else(|error| init_failed(XI_INIT_START, error));
        let mut forwarder =
            super::threads::ThreadForwarder::new(process, slot, start, rebuild_generation);
        let stop = unsafe {
            run::dispatch_owned(
                &mut process.access_serviced(slot, super::threads::service_slot),
                ctx_ptr,
                start.xs_flags,
                &mut forwarder,
            )
        };
        if stop.kind == run::THREAD_EXIT {
            process.remove_current(slot);
            return -1; // Rust returns before C pthread_exit.
        }
        sys::report(XI_REPORT_EXIT, u64::from(stop.kind), stop.rip, stop.detail);
        sys::native_exit(70)
    }
}
