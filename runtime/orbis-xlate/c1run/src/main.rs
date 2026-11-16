// SPDX-License-Identifier: BSD-2-Clause
//! Compute-only standalone runner. Builds/runs are supervisor operations.
mod shared_backend;
use c1run::{
    config::Ordering,
    cpu_profile::Profile,
    elf::{self, Manifest},
    metrics::{lock_payloads, Boundary, LockSample, Snapshot},
    options::Options,
    protocol::{Protocol, Reply, RESULT_SIZE},
    rendezvous::Rendezvous,
    sha256,
};
use std::{
    fs::File,
    io::Read,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use x86jit_core::{
    CpuidLeaf, CpuidOutOfRange, CpuidOverrides, CpuidRegisters, CpuidTable, Exit, MemConsistency,
    Prot, Reg, RegionCaps, RegionKind, Vcpu, Vm, VmConfig,
};
use x86jit_cranelift::{CompiledCodeKind, HostTarget, JitBackend, LockTelemetrySnapshot, OptLevel};

fn bounded_file(path: &str, max: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| e.to_string())?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err("input exceeds size limit".into());
    }
    Ok(bytes)
}
fn text_file(path: &str) -> Result<String, String> {
    String::from_utf8(bounded_file(path, 64 * 1024)?).map_err(|e| e.to_string())
}
fn registers(r: [u32; 4]) -> CpuidRegisters {
    CpuidRegisters::new(r[0], r[1], r[2], r[3])
}

fn emit(key: &str, value: impl std::fmt::Display) {
    println!("{key}={value}");
}
fn measured(enabled: bool, value: u64) -> String {
    if enabled {
        value.to_string()
    } else {
        "UNMEASURED".into()
    }
}

fn emit_snapshot(prefix: &str, totals: Snapshot, observer: bool) {
    for (key, value) in [("calls", totals.calls), ("compile_ns", totals.compile_ns)] {
        emit(&format!("{prefix}_{key}"), value);
    }
    for (key, value) in [
        ("blocks", totals.blocks),
        ("regions", totals.regions),
        ("host_bytes", totals.host_bytes),
    ] {
        emit(&format!("{prefix}_{key}"), measured(observer, value));
    }
    emit(
        &format!("{prefix}_instructions"),
        totals
            .instructions
            .map_or("UNMEASURED".into(), |v| v.to_string()),
    );
}

