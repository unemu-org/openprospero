# S35: libkernel coredump wait and healthy-process callback (op-1y2.22)

2026-12-08. Target code on `fix/s35-coredump-wait`. No retail kernel was read
or analysed. No Sony binary, bytes or disassembly are included here.

## Evidence and scope

The diagnosis was read in full from the owner's private
`s35/LN-LN5-2026-12-08.md`: Little Nightmares CUSA05952 enters its UE4 crash
callback in a healthy process, contending with startup on the
`FThreadHeartBeat` static guard. Its coredump thread has frames corresponding
to libkernel offsets `0x1281d` and `0x1296c`.

ABI references are the local orbdata tree's
`measured/ps4/libkernel/kernel.json` (`kernel.calls.found`,
`kernel.stub_calls.functions`, `kernel.stub_calls.not_read`,
`kernel.stubs.found`) and `external/ps4libdoc/known-names.json`:

- `8zLSfEfW5AU`: `sceCoredumpRegisterCoredumpHandler`, function `0x12640`.
- `fFkhOgztiCA`: `sceCoredumpUnregisterCoredumpHandler`, function `0x129e0`.
- `LYbbZxXNAns`: `mdbg_service`, syscall stub `0x1dd0`, number 601.
- The measured register path calls `scePthreadCreate` at `0x12741`, and the
  thread starts at `0x127d0`. The unregister path reaches 601 at `0x129fb`
  and `0x12a09`. Orbdata explicitly marks register and `0x12840` as not read
  by its stub-call analysis because of backward branches; it does not
  establish their complete control flow or operation numbers.

The missing details below were established by direct READ of the original
**userspace** `/system/common/lib/libkernel.sprx` from PS4 firmware 11.00,
offsets `0x12640..0x12a31`, plus its syscall stub. Image SHA-256:
`b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f`,
matching orbdata's `measured/ps4/libkernel/core.json` image identity. No title
code or other Sony module was analysed for this change. These are userspace
requirements; retail kernel behavior has **not** been measured.

## Userspace sequence (READ)

Registration accepts a callback, stack size and callback argument, saves the
callback and argument, calls `(11, NULL, NULL)` at `0x126db`, creates the
`SceCoredumpHandler` thread, then calls `(12, NULL, NULL)` at `0x127b9`.
That last call retries on errno 4 (`EINTR`); success or any other error ends
the retry. Neither op 11's return nor a final non-EINTR op 12 error is used
to fail successful thread creation.

The SDK-version selection at `0x12712..0x1273b` chooses thread entry
`0x127d0` for SDK >= `0x02000000` when the version lookup succeeds; otherwise
it chooses `0x12840` directly with a zero thread argument. The newer entry:

1. Calls **`(20, NULL, NULL)` at `0x127f0` and ignores the result**. This is
   not the crash wait inferred by the original diagnosis.
2. Installs a userspace signal action, changes thread cancellation state,
   and calls the common body `0x12840` with argument 1 at `0x12818`.
3. If the common body returns, exits the thread via its userspace wrapper.

The common body synchronizes userspace state, then performs the actual
wait at **`0x128fd`: `mdbg_service(8, buffer, 0x28)`**:

| Syscall argument | Observed value/use |
|---|---|
| `op` / rdi | 8 |
| `arg1` / rsi | Pointer to 40-byte thread-stack output area |
| `arg2` / rdx | Integer byte count `0x28`, not another pointer |
| Buffer offset 4 | 32-bit word, bit 0 selects cancellation/exit |
| Other buffer bytes | Not consumed on this branch; meanings unknown |

The buffer is not initialized by this userspace path. If the return is
nonzero, errno is inspected and **only EINTR retries** (`0x12902..0x1290e`).
Every other error, including ENOSYS, proceeds to the output flag test at
`0x12910`. Returning an error alone cannot reliably suppress the callback.

