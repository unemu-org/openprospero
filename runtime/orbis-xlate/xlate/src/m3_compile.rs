// SPDX-License-Identifier: BSD-2-Clause
//! Explicit M3 test profile only. Real products in the retiring backend,
//! never published to the guest cache or executed as guest code.
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use x86jit_core::{
    ir::{IrBlock, IrOp, Val},
    vm::{TierUpRequest, TierUpSubmit, TierUpUnit},
    Backend, MemConsistency, ShutdownError, ShutdownReport,
};
use x86jit_cranelift::{JitBackend, TierUpHandle};
use xi_abi::*;

// Noncanonical symbolic PCs cannot alias an executable guest unit.
const COMPLETED: u64 = 0x8000_0000_0000_1000;
const INFLIGHT: u64 = 0x8000_0000_0000_2000;
const QUEUED: u64 = 0x8000_0000_0000_3000;
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Gate {
    armed: bool,
    entered: bool,
    release: bool,
    completed: bool,
}
pub struct Driver {
    handle: TierUpHandle,
    gate: Arc<(Mutex<Gate>, Condvar)>,
    started: bool,
    warm: Mutex<bool>,
}
impl Driver {
    pub fn install(jit: &mut JitBackend, flags: u32) -> Option<Self> {
        if flags & (XI_START_M3_WITNESS | XI_START_M3_COMPILE_HOLD)
            != XI_START_M3_WITNESS | XI_START_M3_COMPILE_HOLD
        {
            return None;
        }
        let gate = Arc::new((Mutex::new(Gate::default()), Condvar::new()));
        let observed = gate.clone();
        jit.set_compiled_code_observer(move |code| {
            let (lock, cv) = &*observed;
            let mut g = lock.lock().unwrap();
            if matches!(code.guest_rip, COMPLETED | INFLIGHT | QUEUED) {
                if code.guest_rip == COMPLETED {
                    g.completed = true;
                } else if code.guest_rip == INFLIGHT && g.armed {
                    g.entered = true;
                    cv.notify_all();
                    let (next, result) = cv.wait_timeout_while(g, TIMEOUT, |g| !g.release).unwrap();
                    g = next;
                    assert!(
                        !result.timed_out(),
                        "M3 compiler rendezvous release missing"
                    );
                }
                drop(g);
                return; // internal workers have no registered guest REPORT context
            }
            drop(g);
            crate::m3_witness::compiled_unit(code);
        });
        Some(Self {
            handle: jit.tier_up_handle(),
            gate,
            started: false,
            warm: Mutex::new(false),
        })
    }

    /// Start the internal worker during real dispatch, while native creation
    /// admission is open. Starting it in FROZEN would correctly get EBUSY.
    /// The preflight product is drained here and never enters the VM cache.
    pub fn warm(&self, backend: &dyn Backend) {
        let mut warm = self.warm.lock().unwrap();
        if !*warm {
            Self::submit(backend, COMPLETED);
            self.handle.wait_idle();
            let products = backend.tier_up_finished();
            assert_eq!(products.len(), 1);
            assert!(matches!(
                products[0].block,
                x86jit_core::CachedBlock::Compiled { .. }
            ));
            self.gate.0.lock().unwrap().completed = false;
            *warm = true;
        }
    }

    fn submit(backend: &dyn Backend, pc: u64) {
        // Authored IR: a direct self jump. No guest memory or Sony input is read.
        let ir = IrBlock {
            legacy_context: None,
            mode: x86jit_core::CpuMode::Long64,
            guest_start: pc,
            guest_len: 2,
            icount: 1,
            temp_count: 0,
            ops: vec![IrOp::Jump {
                target: Val::Imm(pc),
            }],
        };
        assert_eq!(
            backend.tier_up_async(TierUpRequest {
                pc,
                unit: TierUpUnit::Block(Arc::new(ir)),
                mxcsr_mode: 0,
                precise_split_stores: true,
                consistency: MemConsistency::FullTso,
                mmio: None,
                guest_base: 0,
                spans: vec![(pc, 2)],
                epoch: 0,
            }),
            TierUpSubmit::Queued,
            "M3 compiler product submission refused"
        );
    }

    pub fn shutdown(&mut self, backend: &mut dyn Backend) -> Result<ShutdownReport, ShutdownError> {
        if self.started {
            return backend.shutdown(); // consuming Vm::shutdown is followed by Vm::drop
        }
        self.started = true;
        if !*self.warm.lock().unwrap() {
            return backend.shutdown(); // no actual compiled dispatch: no phase credit
        }
        // Called after all vCPUs/producers/leases have gone, before native fork.
        // Completed products stay undrained; no dispatcher can consume them.
        self.handle.wait_idle();
        self.gate.0.lock().unwrap().armed = true;
        Self::submit(backend, COMPLETED);
        self.handle.wait_idle();
        assert!(self.gate.0.lock().unwrap().completed);
        Self::submit(backend, INFLIGHT);
        let (lock, cv) = &*self.gate;
        let g = lock.lock().unwrap();
        let (g, result) = cv.wait_timeout_while(g, TIMEOUT, |g| !g.entered).unwrap();
        assert!(
            !result.timed_out() && g.entered,
            "M3 compiler did not enter observer"
        );
        drop(g);
        // A pause does not stop the popped job. It prevents the queued job
        // from being consumed even if the in-flight observer returns early.
        let pause = self.handle.pause_compiler();
        Self::submit(backend, QUEUED);
        crate::lifecycle::witness::record(crate::lifecycle::witness::PRODUCTS, 0, 0, 7);
        lock.lock().unwrap().release = true;
        cv.notify_all();
        let report = backend.shutdown(); // cancels queue, joins, clears done
        drop(pause); // weak queue guard; no compiler/VM owner crosses fork
        if let Ok(r) = &report {
            assert_eq!(r.jobs_cancelled, 1);
            assert_eq!(r.workers_joined, 1);
            assert_eq!(r.outstanding_handles, 0);
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[test]
    fn worker_is_started_before_freeze_and_shutdown_never_respawns_it() {
        let frozen = Arc::new(AtomicBool::new(false));
        let spawned = Arc::new(AtomicUsize::new(0));
        let (seen_frozen, seen_spawned) = (frozen.clone(), spawned.clone());
        let mut backend = JitBackend::new();
        backend.set_worker_spawner(move |task| {
            assert!(!seen_frozen.load(Ordering::Acquire));
            seen_spawned.fetch_add(1, Ordering::Relaxed);
            crate::worker::spawn(task)
        });
        let mut driver =
            Driver::install(&mut backend, XI_START_M3_WITNESS | XI_START_M3_COMPILE_HOLD).unwrap();
        driver.warm(&backend);
        frozen.store(true, Ordering::Release);
        let report = driver.shutdown(&mut backend).unwrap();
        assert_eq!(
            (
                report.workers_joined,
                report.jobs_cancelled,
                report.outstanding_handles
            ),
            (1, 1, 0)
        );
        assert_eq!(driver.shutdown(&mut backend).unwrap(), report);
        assert_eq!(spawned.load(Ordering::Relaxed), 1);
    }
}