struct Worker {
    protocol: Protocol,
    calls: u64,
    quanta: u64,
    instructions: Option<u64>,
    exit_ns: u64,
}
fn execute(
    vm: &Vm,
    mut vcpu: Vcpu,
    manifest: &Manifest,
    options: &Options,
    observed: &Option<Arc<Mutex<Snapshot>>>,
    start: Instant,
    thread: usize,
    rendezvous: Option<&Rendezvous>,
) -> Result<Worker, String> {
    let mut protocol = Protocol::for_thread(manifest.clone(), thread as u64)?;
    let mut calls = 0u64;
    let mut quanta = 0u64;
    loop {
        if start.elapsed().as_millis() > u128::from(options.timeout_ms) {
            return Err("timeout".into());
        }
        // Finite budget is per dispatch. Also cap total dispatched blocks conservatively.
        let quantum = 100_000u64.min(
            options
                .block_limit
                .checked_sub(quanta)
                .ok_or("block limit")?,
        );
        if quantum == 0 {
            return Err("block limit".into());
        }
        let exit = vcpu.run(vm, Some(quantum));
        if start.elapsed().as_millis() > u128::from(options.timeout_ms) {
            return Err("timeout".into());
        }
        quanta = quanta.checked_add(quantum).ok_or("block budget overflow")?;
        match exit {
            Exit::BudgetExhausted => continue,
            Exit::Syscall => {}
            other => return Err(format!("unexpected guest exit: {other:?}")),
        }
        let mut opcode = [0; 2];
        let rip = vcpu.reg(Reg::Rip);
        vm.read_bytes(
            rip.checked_sub(2).ok_or("invalid syscall RIP")?,
            &mut opcode,
        )
        .map_err(|_| "invalid syscall RIP")?;
        if opcode != [0x0f, 0x05] {
            return Err("only syscall instruction is supported".into());
        }
        calls = calls.checked_add(1).ok_or("call counter overflow")?;
        let number = vcpu.reg(Reg::Rax);
        let arguments =
            [Reg::Rdi, Reg::Rsi, Reg::Rdx, Reg::R10, Reg::R8, Reg::R9].map(|r| vcpu.reg(r));
        let now = u64::try_from(start.elapsed().as_nanos()).map_err(|_| "clock overflow")?;
        let mut totals = observed
            .as_ref()
            .map(|c| *c.lock().unwrap())
            .unwrap_or_default();
        totals.calls = calls;
        totals.compile_ns = vm.backend.compile_ns();
        totals.instructions = options.config.count.then(|| vcpu.executed_instructions());
        let mut result = [0; RESULT_SIZE];
        let record = if number == 4 {
            if arguments[2] != RESULT_SIZE as u64 {
                return Err("invalid write size".into());
            }
            vm.read_bytes(arguments[1], &mut result)
                .map_err(|_| "result outside mapped guest memory")?;
            Some(result.as_slice())
        } else {
            None
        };
        match protocol.handle(number, arguments, record, Boundary { ns: now, totals })? {
            Reply::Barrier => {
                rendezvous
                    .ok_or("unexpected barrier")?
                    .arrive(start + Duration::from_millis(options.timeout_ms))?;
                vcpu.set_reg(Reg::Rax, 0);
                vcpu.set_reg(Reg::Rcx, rip);
                vcpu.set_reg(Reg::R11, vcpu.flags().to_rflags());
                let mut flags = vcpu.flags();
                flags.cf = false;
                vcpu.set_flags(flags);
            }
            Reply::Return(value) => {
                // Mirror syscall clobbers and success carry, with no host syscall.
                vcpu.set_reg(Reg::Rax, value);
                vcpu.set_reg(Reg::Rcx, rip);
                vcpu.set_reg(Reg::R11, vcpu.flags().to_rflags());
                let mut flags = vcpu.flags();
                flags.cf = false;
                vcpu.set_flags(flags);
            }
            Reply::Exit => break,
        }
    }
    Ok(Worker {
        protocol,
        calls,
        quanta,
        instructions: options.config.count.then(|| vcpu.executed_instructions()),
        exit_ns: u64::try_from(start.elapsed().as_nanos()).map_err(|_| "clock overflow")?,
    })
}

fn emit_locks(prefix: &str, snapshot: LockTelemetrySnapshot, drained: bool) {
    let entries = [
        snapshot.compile_serial,
        snapshot.default_module,
        snapshot.nondefault_module,
    ]
    .map(|s| LockSample {
        acquisitions: s.acquisitions,
        total_hold_ns: s.total_hold_ns,
        max_hold_ns: s.max_hold_ns,
        total_wait_ns: s.total_wait_ns,
        max_wait_ns: s.max_wait_ns,
        hold_histogram: s.hold_histogram,
        wait_histogram: s.wait_histogram,
    });
    let rows = lock_payloads(&entries);
    emit(&format!("{prefix}_schema"), "openprospero.c1-lock.v2");
    emit(
        &format!("{prefix}_scope"),
        "process-cumulative-completed-acquisitions",
    );
    emit(&format!("{prefix}_drained"), drained);
    emit(&format!("{prefix}_empty"), rows[0].2 != 0);
    emit(
        &format!("{prefix}_saturated"),
        rows[1..].iter().any(|r| r.1 == u64::MAX || r.2 == u64::MAX),
    );
    for (tag, a, b) in rows {
        emit(&format!("{prefix}_row_{tag}"), format!("{a},{b}"));
    }
}