- With bit 0 at offset 4 set: userspace clears its handler-state flags,
  calls **`(13, (void *)1, NULL)` at `0x129a4`**, ignores that result and
  returns from the common body without invoking the callback. This is also
  the old-SDK thread entry's normal return path.
- With that bit clear: if the saved callback is non-null, userspace calls
  **`(19, NULL, NULL)`** at `0x12899` (old path) or `0x1295a` (new path),
  ignores its result, invokes the callback with the saved argument, then
  calls **`(13, NULL, NULL)`** at `0x128b4` or `0x12975` and ignores its
  result. It proceeds to the non-returning error/termination path at
  `0x128b9`; this is not a loop waiting for another crash. With no saved
  callback it proceeds straight to that termination path.

Unregister first checks that a callback is saved. If so, it calls
**`(11, NULL, NULL)` at `0x129fb`**, ignores the result, then
**`(9, NULL, NULL)` at `0x12a09`**. A nonzero result causes an errno accessor
call but no retry and no returned error; it clears the saved callback and
reports success. It does not join the handler thread. No other mdbg ops
are reachable in these register/thread/unregister paths.

The placement of 11/12/20 suggests preparation/startup synchronization;
19/13 bracket callback delivery/completion. Those names are interpretations,
not measurements of their kernel semantics. In particular a caught signal
is **not** a cancellation result on this READ path: EINTR retries op 8.

## Implementation (ASSUMED pending console measurement)

Op 8 uses native `msleep` with `PCATCH`, `PROC_LOCK`, a process-image wait
channel and no timeout. A spurious wake goes back to sleep. There is no
crash-notification producer, and this implementation never returns a
successful zero-flag crash result to a healthy caller. A future real crash
producer must establish a separate, process-local crash predicate and the
rest of the output contract before adding crash delivery.

The READ registration creates exactly one `SceCoredumpHandler`, and only
that thread calls op 8. There is one waiter slot per process image, reserved
under `PROC_LOCK` through output probing and sleep. A second unmarked caller
returns EBUSY without touching output or sleeping, with one diagnostic per
image. Cancellation releases the slot immediately; a cancelled handler can
finish copyout or retry while the next handler waits. A returning handler
clears the slot only if it still owns it.

Cancellation belongs to the handler's existing OSD-owned `sce_thread` state,
not a process-wide reply bit. Op 8 establishes the current handler, including
the old-SDK entry that skips op 20. That identity survives EINTR and output
faults. Op 9 marks the current handler and wakes the process-image channel.
If no handler is known yet, cancellation is pending until the current
registration's first op 8 identifies it. Once bound, the mark stays with
that thread until its state is reclaimed; a new thread never copies it.
Op 8 returns the initialized 40-byte cancellation reply only when its own
thread is marked. Copyout success or failure never clears or restores marks.

Op 12 starts a new registration by discarding any unbound pending cancel
and retiring the cancelled thread's current-handler identity. It never
clears that thread's cancellation mark. If the new handler already reached
op 8 before op 12, its live identity is preserved. Thus both registration
orders work: the new handler can enter before op 12 after the old one exits,
or after op 12 while the cancelled old handler has not resumed. Op 11 is
shared with unregister and still cannot reset registration state. This
implements the needed registration boundary without claiming op 12's full
retail semantics; a detached image cannot be revived.

This response is **READ-compatible**, but whether the retail kernel uses
that response specifically for unregister is **ASSUMED**. Other output
words are zero, with no claimed retail layout. Output size validation,
EBUSY and error ordering are also assumed.

Ordinary EINTR is returned; ERESTART is normalized to EINTR, which libkernel
explicitly retries. The syscall boundary remains available for fatal
signals and native suspension ASTs. Exit/exec flags also mark the current handler.
This matters because FreeBSD calls `thread_single` **before** the Sony
sysvec teardown hooks: waiting for those hooks alone would hang exit/exec.
Native `PCATCH` sleep abortion makes the thread return to the boundary.
The common `sce_proc_free` path additionally marks the old image dead, cancels
its current handler and wakes its channel under `PROC_LOCK`, before detaching
`p_emuldata`; both
Sony sysvec exit and old-image exec hooks already call that path. An op 8
reference pins the old `sce_proc` until the wait/copyout finishes.

