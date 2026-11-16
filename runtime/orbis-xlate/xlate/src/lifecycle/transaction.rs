// SPDX-License-Identifier: BSD-2-Clause
//! One-use copying transaction. Kernel controls identities/results, runtime
//! controls engine ownership. Host hooks must use initialized libthr fork().
use super::{
    adapter::{RuntimeAdapter, Unavailable},
    Generation, Process,
};
use xi_abi::*;

pub fn blank() -> XiLifecycle {
    XiLifecycle {
        xl_size: XI_LIFECYCLE_SIZE,
        xl_version: XI_VERSION,
        ..XiLifecycle::default()
    }
}
pub fn selected(d: &XiLifecycle) -> XiLifecycle {
    XiLifecycle {
        xl_kind: d.xl_kind,
        xl_image_epoch: d.xl_image_epoch,
        xl_lifecycle_epoch: d.xl_lifecycle_epoch,
        xl_coordinator_tid: d.xl_coordinator_tid,
        xl_coordinator_generation: d.xl_coordinator_generation,
        xl_phase: d.xl_phase,
        ..blank()
    }
}
pub fn begin(image: u64, code: u64, args: [u64; 6]) -> XiLifecycle {
    XiLifecycle {
        xl_kind: match code {
            2 => XI_LIFECYCLE_KIND_FORK,
            59 => XI_LIFECYCLE_KIND_EXEC,
            _ => XI_LIFECYCLE_KIND_RFORK,
        },
        xl_image_epoch: image,
        xl_guest_number: code,
        xl_guest_args: args,
        ..blank()
    }
}

