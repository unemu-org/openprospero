// SPDX-License-Identifier: BSD-2-Clause
//! Stage-B host threads. libthr owns and reclaims each native stack/TLS area.
use crate::{
    lifecycle::{CpuSnapshot, Process},
    run,
    signals::Transport,
    sys,
};
use core::ffi::{c_int, c_void};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use x86jit_core::Vm;

pub static PROCESS: OnceLock<Process> = OnceLock::new();
/// Startup self-tests precede Process publication and use only the initial
/// private image. Every guest-thread approval thereafter is classified while
/// holding the same inventory lock as mapping begin/completion.
pub fn fetch_verdict(page: u64) -> x86jit_core::FetchVerdict {
    match PROCESS.get() {
        Some(process) => process.query_fetch(page, sys::fetch_verdict),
        None => sys::fetch_verdict(page),
    }
}

type Factory = fn(&XiStart) -> Result<crate::lifecycle::Generation, u64>;
use xi_abi::*;

// READ: FreeBSD sys/sys/_pthreadtypes.h:65: pthread_t is an opaque pointer.
type Pthread = *mut c_void;
extern "C" {
    fn pthread_create(
        thread: *mut Pthread,
        attr: *const c_void,
        entry: extern "C" fn(*mut c_void) -> *mut c_void,
        arg: *mut c_void,
    ) -> c_int;
    fn pthread_detach(thread: Pthread) -> c_int;
    fn pthread_join(thread: Pthread, result: *mut *mut c_void) -> c_int;
}