Ops 11, 13, 19 and 20 remain ENOSYS, explicitly diagnosed. The READ path
tolerates those errors; their broader kernel semantics are not invented.
Op 7 and private OPLT retain their existing handling. There is no title ID
or per-title policy in the change.

Unsupported 601 ops bypass the shared ten-lines-per-second diagnostic
limiter. A fixed 32-bit bitmap in `sce_proc` logs each unsupported op in
0..20 once per process image, plus one shared diagnostic for all other signed
values. Another process's op 14 flood cannot hide the title's in-range op.
Lookup and publication take constant time under `PROC_LOCK`, require no
diagnostic allocation, and leave the log sink outside the lock. The bitmap
needs no separate cleanup. Fresh fork/exec state and PID reuse cannot inherit
suppression. Other subsystems' use of `sce_unsupported` is unchanged.

## Validation and later console probe

`tests/orbis/test_mdbg.py` adds production-source host coverage with kernel
primitive doubles: a single waiter, spurious/cross-process wakes, cancellation
before and during wait, EINTR/ERESTART retries, both re-registration race
orders, the old-SDK entry without op 20, and a new handler entering before
the cancelled handler resumes or finishes copyout. Tests cover old cancelled
retries while a new handler owns the slot, unregister before the next first
wait, EBUSY for competing unmarked threads, once-per-image busy diagnostics,
output faults, exit/exec, teardown wake, in-range-op/process isolation, a
7259-call op 14 flood and distinct out-of-range signed-op flooding. The
harness extracts the production thread-state helpers as well as the syscall.
A log-sink interleave checks publication before logging. Existing named-object/
direct-memory lifetime harnesses stub the unrelated mdbg detach dependency.

On the Mac, the new C execution test is deliberately skipped. Pure Python
checks cover source assembly and exit/exec wiring. No C compilation/linking
or VM run was performed. Deterministic doubles are not a native scheduler
or libkernel integration test; native FreeBSD validation and console
measurement remain required for the revised concurrency paths. The owner
reports that the initial fix passed the Little Nightmares hang and reached
its first GPU submissions on the board (ln6); this is not a new run of the
review fixes.

Use a self-authored application in an ordinary title process, importing
the original register/unregister exports by the NIDs above. Its callback
should only atomically increment a counter and print one marker; it must
not acquire engine locks or deliberately fault in the first phase.

1. Print SDK/module identity and thread ID, register with stack size
   `0x4000`, print the return, then run a five-second heartbeat. Report
   **FAIL** if the callback counter changes in this fault-free interval.
2. Unregister, report return and counter, continue heartbeat for a second,
   and verify the coredump thread leaves without a callback. Repeat with
   immediate unregister to cover unregister-before-wait. Re-register both
   after its thread leaves and immediately, without joining the old thread.
3. Re-register, repeat the healthy interval, then exit with the handler
   still registered. A parent/watchdog must reap it within a fixed bound.
   On OpenProspero also cover exec to a tiny native image and a fatal signal
   while op 8 sleeps; neither may hold exit/exec up.
4. In a separate controlled run, direct an ordinary caught signal to the
   handler thread and trace op 8 errno/re-entry; it should not run the crash
   callback. Record actual behavior rather than assuming signal cancellation.
5. Only in a separate disposable faulting process, trigger a deliberate
   application fault after the healthy interval and measure crash delivery.
   Real crash notification is not implemented by this patch.

Where tracing is available, capture 601 entry/return arguments for
8/9/11/12/13/19/20, the 40 output bytes on op 8 return, and thread creation/
exit order. This measures cancellation bits, signal behavior, startup
synchronization and unregister completion rather than inferring them from
API success alone. Keep any console captures outside the repository until
reviewed under ADR-000.