/// Terminal exec retains the entire generation. BEGIN can publish a signal
/// retry; otherwise ARM authorizes just one tagged59. A returning consumed
/// exec is completed/released by E, with no old-runtime FINISH.
pub fn terminal_exec(
    process: &Process,
    args: [u64; 6],
    mut control: impl FnMut(u32, &mut XiLifecycle) -> Result<(), u64>,
    mut service: impl FnMut() -> Result<(), u64>,
    invoke: impl FnOnce() -> (u64, u64, bool),
) -> Result<Option<(u64, u64, bool)>, u64> {
    let d = loop {
        let mut d = blank();
        control(XI_CTL_LIFECYCLE_QUIESCE, &mut d)?;
        d = begin(d.xl_image_epoch, 59, args);
        match control(XI_CTL_LIFECYCLE_BEGIN, &mut d) {
            Ok(()) => break d,
            // No admission or completion committed. Let the peer lifecycle,
            // PREPARE or trap-raising interval finish, then retry this same
            // saved syscall exit with fresh selectors. Never replay guest code.
            Err(16) => {
                service()?;
                std::thread::yield_now();
            }
            Err(error) => return Err(error),
        }
    };
    if d.xl_outcome == XI_LIFECYCLE_OUTCOME_SIGNAL_RETRY {
        return Ok(None);
    }
    process.close(); // retain every engine owner; never wait for peer leases
    let mut arm = selected(&d);
    arm.xl_flags = XI_LIFECYCLE_F_EXEC_TERMINAL;
    if let Err(error) = control(XI_CTL_LIFECYCLE_ARM, &mut arm) {
        let reason = if error == 4 {
            XI_LIFECYCLE_ABORT_REASON_INTERRUPTED
        } else {
            XI_LIFECYCLE_ABORT_REASON_RESOURCE
        };
        let mut request = abort(&d, reason);
        let _ = control(XI_CTL_LIFECYCLE_ABORT, &mut request);
        let mut current = blank();
        control(XI_CTL_LIFECYCLE_QUIESCE, &mut current)?;
        if current.xl_phase != XI_LIFECYCLE_PHASE_ABORTING {
            return Err(error);
        }
        control(XI_CTL_LIFECYCLE_FINISH, &mut finish(&current, true))?;
        process.reopen();
        return Ok(None); // kernel rollback completion in the retained engine
    }
    let result = invoke(); // replacement never returns to touch this inventory
    process.reopen(); // E has completed failure and native peers are runnable
    Ok(Some(result))
}
pub fn abort(d: &XiLifecycle, reason: u32) -> XiLifecycle {
    XiLifecycle {
        xl_status: reason,
        ..selected(d)
    }
}
pub fn finish(d: &XiLifecycle, rollback: bool) -> XiLifecycle {
    XiLifecycle {
        xl_command: if rollback {
            XI_LIFECYCLE_FINISH_ROLLBACK
        } else {
            XI_LIFECYCLE_FINISH_COMMIT
        },
        xl_flags: XI_LIFECYCLE_F_REBUILT | XI_LIFECYCLE_F_TOKENS_DRAINED,
        ..selected(d)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Parent,
    Child,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Unavailable(Unavailable),
    Control(u64),
    Shutdown,
    ParentRebuild,
    ChildRebuild,
}

pub trait Host {
    fn control(&mut self, op: u32, d: &mut XiLifecycle) -> Result<(), u64>;
    /// Service a competing lifecycle with no engine owner before retrying an
    /// uncommitted BEGIN. Must preserve the saved syscall publication.
    fn service(&mut self, process: &Process) -> Result<(), u64>;
    /// Resolve PREPAREs, match kernel members/generations, ACK saved/active/held
    /// slots, drain token construction/CTL5, wait for FROZEN. No engine owners.
    fn quiesce(&mut self, process: &Process, d: &mut XiLifecycle) -> Result<(), u64>;
    /// One real linked libthr fork, with cancellation disabled through FINISH.
    /// Native failure still follows the parent's REBUILDING/FINISH path.
    fn libthr_fork_once(&mut self) -> Side;
    fn renewed_activity(&mut self, _side: Side) -> Result<(), u64> {
        Ok(())
    }
    fn new_generation(&mut self, side: Side) -> Result<Generation, u64>;
    /// Obtain actual child TID, fresh transport/ctx and inventory cleanup. Never
    /// join an inherited pthread. QUERY must already have discovered child IDs.
    fn child_resources(
        &mut self,
        process: &Process,
        caller: u64,
        d: &mut XiLifecycle,
    ) -> Result<(), u64>;
    /// Rebind/REBOUND every live parent member; child FINISH gets its fresh
    /// registration pointer and member identity. Preserve parent632 ownership.
    fn rebound(&mut self, process: &Process, side: Side, d: &mut XiLifecycle) -> Result<(), u64>;
}

/// Call only at the actual guest SYSCALL exit, after its full save and lease
/// release. The native wrapper/result is NEVER imported as guest registers.
pub fn copying_fork(
    process: &Process,
    caller: u64,
    code: u64,
    args: [u64; 6],
    adapter: &mut impl RuntimeAdapter,
    host: &mut impl Host,
) -> Result<(), Failure> {
    adapter.available().map_err(Failure::Unavailable)?;
    let mut d = loop {
        let mut d = blank();
        host.control(XI_CTL_LIFECYCLE_QUIESCE, &mut d)
            .map_err(Failure::Control)?;
        d = begin(d.xl_image_epoch, code, args);
        match host.control(XI_CTL_LIFECYCLE_BEGIN, &mut d) {
            Ok(()) => break d,
            Err(16) => {
                host.service(process).map_err(Failure::Control)?;
                std::thread::yield_now();
            }
            Err(error) => return Err(Failure::Control(error)),
        }
    };
    if matches!(
        d.xl_outcome,
        XI_LIFECYCLE_OUTCOME_SIGNAL_RETRY | XI_LIFECYCLE_OUTCOME_GUEST_FAILED
    ) {
        return Ok(()); // BEGIN owns this explicit completion; no ticket/engine reset
    }
    process.close();
    let mut disposed = false;
    let prepare: Result<(), u64> = (|| {
        host.quiesce(process, &mut d)?;
        let disposal = process.dispose(adapter);
        disposed = process.is_disposed();
        disposal.map_err(|error| match error {
            Unavailable::Shutdown(_) | Unavailable::InvalidShutdownReport => {
                super::XI_LIFECYCLE_SHUTDOWN
            }
            _ => 12u64,
        })?;
        let mut arm = selected(&d);
        arm.xl_flags = XI_LIFECYCLE_F_SAVED
            | XI_LIFECYCLE_F_ENGINE_INDEPENDENT
            | XI_LIFECYCLE_F_TOKENS_DRAINED
            | XI_LIFECYCLE_F_ENGINE_DISPOSED;
        host.control(XI_CTL_LIFECYCLE_ARM, &mut arm)?;
        d = arm;
        Ok(())
    })();
    if let Err(error) = prepare {
        if error == super::XI_LIFECYCLE_SHUTDOWN {
            // Consuming shutdown found a panic/live owner. Never ARM, copy or
            // resume an engine whose resource disposal could not be certified.
            return Err(Failure::Shutdown);
        }
        // ABORT revokes native authority, even if its copyout reports failure.
        let reason = if error == 4 {
            XI_LIFECYCLE_ABORT_REASON_INTERRUPTED
        } else {
            XI_LIFECYCLE_ABORT_REASON_RESOURCE
        };
        let mut request = abort(&d, reason);
        let _ = host.control(XI_CTL_LIFECYCLE_ABORT, &mut request);
        d = blank();
        host.control(XI_CTL_LIFECYCLE_QUIESCE, &mut d)
            .map_err(|_| Failure::ParentRebuild)?;
        if d.xl_phase != XI_LIFECYCLE_PHASE_ABORTING {
            return Err(Failure::ParentRebuild);
        }
        if disposed {
            let generation = host
                .new_generation(Side::Parent)
                .map_err(|_| Failure::ParentRebuild)?;
            process
                .rebuild(generation, adapter)
                .map_err(|_| Failure::ParentRebuild)?;
        }
        host.rebound(process, Side::Parent, &mut d)
            .map_err(|_| Failure::ParentRebuild)?;
        let mut rollback = finish(&d, true);
        host.control(XI_CTL_LIFECYCLE_FINISH, &mut rollback)
            .map_err(|_| Failure::ParentRebuild)?;
        process.reopen();
        return Ok(()); // only kernel rollback completion contains a guest errno
    }
    process.freeze_copy_window();
    let side = host.libthr_fork_once(); // no inventory lock or engine objects on stack
    process.thaw_copy_window();
    let fatal = if side == Side::Child {
        Failure::ChildRebuild
    } else {
        Failure::ParentRebuild
    };
    // Zero-selector discovery is mandatory in the bootstrap child. It is also
    // safe in parent and avoids trusting an ambiguous native host return.
    d = blank();
    if host.control(XI_CTL_LIFECYCLE_QUIESCE, &mut d).is_err() {
        return Err(fatal);
    }
    if side == Side::Child && host.child_resources(process, caller, &mut d).is_err() {
        return Err(fatal);
    }
    let generation = host.new_generation(side).map_err(|_| {
        if side == Side::Child {
            Failure::ChildRebuild
        } else {
            Failure::ParentRebuild
        }
    })?;
    super::witness::record(super::witness::ROLE, 0, 0, u64::from(side == Side::Child));
    if process.rebuild(generation, adapter).is_err() || host.rebound(process, side, &mut d).is_err()
    {
        return Err(fatal);
    }
    let mut commit = finish(&d, false);
    if side == Side::Child {
        commit.xl_registration_ptr = d.xl_registration_ptr;
        commit.xl_participant_tid = d.xl_participant_tid;
        commit.xl_participant_generation = d.xl_participant_generation;
    }
    if host.control(XI_CTL_LIFECYCLE_FINISH, &mut commit).is_err() {
        return Err(fatal);
    }
    host.renewed_activity(side).map_err(|_| fatal)?;
    process.reopen();
    Ok(())
}