type Ready = Arc<(Mutex<Option<Result<u64, u64>>>, Condvar)>;
/// Creation stays in the inventory until the child publishes its slot or
/// abandons startup. Detaching the creator's pthread handle is independent.
struct Preparation(&'static Process);
impl Preparation {
    fn new(process: &'static Process) -> Result<Self, u64> {
        process.begin_prepare()?;
        Ok(Self(process))
    }

    fn publish(
        self,
        tid: u64,
        seed: CpuSnapshot,
        start: &XiStart,
        resources: Box<dyn crate::lifecycle::Resources>,
    ) -> Result<u64, u64> {
        let cpu = self.0.new_thread(seed, start)?;
        // Drop releases the reservation only after insertion (or failure).
        self.0.insert(tid, cpu, resources)
    }
}
impl Drop for Preparation {
    fn drop(&mut self) {
        self.0.end_prepare();
    }
}

struct Prepared {
    preparation: Preparation,
    process: &'static Process,
    factory: Factory,
    seed: CpuSnapshot,
    start: XiStart,
    ready: Ready,
}

pub struct ThreadForwarder {
    process: &'static Process,
    slot: u64,
    start: XiStart,
    pending: Option<Pthread>,
    factory: Factory,
}

impl ThreadForwarder {
    pub fn new(process: &'static Process, slot: u64, start: XiStart, factory: Factory) -> Self {
        Self {
            process,
            slot,
            start,
            pending: None,
            factory,
        }
    }
}

extern "C" fn host_thread(arg: *mut c_void) -> *mut c_void {
    let Prepared {
        preparation,
        process,
        factory,
        seed,
        mut start,
        ready,
    } = unsafe { *Box::from_raw(arg.cast::<Prepared>()) };
    let mut ctx = Box::new(run::new_context());
    let ctx_ptr = core::ptr::from_mut(ctx.as_mut());
    let mut tid = 0u64;
    let (error, _, failed) = unsafe { sys::syscall6(432, [&raw mut tid as u64, 0, 0, 0, 0, 0]) };
    // Publish host readiness before PREPARE can adopt us. The preparation
    // reservation still covers runtime slot publication below.
    let transport = Transport::new(ctx_ptr);
    {
        let (lock, wake) = &*ready;
        *lock.lock().unwrap() = Some(if failed {
            Err(error)
        } else {
            transport.as_ref().map(|_| tid).map_err(|e| *e)
        });
        wake.notify_one();
    }
    drop(ready);
    let Ok(transport) = transport else {
        return core::ptr::null_mut();
    };
    if failed || sys::thr_prepare(&mut start, transport.registration()).is_err() {
        return core::ptr::null_mut();
    }
    if !start.header_valid() {
        sys::report(XI_REPORT_INIT, u64::from(XI_INIT_START), 22, 0);
        sys::native_exit(70);
    }
    let slot = preparation
        .publish(tid, seed, &start, Box::new(transport.with_context(ctx)))
        .unwrap_or_else(|_| sys::native_exit(70));
    let mut forwarder = ThreadForwarder::new(process, slot, start, factory);
    let stop = unsafe {
        run::dispatch_owned(
            &mut process.access_serviced(slot, service_slot),
            ctx_ptr,
            start.xs_flags,
            &mut forwarder,
        )
    };
    process.remove_current(slot);
    if stop.kind != run::THREAD_EXIT {
        sys::report(XI_REPORT_EXIT, u64::from(stop.kind), stop.rip, stop.detail);
        sys::native_exit(70);
    }
    // Return normally through libthr's trampoline, dropping every Rust owner
    // first. Calling pthread_exit here would skip those destructors.
    core::ptr::null_mut()
}

impl run::Forwarder for ThreadForwarder {
    fn service_pending(&self) -> bool {
        self.start.xs_flags & XI_START_SERVICE_WORD == 0 || self.process.service_pending(self.slot)
    }
    fn checkpoint(&mut self, _ctx: *mut XiCtx) -> Result<(), u64> {
        crate::shared_child::service()?;
        sys::checkpoint()
    }
    fn has_fetch_policy(&self) -> bool {
        true
    }
    fn fetch_page_present(
        &mut self,
        page: u64,
        verdict: u32,
    ) -> Result<bool, run::PageErrorFailure> {
        sys::fetch_page_present(page, verdict)
    }
    fn shared_exec_ever(&self) -> bool {
        self.process.shared_exec_ever()
    }
    fn mapping_begin(&mut self, code: u64, args: [u64; 6]) -> Option<u64> {
        self.process.mapping_begin(code, args)
    }
    fn mapping_complete(
        &mut self,
        code: u64,
        args: [u64; 6],
        result: u64,
        failed: bool,
        call: Option<u64>,
    ) -> crate::coherence::Invalidation {
        self.process
            .mapping_complete(code, args, result, failed, call)
    }
    fn dynlib_record(&mut self, sequence: u64) -> Option<XiDynlibRecord> {
        sys::dynlib_record(sequence)
    }
    fn mapping_dynlib_complete(
        &mut self,
        code: u64,
        record: Option<&XiDynlibRecord>,
        sequence: u64,
        failed: bool,
        restarted: bool,
        call: Option<u64>,
    ) -> crate::coherence::Invalidation {
        self.process
            .mapping_dynlib_complete(code, record, sequence, failed, restarted, call)
    }
    fn mapping_release_complete(
        &mut self,
        range: Option<(u64, u64)>,
        checked: bool,
        failed: bool,
        call: Option<u64>,
    ) -> crate::coherence::Invalidation {
        self.process
            .mapping_release_complete(range, checked, failed, call)
    }
    fn invalidate_code(&mut self, vm: &Vm) {
        self.process.invalidate(vm);
    }
    fn invalidate_code_range(&mut self, vm: &Vm, start: u64, end: u64, only_if_tracked: bool) {
        self.process.invalidate_range(vm, start, end, only_if_tracked);
    }
    fn take_signal_hint(&mut self) -> bool {
        self.process.take_pending(self.slot)
    }
    fn sig_deliver(&mut self, expected: u64, _ctx: *mut XiCtx) -> Result<(), u64> {
        sys::sig_deliver(expected)
    }
    fn c1_reports(&mut self, vm: &Vm, vcpu: &x86jit_core::Vcpu, phase: u64, calls: u64) {
        for (kind, a, b, c) in self.process.reports(vm, vcpu, phase, calls) {
            sys::report(kind, a, b, c);
        }
    }

    fn prepare_thread(&mut self, seed: CpuSnapshot) -> Result<u64, u64> {
        let preparation = Preparation::new(self.process)?;
        let ready = Arc::new((Mutex::new(None), Condvar::new()));
        let packet = Box::into_raw(Box::new(Prepared {
            preparation,
            process: self.process,
            factory: self.factory,
            seed,
            start: self.start,
            ready: Arc::clone(&ready),
        }));
        let mut thread = core::ptr::null_mut();
        let error =
            unsafe { pthread_create(&mut thread, core::ptr::null(), host_thread, packet.cast()) };
        if error != 0 {
            unsafe { drop(Box::from_raw(packet)) };
            return Err(error as u64);
        }
        self.pending = Some(thread);
        let (lock, wake) = &*ready;
        let mut tid = lock.lock().unwrap();
        while tid.is_none() {
            tid = wake.wait(tid).unwrap();
        }
        let result = tid.unwrap();
        drop(tid);
        if result.is_err() {
            // The child failed before THR_PREPARE: no kernel waiter exists.
            // Join it before reporting failure; Err never leaves a prepared H.
            run::Forwarder::finish_thread(self, true);
        }
        result
    }

    fn finish_thread(&mut self, failed: bool) {
        if let Some(thread) = self.pending.take() {
            let error = unsafe {
                if failed {
                    pthread_join(thread, core::ptr::null_mut())
                } else {
                    pthread_detach(thread)
                }
            };
            if error != 0 {
                sys::report(XI_REPORT_INIT, u64::from(XI_INIT_START), error as u64, 0);
                sys::native_exit(70);
            }
        }
    }

    fn lifecycle_service(&mut self, _ctx: *mut XiCtx) -> Result<(), u64> {
        service_slot(self.process, self.slot)
    }

    fn terminal_exec(&mut self, args: [u64; 6], ctx: *mut XiCtx) -> Result<bool, u64> {
        let _cancellation = sys::libthr_lifecycle::CancellationDisabled::new()?;
        crate::lifecycle::transaction::terminal_exec(
            self.process,
            args,
            sys::lifecycle_control,
            || service_slot(self.process, self.slot),
            || {
                run::Forwarder::forward(
                    &mut sys::KernelForwarder,
                    (u64::from(XI_TAG_GUEST) << XI_TAG_SHIFT) | 59,
                    args,
                    ctx,
                )
            },
        )
        .map(|result| result.is_some_and(|r| r.2))
    }

    fn shared_fork(&mut self, flags: u64, seed: CpuSnapshot, ctx: *mut XiCtx) -> Result<(), u64> {
        unsafe { crate::shared_child::create(self.process, self.start, flags, seed, ctx) }
    }

    fn copying_fork(&mut self, code: u64, args: [u64; 6], _ctx: *mut XiCtx) -> Result<(), u64> {
        let _shared_exclusion = match crate::shared_child::copying_guard() {
            Ok(guard) => guard,
            Err(error) => {
                unsafe {
                    crate::shared_child::complete(_ctx, error, true);
                }
                return Ok(());
            }
        };
        use crate::lifecycle::{
            adapter::Pinned4995c39,
            transaction::{self, Failure},
        };
        let _cancellation = sys::libthr_lifecycle::CancellationDisabled::new()?;
        sys::libthr_lifecycle::observe(self.start.xs_flags)?;
        let mut host = NativeHost {
            start: self.start,
            factory: self.factory,
            caller: self.slot,
        };
        match transaction::copying_fork(
            self.process,
            self.slot,
            code,
            args,
            &mut Pinned4995c39,
            &mut host,
        ) {
            Ok(()) => Ok(()),
            Err(error @ (Failure::Shutdown | Failure::ParentRebuild | Failure::ChildRebuild)) => {
                let reason = if matches!(error, Failure::Shutdown) {
                    XI_LIFECYCLE_SHUTDOWN
                } else if matches!(error, Failure::ChildRebuild) {
                    XI_LIFECYCLE_CHILD_REBUILD
                } else {
                    XI_LIFECYCLE_PARENT_REBUILD
                };
                sys::report(
                    XI_REPORT_EXIT,
                    u64::from(XI_EXIT_EXCEPTION),
                    0,
                    u64::from(reason),
                );
                sys::native_exit(70)
            }
            Err(_) => Err(crate::lifecycle::XI_LIFECYCLE_PROTOCOL),
        }
    }

    fn forward(&mut self, number: u64, args: [u64; 6], _ctx: *mut XiCtx) -> (u64, u64, bool) {
        unsafe { crate::shared_child::forward(number, args, _ctx) }
    }
    fn raise_trap(
        &mut self,
        form: u32,
        detail: u32,
        addr: u64,
        _ctx: *mut XiCtx,
    ) -> Result<(), u64> {
        sys::raise_trap(form, detail, addr)
    }
    fn native_exit(&mut self, status: u64) -> ! {
        sys::native_exit(status)
    }
    fn report(&mut self, kind: u32, a: u64, b: u64, c: u64) {
        sys::report(kind, a, b, c);
    }
}

#[cfg(test)]
mod tests;

// All functions below run after the engine scope has ended. Native K/N state
// is authoritative; runtime IDs only correlate the process allocation inventory.
fn query_member(d: &XiLifecycle, tid: u64, generation: u64) -> Result<XiLifecycle, u64> {
    let mut q = crate::lifecycle::transaction::selected(d);
    q.xl_phase = 0;
    q.xl_participant_tid = tid;
    q.xl_participant_generation = generation;
    sys::lifecycle_control(XI_CTL_LIFECYCLE_QUIESCE, &mut q)?;
    Ok(q)
}
fn acknowledge(d: &XiLifecycle, member: &crate::lifecycle::Member, state: u32) -> Result<(), u64> {
    if !member.independent || member.generation == 0 {
        return Err(16);
    }
    let mut ack = crate::lifecycle::transaction::selected(d);
    ack.xl_command = XI_LIFECYCLE_QUIESCE_ACK;
    ack.xl_participant_tid = member.tid;
    ack.xl_participant_generation = member.generation;
    ack.xl_participant_state = state;
    ack.xl_continuation_id = member.id;
    ack.xl_flags =
        XI_LIFECYCLE_F_SAVED | XI_LIFECYCLE_F_ENGINE_INDEPENDENT | XI_LIFECYCLE_F_TOKENS_DRAINED;
    match sys::lifecycle_control(XI_CTL_LIFECYCLE_QUIESCE, &mut ack) {
        Err(16 | 37) => Ok(()), // token/build drain retry or durable accepted ACK
        // The real call can return between inventory observation and K's
        // original-entry check. Its owner will ACK the completion mailbox.
        Err(92)
            if state == XI_LIFECYCLE_PARTICIPANT_ACTIVE_CALL
                && member.tid != d.xl_coordinator_tid =>
        {
            Ok(())
        }
        result => result,
    }
}
fn wait_phase(d: &XiLifecycle) -> Result<(), u64> {
    let mut wait = crate::lifecycle::transaction::selected(d);
    wait.xl_command = XI_LIFECYCLE_QUIESCE_WAIT;
    match sys::lifecycle_control(XI_CTL_LIFECYCLE_QUIESCE, &mut wait) {
        Err(4) => Ok(()),
        result => result,
    }
}

fn rebound_member(d: &XiLifecycle, member: &crate::lifecycle::Member) -> Result<(), u64> {
    let mut q = crate::lifecycle::transaction::selected(d);
    q.xl_command = XI_LIFECYCLE_QUIESCE_REBOUND;
    q.xl_participant_tid = member.tid;
    q.xl_participant_generation = member.generation;
    q.xl_participant_state = XI_LIFECYCLE_PARTICIPANT_REBOUND;
    q.xl_continuation_id = member.id;
    q.xl_flags = XI_LIFECYCLE_F_REBUILT | XI_LIFECYCLE_F_ENGINE_INDEPENDENT;
    match sys::lifecycle_control(XI_CTL_LIFECYCLE_QUIESCE, &mut q) {
        Err(37) => Ok(()),
        result => result,
    }
}

pub fn service_slot(process: &Process, slot: u64) -> Result<(), u64> {
    use crate::lifecycle::transaction::blank;
    loop {
        let mut d = blank();
        sys::lifecycle_control(XI_CTL_LIFECYCLE_QUIESCE, &mut d)?;
        let member = process
            .members()
            .into_iter()
            .find(|m| m.id == slot)
            .ok_or(3u64)?;
        if d.xl_participant_tid == member.tid && d.xl_participant_generation != 0 {
            process.bind_identity(slot, member.tid, d.xl_participant_generation)?;
        }
        if d.xl_kind == XI_LIFECYCLE_KIND_EXEC {
            return Ok(()); // terminal native ownership, no copying peer barrier
        }
        if matches!(
            d.xl_phase,
            XI_LIFECYCLE_PHASE_IDLE | XI_LIFECYCLE_PHASE_RELEASED
        ) {
            return Ok(());
        }
        if d.xl_phase == XI_LIFECYCLE_PHASE_QUIESCING {
            let member = process
                .members()
                .into_iter()
                .find(|m| m.id == slot)
                .ok_or(3u64)?;
            let q = query_member(&d, member.tid, member.generation)?;
            if q.xl_continuation_id == 0 {
                let state = if q.xl_participant_state == XI_LIFECYCLE_PARTICIPANT_HELD {
                    XI_LIFECYCLE_PARTICIPANT_HELD
                } else {
                    XI_LIFECYCLE_PARTICIPANT_SAVED
                };
                acknowledge(&d, &member, state)?;
            }
        } else if matches!(
            d.xl_phase,
            XI_LIFECYCLE_PHASE_REBUILDING | XI_LIFECYCLE_PHASE_ABORTING
        ) && !process.is_disposed()
        {
            let member = process
                .members()
                .into_iter()
                .find(|m| m.id == slot)
                .ok_or(3u64)?;
            if member.independent {
                rebound_member(&d, &member)?;
            }
        }
        wait_phase(&d)?; // host-only wait; never 633 or a guest-handler drain
    }
}

struct NativeHost {
    start: XiStart,
    factory: Factory,
    caller: u64,
}
impl crate::lifecycle::transaction::Host for NativeHost {
    fn control(&mut self, op: u32, d: &mut XiLifecycle) -> Result<(), u64> {
        sys::lifecycle_control(op, d)
    }
    fn service(&mut self, process: &Process) -> Result<(), u64> {
        service_slot(process, self.caller)
    }
    fn quiesce(&mut self, process: &Process, d: &mut XiLifecycle) -> Result<(), u64> {
        use crate::lifecycle::{transaction::blank, DispatcherPhase};
        loop {
            let mut current = blank();
            sys::lifecycle_control(XI_CTL_LIFECYCLE_QUIESCE, &mut current)?;
            *d = current;
            if d.xl_phase == XI_LIFECYCLE_PHASE_FROZEN && process.leases() == 0 {
                return Ok(());
            }
            if d.xl_phase != XI_LIFECYCLE_PHASE_QUIESCING {
                return Err(92);
            }
            for member in process.members() {
                if !member.independent {
                    continue;
                }
                let q = query_member(d, member.tid, member.generation)?;
                if q.xl_participant_state != XI_LIFECYCLE_PARTICIPANT_RUNNING {
                    continue;
                }
                if member.id == self.caller {
                    acknowledge(d, &member, XI_LIFECYCLE_PARTICIPANT_SAVED)?;
                } else if matches!(member.phase, DispatcherPhase::ActiveCall { .. }) {
                    // K verifies the matching ORIGINAL active entry. Never
                    // manufacture a foreign SAVED/HELD record from XI/634.
                    acknowledge(d, &member, XI_LIFECYCLE_PARTICIPANT_ACTIVE_CALL)?;
                }
            }
            let mut q = blank();
            sys::lifecycle_control(XI_CTL_LIFECYCLE_QUIESCE, &mut q)?;
            *d = q;
            if d.xl_phase == XI_LIFECYCLE_PHASE_FROZEN && process.leases() == 0 {
                return Ok(());
            }
            wait_phase(d)?;
        }
    }
    fn libthr_fork_once(&mut self) -> crate::lifecycle::transaction::Side {
        sys::libthr_lifecycle::fork_once()
    }
    fn renewed_activity(&mut self, side: crate::lifecycle::transaction::Side) -> Result<(), u64> {
        sys::libthr_lifecycle::renewed_activity(side)
    }
    fn new_generation(
        &mut self,
        _: crate::lifecycle::transaction::Side,
    ) -> Result<crate::lifecycle::Generation, u64> {
        (self.factory)(&self.start)
    }
    fn child_resources(
        &mut self,
        process: &Process,
        caller: u64,
        d: &mut XiLifecycle,
    ) -> Result<(), u64> {
        let mut tid = 0u64;
        let (error, _, failed) =
            unsafe { sys::syscall6(432, [&raw mut tid as u64, 0, 0, 0, 0, 0]) };
        if failed {
            return Err(error);
        }
        if d.xl_phase != XI_LIFECYCLE_PHASE_CHILD_BOOTSTRAP
            || d.xl_coordinator_tid != tid
            || d.xl_coordinator_generation == 0
        {
            return Err(92);
        }
        // libthr has repaired the copying child; no translated dispatcher has
        // resumed. The inherited reporting cadence/identity belongs to parent.
        crate::memory_report::PROCESS.reset(crate::memory_report::monotonic_ns, std::process::id);
        let mut ctx = Box::new(run::new_context());
        let ptr = core::ptr::from_mut(ctx.as_mut());
        let transport = Transport::new_child(ptr)?.with_context(ctx);
        process.child_survivor(caller, tid, Box::new(transport));
        // FINISH uses the bootstrap capability in d. The inventory stays
        // unbound until normal discovery sees FINISH's fresh registration;
        // never retain the spent bootstrap generation as a live identity.
        Ok(())
    }
    fn rebound(
        &mut self,
        process: &Process,
        side: crate::lifecycle::transaction::Side,
        d: &mut XiLifecycle,
    ) -> Result<(), u64> {
        use crate::lifecycle::transaction::Side;
        if side == Side::Child {
            d.xl_registration_ptr = process.registration_ptr(self.caller);
            d.xl_participant_tid = d.xl_coordinator_tid;
            d.xl_participant_generation = d.xl_coordinator_generation;
            return Ok(());
        }
        loop {
            let mut ready = true;
            for member in process.members() {
                let current = query_member(d, member.tid, member.generation)?;
                if matches!(
                    current.xl_participant_state,
                    XI_LIFECYCLE_PARTICIPANT_DETACHED | XI_LIFECYCLE_PARTICIPANT_REBOUND
                ) {
                    continue;
                }
                if member.id == self.caller
                    || current.xl_participant_state == XI_LIFECYCLE_PARTICIPANT_ACTIVE_CALL
                {
                    match rebound_member(d, &member) {
                        // Completion may have ended the kernel active entry
                        // since QUERY. Let that peer REBOUND its own mailbox.
                        Err(92) if member.id != self.caller => ready = false,
                        result => result?,
                    }
                } else {
                    ready = false; // saved/held peers must REBOUND themselves
                }
            }
            if ready {
                return Ok(());
            }
            wait_phase(d)?;
        }
    }
}
