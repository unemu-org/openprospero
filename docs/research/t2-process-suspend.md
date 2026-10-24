# T2 process suspend/resume — op-mol.47

2026-10-24; PS4 11.00; `t2/suspend`, implementation after research commit
`a7119fe` (research base `b685a50`). Changes remain uncommitted.

**Result:** #614/#561/#651/#562 now implement the measured remote-child
sequence. Preparations validate the target without changing its execution;
#561 synchronously stops all target threads; #562 continues a suspension owned
by this API. Duplicate suspend and resume of a running target return EBUSY.
The system-only gate remains **ASSUMED**. The original S24 application-manager
run is still pending; the controlled guest tests are not S24 acceptance.

Evidence labels: **MEASURED** = owner-approved retail observation;
**MEASURED-OP** = our guest; **READ** = original userspace, pinned metadata or
project/FreeBSD source; **INFERRED** = interpretation; **ASSUMED** = a local
policy outside the retail measurement; **OPEN** = unresolved retail behavior.

## Retail evidence and provenance

The supervisor ran the previous owned-child probe with owner approval. The
worker read **only** `/private/tmp/op-suspend-retail-summary.txt` as its retail
input. Its sanitized records are preserved unchanged in
[the retail fixture](../../tests/experiments/t2_process_suspend.expected).
The worker did not contact a console or read another retail capture.

**MEASURED (supervisor context):** GoldHEN host, ptype 2, authinfo with all caps
bits set. The summary records successful authinfo retrieval but omits the cap
words; their classification comes from the supervisor's explicit report.
**Authorization-negative is not measured.** This capture does not identify the
minimum privilege bit or prove that every ptype-2 caller is authorized.

| Operation / state | MEASURED result and observation |
|---|---|
| 614, 561, 651, 562; impossible positive PID | ESRCH (3), carry set for all four |
| 562; running child | EBUSY (16), child continues running |
| 651; running child | 0, no visible effect |
| 614; running child, repeated | 0 each time, child keeps advancing |
| 561; running child | 0, heartbeat freezes |
| 561; suspended child | EBUSY (16), remains frozen |
| 651; suspended child, repeated | 0 each time, remains frozen |
| 562; suspended child | 0, heartbeat resumes |
| 562; running child after resume | EBUSY (16), keeps advancing |
| Ordinary SIGSTOP/SIGCONT | Child stops and continues normally |
| Probe's nonblocking process-kqueue checks | No events observed before cleanup |

The probe subscribed to **EVFILT_PROC/NOTE_EXIT**, not every possible filter or
process event flag. The absence of those events is not evidence that retail
never reports suspension through any other interface. No syscall entry emits
a synthetic EXIT or an invented completion bit.

## READ userspace contract

