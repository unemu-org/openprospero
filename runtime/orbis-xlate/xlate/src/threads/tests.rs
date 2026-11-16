// SPDX-License-Identifier: BSD-2-Clause
//! Host ownership tests; THR_PREPARE's return is modeled by a rendezvous.
use super::*;
use crate::{
    fetch::FetchPages,
    lifecycle::{adapter::Pinned4995c39, adapter::Unavailable, Generation, Resources},
    run::Forwarder,
};
use std::{sync::mpsc, time::Duration};
use x86jit_core::{CpuState, FetchVerdict, InterpreterBackend, Vcpu, VmConfig};

const TIMEOUT: Duration = Duration::from_secs(5);

fn process() -> Process {
    let mut vm = Vm::with_backend(VmConfig::flat(0x8000), Box::new(InterpreterBackend));
    let fetch = FetchPages::install(&mut vm, |_| FetchVerdict::Allow);
    Process::new(Generation {
        vm: Arc::new(vm),
        fetch,
        metrics: None,
    })
}

fn unused_factory(_: &XiStart) -> Result<Generation, u64> {
    unreachable!("startup ownership test must not rebuild")
}

fn prepared(process: &'static Process) -> Box<Prepared> {
    Box::new(Prepared {
        preparation: Preparation::new(process).unwrap(),
        process,
        factory: unused_factory,
        seed: CpuSnapshot::save(&CpuState::default()),
        start: XiStart::default(),
        ready: Arc::new((Mutex::new(None), Condvar::new())),
    })
}

#[derive(Default)]
struct MemoryResources(XiRegistration);
impl Resources for MemoryResources {
    fn context(&self) -> u64 {
        0
    }
    fn bind(&mut self, _: &Vcpu) {}
    fn clear_handles(&mut self) {}
    fn take_pending(&self) -> bool {
        false
    }
    fn service_pending(&self) -> bool {
        false
    }
    fn registration(&self) -> &XiRegistration {
        &self.0
    }
    fn attach_current(&self) {}
    fn detach_current(&self) {}
    fn tokens_drained(&self) -> bool {
        true
    }
}

type ChildBody = Box<dyn FnOnce() + Send>;
extern "C" fn test_child(arg: *mut c_void) -> *mut c_void {
    let body = unsafe { *Box::from_raw(arg.cast::<ChildBody>()) };
    body();
    core::ptr::null_mut()
}

fn spawn(body: ChildBody) -> Pthread {
    let packet = Box::into_raw(Box::new(body));
    let mut thread = core::ptr::null_mut();
    let error =
        unsafe { pthread_create(&mut thread, core::ptr::null(), test_child, packet.cast()) };
    if error != 0 {
        unsafe { drop(Box::from_raw(packet)) };
    }
    assert_eq!(error, 0);
    thread
}

#[test]
fn creator_detach_keeps_preparation_until_child_slot_is_published() {
    static PROCESS: OnceLock<Process> = OnceLock::new();
    let process = PROCESS.get_or_init(process);
    let packet = prepared(process);
    let (left_prepare_tx, left_prepare_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let (published_tx, published_rx) = mpsc::channel();
    let thread = spawn(Box::new(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let Prepared {
                preparation,
                seed,
                start,
                ..
            } = *packet;
            // THR_PREPARE has returned, but new_thread has not run yet.
            left_prepare_tx.send(()).unwrap();
            resume_rx.recv_timeout(TIMEOUT).unwrap();
            preparation.publish(123, seed, &start, Box::<MemoryResources>::default())
        }));
        let _ = published_tx.send(result);
    }));
    let mut creator = ThreadForwarder::new(process, 0, XiStart::default(), unused_factory);
    creator.pending = Some(thread);
    left_prepare_rx.recv_timeout(TIMEOUT).unwrap();
    creator.finish_thread(false); // actual pthread_detach, before slot publication
    assert!(creator.pending.is_none());

    // Another thread admits fork and closes runtime admission in this gap.
    process.close();
    assert_eq!(process.begin_prepare(), Err(16));
    assert!(process.members().is_empty());
    let disposal = process.dispose(&mut Pinned4995c39);
    let disposed = process.is_disposed();
    resume_tx.send(()).unwrap();
    let published = published_rx.recv_timeout(TIMEOUT).unwrap();
    assert!(matches!(disposal, Err(Unavailable::OwnersRemain)));
    assert!(!disposed);
    let slot = published.unwrap().unwrap();
    let members = process.members();
    assert_eq!(members.len(), 1);
    assert_eq!((members[0].id, members[0].tid), (slot, 123));
    assert!(members[0].independent);
    // Publication released the reservation exactly once; disposal now succeeds
    // and includes the new slot even though admission stayed closed throughout.
    process.dispose(&mut Pinned4995c39).unwrap();
}

#[test]
fn failed_creation_and_aborted_startup_release_preparation() {
    static FAILED: OnceLock<Process> = OnceLock::new();
    let failed = FAILED.get_or_init(process);
    // pthread_create failure returns packet ownership to the creator.
    drop(prepared(failed));
    failed.close();
    failed.dispose(&mut Pinned4995c39).unwrap();

    static ABORTED: OnceLock<Process> = OnceLock::new();
    let aborted = ABORTED.get_or_init(process);
    let packet = prepared(aborted);
    let thread = spawn(Box::new(move || {
        // The child returns without publishing, as on transport/PREPARE error.
        drop(packet);
    }));
    let mut creator = ThreadForwarder::new(aborted, 0, XiStart::default(), unused_factory);
    creator.pending = Some(thread);
    creator.finish_thread(true); // joins; must not release a second reservation
    aborted.close();
    assert!(aborted.members().is_empty());
    aborted.dispose(&mut Pinned4995c39).unwrap();
}

#[test]
fn unbound_registration_forces_service_even_after_idle_kernel_return() {
    static PROCESS: OnceLock<Process> = OnceLock::new();
    let process = PROCESS.get_or_init(process);
    let start = XiStart {
        xs_flags: XI_START_SERVICE_WORD,
        ..XiStart::default()
    };
    let preparation = Preparation::new(process).unwrap();
    let slot = preparation
        .publish(
            123,
            CpuSnapshot::save(&CpuState::default()),
            &start,
            Box::<MemoryResources>::default(),
        )
        .unwrap();
    let forwarder = ThreadForwarder::new(process, slot, start, unused_factory);
    assert!(forwarder.service_pending());
    process.bind_identity(slot, 123, 77).unwrap();
    assert!(!forwarder.service_pending());
    // A runtime paired with an older kernel keeps the always-service policy.
    let legacy = ThreadForwarder::new(process, slot, XiStart::default(), unused_factory);
    assert!(legacy.service_pending());
}