fn run() -> Result<(), String> {
    let options = Options::parse(std::env::args().skip(1))?;
    let config = options.config;
    let plan = config.plan()?;
    if config.ordering == Ordering::EntsoVerified
        && !cfg!(all(target_arch = "aarch64", target_os = "freebsd"))
    {
        return Err("EnTSO attestation is only valid on arm64 FreeBSD/HVF".into());
    }
    let timeout = options.timeout_ms;
    let block_limit = options.block_limit;
    let bytes = bounded_file(&options.elf, elf::MAX_FILE)?;
    let manifest_text = text_file(&options.manifest)?;
    let manifest = Manifest::parse(&manifest_text)?;
    manifest.approve_timing(config.primary)?;
    elf::validate(&bytes, &manifest)?;
    let profile_text = text_file(&options.cpuid)?;
    let profile = Profile::parse(&profile_text)?;
    let mut cpuid = CpuidTable::new(CpuidOutOfRange::Fixed(registers(profile.fallback)));
    for (&leaf, &value) in &profile.constants {
        cpuid
            .leaves
            .insert(leaf, CpuidLeaf::Constant(registers(value)));
    }
    for (&leaf, snapshot) in &profile.indexed {
        cpuid.leaves.insert(
            leaf,
            CpuidLeaf::Indexed {
                subleaves: snapshot
                    .subleaves
                    .iter()
                    .map(|(&sub, &value)| (sub, registers(value)))
                    .collect(),
                invalid_subleaf: registers(snapshot.invalid),
            },
        );
    }
    let backend = Arc::new(JitBackend::with_options(
        plan.regions.then_some(RegionCaps {
            max_blocks: plan.region_max_blocks as usize,
            max_icount: plan.region_max_instructions,
        }),
        HostTarget::Native,
        if plan.optimize {
            OptLevel::Speed
        } else {
            OptLevel::None
        },
    ));
    backend.set_lock_telemetry(!config.primary);
    if config.count {
        backend.enable_icount();
    }
    // No observer allocation, callback, timer or histogram when disabled.
    let observed = config
        .observer
        .then(|| Arc::new(Mutex::new(Snapshot::default())));
    if let Some(counters) = observed.clone() {
        backend.set_compiled_code_observer(move |code| {
            let mut c = counters.lock().unwrap();
            match code.kind {
                CompiledCodeKind::Block => c.blocks += 1,
                CompiledCodeKind::Region => c.regions += 1,
            }
            c.host_bytes += u64::from(code.host_len);
        });
    }
    let tier_handle = backend.tier_up_handle();
    let mut vm_config = VmConfig::flat(elf::MEMORY_SIZE);
    vm_config.consistency = match config.ordering {
        Ordering::FullTso => MemConsistency::FullTso,
        Ordering::EntsoVerified => MemConsistency::Fast,
    };
    let mut vm = Vm::with_backend(
        vm_config,
        Box::new(shared_backend::SharedBackend(Arc::clone(&backend))),
    );
    vm.set_tier_up_after(plan.threshold);
    vm.set_tier_up_background(plan.background);
    vm.set_tier_up_region_after(None);
    vm.set_cpuid_table(Some(cpuid));
    for segment in &manifest.loads {
        let len = ((segment.memory_size + 4095) & !4095) as usize;
        let prot = match segment.flags {
            4 => Prot::R,
            5 => Prot::RX,
            6 => Prot::RW,
            _ => unreachable!(),
        };
        vm.map(segment.address, len, prot, RegionKind::Ram)
            .map_err(|e| format!("map: {e:?}"))?;
        // Host loader write bypasses guest permissions at this pin (memory.rs).
        vm.write_bytes(
            segment.address,
            &bytes[segment.offset as usize..(segment.offset + segment.file_size) as usize],
        )
        .map_err(|e| format!("load: {e:?}"))?;
    }
    vm.map(
        elf::STACK_BASE,
        elf::STACK_SIZE * manifest.threads(),
        Prot::RW,
        RegionKind::Ram,
    )
    .map_err(|e| format!("stack: {e:?}"))?;
    let threads = manifest.threads();
    let mut cpus = Vec::new();
    for thread in 0..threads {
        let mut cpu = vm.new_vcpu_with_cpuid_overrides(CpuidOverrides {
            xcr0: Some(profile.xcr0),
            ..CpuidOverrides::default()
        });
        cpu.set_reg(Reg::Rip, manifest.entry);
        cpu.set_reg(Reg::Rdi, thread as u64);
        cpu.set_reg(
            Reg::Rsp,
            elf::STACK_BASE + (thread + 1) as u64 * elf::STACK_SIZE as u64 - 16,
        );
        vm.write_bytes(cpu.reg(Reg::Rsp), &[0; 16])
            .map_err(|e| format!("stack seed: {e:?}"))?;
        cpus.push(cpu);
    }
    // Strict reset boundary: configuration/loading finished, no vCPU/compiler active.
    tier_handle.wait_idle();
    if !config.primary {
        backend.reset_lock_telemetry();
    }
    let start = Instant::now();
    let workers = if threads == 1 {
        vec![execute(
            &vm,
            cpus.pop().unwrap(),
            &manifest,
            &options,
            &observed,
            start,
            0,
            None,
        )?]
    } else {
        let rendezvous = Rendezvous::default();
        std::thread::scope(|scope| {
            let handles: Vec<_> = cpus
                .into_iter()
                .enumerate()
                .map(|(thread, cpu)| {
                    let (vm, manifest, options, observed, barrier) =
                        (&vm, &manifest, &options, &observed, &rendezvous);
                    scope.spawn(move || {
                        // Cancel even during unwinding, before the supervisor joins the peer.
                        struct Cancel<'a>(&'a Rendezvous);
                        impl Drop for Cancel<'_> {
                            fn drop(&mut self) {
                                self.0.cancel();
                            }
                        }
                        let guard = Cancel(barrier);
                        let result = execute(
                            vm,
                            cpu,
                            manifest,
                            options,
                            observed,
                            start,
                            thread,
                            Some(barrier),
                        );
                        if result.is_ok() {
                            std::mem::forget(guard);
                        }
                        result
                    })
                })
                .collect();
            // Join every worker before propagating failure. No leaked running peer.
            let results: Vec<_> = handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("worker panicked".into())))
                .collect();
            results.into_iter().collect::<Result<Vec<_>, String>>()
        })?
    };
    let calls = workers.iter().map(|w| w.calls).sum();
    let quanta = workers.iter().map(|w| w.quanta).sum();
    let instructions = config
        .count
        .then(|| workers.iter().map(|w| w.instructions.unwrap()).sum());
    let locks_at_exit = (!config.primary).then(|| backend.lock_telemetry());
    let exit_ns = workers.iter().map(|w| w.exit_ns).max().unwrap();
    let mut at_exit = observed
        .as_ref()
        .map(|c| *c.lock().unwrap())
        .unwrap_or_default();
    at_exit.calls = calls;
    at_exit.compile_ns = vm.backend.compile_ns();
    at_exit.instructions = instructions;
    // Background completion is separate from guest wall time; never subtract compile_ns.
    tier_handle.wait_idle();
    let mut after_drain = observed
        .as_ref()
        .map(|c| *c.lock().unwrap())
        .unwrap_or_default();
    after_drain.calls = calls;
    after_drain.compile_ns = vm.backend.compile_ns();
    after_drain.instructions = at_exit.instructions;
    let locks_after_drain = (!config.primary).then(|| backend.lock_telemetry());
    for (key, value) in [
        ("c1run_schema", if threads == 1 { "1" } else { "2" }),
        ("valid", "true"),
        ("boundary", "compute-only-runner-dispatch"),
        ("address_mode", "flat-offset-owned"),
        ("guest_profile", "EPYC-Rome-v1"),
        ("host_os", std::env::consts::OS),
        ("host_arch", std::env::consts::ARCH),
        ("x86jit_pin", env!("C1_X86JIT_COMMIT")),
        ("mode", config.mode.name()),
        ("ordering", config.ordering.name()),
        ("temperature", if manifest.warm { "warm" } else { "cold" }),
        ("frame_pointers", "backend-forced"),
        ("publication", "not-applicable"),
        ("aot_cache", "disabled"),
        ("translator_peak_bytes", "UNMEASURED"),
        (
            "helper_interpreter_ordering",
            "residual-unless-entso-verified",
        ),
        ("clock", "process-monotonic-std-instant"),
        (
            "lock_hold",
            if config.primary {
                "UNMEASURED"
            } else {
                "VERSIONED"
            },
        ),
        (
            "lock_wait",
            if config.primary {
                "UNMEASURED"
            } else {
                "VERSIONED"
            },
        ),
        ("compile_failures", "UNMEASURED"),
        ("timed_corrected_ns", "UNMEASURED"),
        ("marker_boundary", "runner-syscall-exit-receive"),
        (
            "snapshot_scope",
            if threads == 1 {
                "process-cumulative-single-vcpu"
            } else {
                "process-cumulative-shared-vm"
            },
        ),
        (
            "compile_time_scope",
            "elapsed-including-lock-wait-not-additive",
        ),
        (
            "instruction_scope",
            "interpreter-plus-compiled-block-entry-including-helpers-no-faults",
        ),
    ] {
        emit(key, value);
    }
    for (key, value) in [
        ("cpuid_sha256", sha256::digest(profile_text.as_bytes())),
        (
            "runner_manifest_sha256",
            sha256::digest(manifest_text.as_bytes()),
        ),
        (
            "fixture_manifest_sha256",
            manifest.fixture_manifest_hash.clone(),
        ),
        ("elf_sha256", manifest.hash.clone()),
        (
            "threshold",
            plan.threshold.map_or("none".into(), |v| v.to_string()),
        ),
    ] {
        emit(key, value);
    }
    for (key, value) in [
        ("count", config.count),
        ("observer", config.observer),
        ("primary", config.primary),
        ("background", plan.background),
        ("regions", plan.regions),
    ] {
        emit(key, value);
    }
    for (key, value) in [
        ("region_max_blocks", u64::from(plan.region_max_blocks)),
        (
            "region_max_instructions",
            u64::from(plan.region_max_instructions),
        ),
        ("workload", manifest.workload),
        ("guest_backing_bytes", elf::MEMORY_SIZE),
        ("iterations", manifest.iterations),
        ("work", manifest.work),
        ("checksum", manifest.checksum),
        (
            "payload_source_instructions_per_invocation",
            manifest.payload_instructions,
        ),
        ("timeout_ms", timeout),
        ("block_limit", block_limit),
        ("block_quantum", 100_000),
        ("conservative_block_budget_charged", quanta),
    ] {
        emit(key, value);
    }
    emit("run_to_exit_ns", exit_ns);
    emit_snapshot("process_at_exit", at_exit, config.observer);
    emit_snapshot("process_after_drain", after_drain, config.observer);
    emit("threads", threads);
    if threads == 2 {
        let first_start = workers
            .iter()
            .map(|w| w.protocol.phases.boundaries[1].ns)
            .min()
            .unwrap();
        let last_end = workers
            .iter()
            .map(|w| w.protocol.phases.boundaries[2].ns)
            .max()
            .unwrap();
        emit("contention_raw_ns", last_end - first_start);
    }
    if let Some(snapshot) = locks_at_exit {
        emit_locks("locks_at_exit", snapshot, false);
    }
    if let Some(snapshot) = locks_after_drain {
        emit_locks("locks_after_drain", snapshot, true);
    }
    for (thread, worker) in workers.iter().enumerate() {
        let prefix = if threads == 1 {
            String::new()
        } else {
            format!("thread_{thread}_")
        };
        if threads == 2 {
            emit(&format!("{prefix}id"), thread);
            emit(
                &format!("{prefix}barrier_ns"),
                worker.protocol.barrier_ns.ok_or("missing barrier")?,
            );
            emit(&format!("{prefix}barrier"), "released-before-start");
            emit(&format!("{prefix}calls"), worker.calls);
            emit(&format!("{prefix}checksum"), manifest.checksum);
            emit(&format!("{prefix}work"), manifest.work);
            emit(&format!("{prefix}run_to_exit_ns"), worker.exit_ns);
        }
        let timed = worker.protocol.phases.timed()?;
        emit(&format!("{prefix}timed_raw_ns"), timed.ns);
        emit_snapshot(&format!("{prefix}timed"), timed.totals, config.observer);
        for (i, boundary) in worker.protocol.phases.boundaries.iter().enumerate() {
            emit(&format!("{prefix}phase_{}_ns", i + 1), boundary.ns);
            emit_snapshot(
                &format!("{prefix}phase_{}_process", i + 1),
                boundary.totals,
                config.observer,
            );
        }
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("c1run_schema=1\nvalid=false\nerror={error}");
        std::process::exit(1);
    }
}