[r45 E4](t2-diag-r45.md#e4--syscores-suspend-assertion-614-before-561-inside-a-delivered-ipmi-request)
measured the OpenProspero failure: SysCore called #614 on ShellCore PID 1380,
got ENOSYS/78 (`0x8002004e`), and asserted at application.cpp:1152 before #561.
Zero trace arguments were `nosys` argument elision, not evidence of PID zero.

Pinned orbdata `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`,
`measured/ps4/libkernel/core.json#functions`:

| API / NID | libkernel_sys wrapper → raw stub | Number |
|---|---|---|
| PrepareToSuspendProcess / `5ifAYsFspMM` | `0x36190` → `0x29e0` | 614 |
| SuspendProcess / `NvRYDns8Ydc` | `0x361b0` → `0x24a0` (`-rXkJO1hOk0`) | 561 |
| PrepareToResumeProcess / `-ajib2lKj-c` | `0x361d0` → `0x2e40` | 651 |
| ResumeProcess / `iZ5it+3LGQM` | `0x361f0` → `0x24c0` (`6wXisPohifE`) | 562 |

**READ:** orbdata leaves kernel arity unknown; six unchanged raw argument
registers do not establish six parameters. SysCore's call sites establish
`int sceKernel<Operation>Process(int pid)`. Each wrapper returns zero for a
nonnegative raw result and translates errno on failure. The pinned import/
export records containing these NIDs name libkernel_sys and SceSysCore only;
this bounded search does not exclude indirect consumers elsewhere.

All following addresses are SceSysCore ELF-relative VAs. Its `0x14e40` helper
requires the recorded app state to be running (`+0x10 == 1`), takes the PID
from `+8`, and changes the recorded state to 2 only after success. ESRCH is
specially tolerated at `0x14eae`; duplicate-call avoidance in the app manager
was not itself evidence of the kernel's error.

Normal suspend: userspace manager lock → debugger notification `0x3b6e0` →
#614 at `0x44d7` → manager phase 0 at `0x44ea` → `0x32090` callbacks with mask
1 → #561 at `0x320de` → successful post-callbacks with mask `0x10` → manager
phase 1 at `0x4531`. Failure propagates through debugger cleanup `0x3b7a0`.
Normal resume: #651 at `0x466f` → manager phase 2 at `0x4685` → `0x32150`
callbacks with mask 2 → #562 at `0x3218e` → manager phase 3 at `0x46cb` →
debugger cleanup. Shorter helper paths also exist at `0x321b0`/`0x32210`.
These phases are userspace callback/socket work, not kernel kqueue flags.

The monitor registration at `0x15fc5`–`0x16008` uses the target PID,
EVFILT_PROC (-5), EV_ADD and NOTE_EXIT (`0x80000000`). Its loop at `0x15646`
dispatches that filter to exit handling at `0x158e0`. The separate spawn wait
at `0x1f3d`–`0x1fb2` registers EXIT|EXEC (`0xa0000000`).
[sce_event.c](../../kernel/sys/compat/sce/sce_event.c) passes that filter to
native kqueue. Neither the normal caller nor the retail probe establishes a
separate suspend-completion event the implementation must manufacture.

Original userspace hashes, rechecked in the research turn:

| File | SHA-256 |
|---|---|
| `system/sys/SceSysCore.elf` | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
| `system/common/lib/libkernel_sys.sprx` | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |

No retail kernel was dumped, read, disassembled or searched. No Sony binary or
code is added to the repository (ADR-000).

## Implementation, ownership and safety

[sce_process.c](../../kernel/sys/compat/sce/sce_process.c) uses native
`kern_psignal(SIGSTOP/SIGCONT)`. #561 waits until `p_suspcount == p_numthreads`
under the native process/spin locks, so a successful return is not merely an
enqueued request. The wait drops PROC_LOCK, is interruptible, and rechecks at
one native clock tick because native stop completion wakes the **parent**,
not an arbitrary remote controller. No daemon, kernel worker, callout or
tracing-based synchronization is introduced.

**READ FreeBSD**, pinned `03d26200a599`: kern_sig.c owns signal-stop delivery,
all-thread suspension, default continuation and SIGKILL recovery; kern_thread.c
owns suspension counts. `thread_single(SINGLE_ALLPROC)` is explicitly intended
for a non-user-callable global stopping service and retains the initiating
thread in `p_singlethread`. Retaining that borrowed pointer across unrelated
user syscalls would require additional lifetime machinery. Reusing signal
stopping avoids that machinery and scheduler changes (**ADR-010 justification**).

`struct sce_proc` records image-local `suspended` and `suspend_busy`, protected
by the target's PROC_LOCK, independently of the address-space lock. Stop
ownership and its generation live in Sony state attached to the native proc's
knote list, surviving exec independently of `p_emuldata`. Lookup validates Sony
sysvec/state, native visibility/signal permission and exit state. The stop wait
holds both the native process and Sony state lifetime; it rechecks identity
following exec/exit. Concurrent lifecycle mutations see EBUSY while a stop is
being established. Admission rejects `P_INEXEC` under PROC_LOCK before
installing SIGSTOP, including a single-threaded exec that does not need native
single-threading. Every wait rechecks `P_INEXEC` and `P_STOPPED_SINGLE` **before**
accepting a full suspension count. A concurrent exec/fork transition returns
**ASSUMED EBUSY**, consistent with admission's native-overlap policy, and undoes
the Sony signal stop while preserving native single-threading. If exec already
replaced `p_emuldata`, the identity check returns ESRCH. Cleanup continues the
held process only if the saved generation still owns its signal stop. Native
CONT/KILL notifications revoke ownership synchronously under PROC_LOCK;
PT_ATTACH's traced SIGSTOP notification also revokes it before a debugger can
continue without SIGCONT. A later native or Sony stop cannot authorize cleanup
by the abandoned waiter. An exiting process needs no CONT. Interrupted waits
use the same cleanup. Fork/exec allocate fresh zeroed image-local lifecycle
state; the proc attachment is not inherited or shared by an RFMEM peer. Exit
detaches it while retaining any waiter's reference; module unload drains idle
attachments on images that have since exec'd native code. No `struct proc`
field or upstream change is needed.

**ASSUMED authorization:** require a listed non-title identity and ptype 2,
read under the existing identity lock, then retain native jail/signal checks.
No UID-0 shortcut, syscall filename exception, credential alteration or
native privilege grant from caps. The guest title denial is a test of this
chosen policy, not a retail permission measurement. Authorization precedes
PID lookup; that precedence is also ASSUMED.

**ASSUMED unmeasured boundaries:** nonpositive/group PID selectors return
ESRCH; a native/non-Sony target is outside this interface; self-suspend/resume
returns EINVAL. A pre-existing ordinary signal stop, tracing, native
single-threading, in-progress exec or vfork wait returns EBUSY without
acquiring/continuing it. Preparations do not create a phase token or require a
matching subsequent call.

Ordinary SIGCONT keeps its native ability to continue a signal-stopped target;
the next lifecycle operation reconciles the revoked generation with ownership and
returns running-state EBUSY where appropriate. SIGKILL still terminates a
suspended target. The implementation does **not** add an independent nested
stop reason: ordinary signals and Sony control use FreeBSD's non-nesting
signal-stop state. A complete external CONT→STOP cycle between lifecycle calls
is distinguishable through the native notification even when the stop bit is
set again before observation. These concurrent histories remain unmeasured
retail semantics; deterministic host injections test ownership safety. The
observed sequential signal behavior is preserved. Native wait4 job-control
statuses/SIGCHLD remain native and were not measured by the retail probe.

## Signal producers remain deferred

Orbis #37 and #456 remain unavailable, exactly as on main. Signal delivery
requires an Orbis signal frame and sigreturn (#417), which are not implemented.
The lifecycle adapter's internal native stop/continue calls do not expose a
userspace signal producer. The freebsd_state tests, state driver and contracts
for #37/#456/#429/#345 retain main's behavior without modification.

The suspend fixture forks and execs
[process_signal_native.c](../../tests/orbis/images/process_signal_native.c)
for ordinary STOP/CONT/KILL. This helper is a native FreeBSD ELF in the same
disposable jail; the Orbis parent waits for its successful exit before checking
the signal's effects. Only positive target PIDs and STOP/CONT/KILL are accepted.
The target remains the parent's unreaped child throughout, preventing PID reuse.
This preserves the native-stop ownership, CONT reconciliation, suspended KILL,
stale-PID and real NOTE_EXIT assertions without exposing Orbis kill.

## Proposed chapter amendment text

No architecture chapter or ADR was edited. Proposed text:

> Process lifecycle calls 614/651 validate a target and leave execution
> unchanged; 561/562 stop/continue it and reject duplicate/running transitions
> with EBUSY (PS4 11.00 owned-child observation). Lifecycle ownership belongs
> to one process, under its native process lock, with fresh state on fork and
> exec; RFMEM does not share that state. The implementation reuses native
> all-thread signal stops and preserves real process exit events. Its current
> listed-system/ptype-2 authorization and native-stop overlap policy remain
> assumptions, distinct from the full-caps caller observed on retail.

## Tests and current validation

[process_suspend.c](../../tests/orbis/images/process_suspend.c) mirrors the
retail sequence with a target containing **two independently advancing
threads**. It checks ESRCH, repeated preparations, frozen/continued counters,
EBUSY, no premature NOTE_EXIT, actual NOTE_EXIT on death, assumed title denial,
an ordinary pre-existing SIGSTOP, native SIGCONT reconciliation, SIGKILL while
suspended, stale PID retirement and backing cleanup. It uses the existing
listed SysCore fixture path inside the disposable test jail, like budget.c;
it refuses to replace an existing file there and never impersonates a retail
service on a console. Native signal production uses the helper described above.

Host tests compile the **production** lifecycle adapter with sanitizers and
faultable lock/process/signal doubles, covering denied/native/missing/exiting
and self targets, native stop ownership, interrupted waits, replacement exec
state, exit and racing CONT. Deterministic injections at the wait's lock drop
cover an exec replacing a single-threaded target's state with SIGSTOP still
set, an exec starting after admission, and concurrent native single-threading
with `p_suspcount == p_numthreads`. They require cancellation, a released Sony
stop, cleared ownership/busy state, and retained native flags; a replacement
image is runnable even though its unowned #562 returns EBUSY. These are host
fault-injection regressions, not a deterministic guest scheduler or retail
race measurement. A separate test checks the preserved retail
fixture's error/heartbeat observations. The guest oracle rejects missing check
lines, missing statuses, timeouts and late failures. The previous probe safety
tests retain their watchdog/PID-lifetime coverage and now use the measured
repeat/EBUSY results in their explicit host model.

Gate-fix validation artifacts are under `/private/tmp/op-suspend-gate-fix/`.
The module is built in scratch with the real kernel ABI/warning flags; no
FreeBSD source, patches or pins are changed. These are focused development
checks, not a full merge gate.

| Check | Gate-fix result |
|---|---|
| Orbis host suite | 526 tests, OK; five existing skips |
| Contracts host suite | 112 tests, OK |
| Experiment host suite | 71 tests, OK |
| `python3 tools/contracts/contracts.py check` | 365 syscall records / 34 structs, OK |
| Scratch module build with real kernel flags | 39 translation units and link, OK |
| Focused VM | 32/32 checks; selected contract anchors pass; expected partial-pass exit 5 |
| `git diff --check` (working changes and vs main), new helper whitespace | OK |

Focused command, after scratch module/image preparation:

```sh
IMAGE=/private/tmp/op-suspend-gate-fix/vm/openprospero.raw TMPDIR=/private/tmp \
python3 tests/orbis/run.py --typed --no-build --no-image \
    --only freebsd_state --only process_suspend --only fork --only budget \
    --only cpusets --only events --only parallel --only modules \
    --out /private/tmp/op-suspend-gate-fix/vm
```

The freebsd_state selection runs all four FreeBSD images. The previously
failing #37/#456/#429/#345 checks and the state-driver cleanup pass. All 18
suspend assertions are unchanged and pass, including native STOP ownership,
CONT reconciliation, KILL while suspended, real NOTE_EXIT and PID retirement.
The guest powered off without a panic, including after module unload.
`vm/checks.txt`, `vm/coverage.json`, `vm/results.log`, `vm/console.log` and
`vm-run.log` retain the VM evidence. Host/build logs, reproducible scratch
build scripts and source/module hashes are in the same scratch root.
The FFS intermediate, raw disk image and disposable stage were deleted.
No VM image is retained.

Second-review race-fix validation is under
`/private/tmp/op-suspend-review2/`. The production-adapter sanitizer test passes
all four deterministic exec/single-threading cases described above. Scratch
mutations independently removing the exec admission guard, restoring the
identity-gated CONT cleanup, or removing the concurrent-transition check each
fail those regressions (`mutations.log`); the fixed adapter passes. The kernel
preprocessor confirms `_PHOLD` only increments `p_lock` under PROC_LOCK and
does not drop that lock between admission and SIGSTOP.

| Check | Second-review result |
|---|---|
| Orbis host suite | 526 tests, OK; five existing skips |
| Contracts host suite | 112 tests, OK |
| Experiment host suite | 71 tests, OK |
| Contracts check | 365 syscall records / 34 structs, OK |
| Scratch module build with real kernel flags | 39 translation units and link, OK |
| Focused VM | 25/25 checks, expected partial-pass exit 5 |
| `git diff --check` (working changes and vs main) | OK |

```sh
IMAGE=/private/tmp/op-suspend-review2/vm/openprospero.raw TMPDIR=/private/tmp \
python3 tests/orbis/run.py --typed --no-build --no-image \
    --only freebsd_state --only process_suspend --only fork --only modules \
    --out /private/tmp/op-suspend-review2/vm
```

All 18 suspend assertions retain their previous results. The signal/state
checks (#37/#456/#429/#345), native exec/fork and SINGLE_BOUNDARY group-signal
checks, state-driver cleanup and module unload pass. The guest powered off
without a panic. These guest checks preserve the sequential/native behavior;
the deterministic race regressions use host fault injection. Logs, scripts,
source/module hashes and VM check/coverage records remain in scratch; the FFS
intermediate, raw disk image and disposable stage were deleted.

Third-review ownership validation is under `/private/tmp/op-suspend-review3/`.
Deterministic production-adapter doubles inject native CONT, exec replacement,
then either native STOP or a completed new Sony suspension before the old
waiter wakes. A second pair models PT_ATTACH's traced STOP notification and
ptrace continuation/detach without SIGCONT before exec and the fresh stop.
They require the proc-scoped generation to advance, preserve the new owner's
stop and allow only that owner's resume, with no extra CONT. Same-image native
CONT→STOP and exit/unload attachment cleanup are also covered. All earlier
exec/single-threading cases and the measured sequential fixture are retained.
Four scratch mutants removing cleanup ownership checks, native revocation,
ptrace revocation or safe exit-handler drain ordering fail the regressions.

The Orbis host suite passes 526 tests with five existing skips using
`/opt/homebrew/bin/python3.14` (3.14.8); the focused sanitizer tests also pass
with Python 3.14.7. That interpreter's unrelated jail-cleanup timing failure
was reproduced against the byte-identical committed hook (`jail-baseline.log`),
while all 11 jail tests pass with 3.14.8. Contracts host tests (112), experiment
host tests (71), contracts check (365 syscalls / 34 structs), all 39 real-kernel
translation units and module link, and `git diff --check` pass. The final
focused VM uses the same command/groups as the second review above and passes
25/25 checks (expected partial exit 5), preserving all 18 suspend assertions and
the signal/state results. Its check list is identical to the previous review;
shutdown and module unload complete without a panic. Logs, scripts and hashes
remain in scratch; the raw disk, FFS intermediate and disposable stage were
deleted. No console run or new retail measurement was performed.

## S24 re-run — supervisor to fill

Pending. Capture original SysCore's #614/#561/#651/#562 arguments and results,
actual target thread progress, callback ordering and process events. Confirm
that original SysCore survives application.cpp:1152. Controlled fixture success
is not original SysCore or Shell UI startup acceptance.

No console contact, Beads commands, commit/push or Dolt sync. No changes to
`tools/pins`, `tools/build/patches`, `freebsd-src`, architecture documents or
ADRs; no access to `~/src/orbkit-dev/logs`.
