# T2 thread user-context suspension (op-mol.81)

2026-10-26; `t2/thread-suspend`, base main `f6d8eae`.

Revised after supervisor r97 against retail-aligned implementation `aab0fe3`.
Retail probe merged at `0237bab` (record commit `32c236b`).

Evidence labels: **READ** = userspace disassembly or FreeBSD source;
**MEASURED** = an actual trace/test; **INFERRED** = consequence of those;
**ASSUMED** = compatibility policy without a retail oracle. No Sony kernel
image was read. Sony binary offsets below are virtual addresses relative to
the module, not file offsets. No Sony bytes are added to the repository.

## Failure and scope

**MEASURED**, existing S24 `obj/s24/runs/r94-nodraw/trace.txt:185149`:
ShellUI (`eboot.bin`, pid 1408) reaches unimplemented syscall 632 and gets
ENOSYS (78). `terminal.txt:1794` prints
`pthread_suspend_user_context_np failed for 881ea3860: 78` before Mono aborts.
The trace's zero arguments are not proof of a zero TID: the old generated
slot had `sy_narg = 0`, so no argument was fetched for that trace.

Implemented here: 632 acknowledge a stable syscall-entry or user-boundary
context, 633 release that exclusive suspension, 634 copy its immutable
context. These are Sony
personality syscalls, confined to the caller's process. Native processes
keep their native syscall vector. 635 (set another thread's context) remains
unimplemented; it is not imported by this Mono path.

The contracts deliberately say **partial**. The syscall argument flow and
Mono's GPR mapping are established by userspace reads; the supervisor's retail
probe now measures exclusive suspension, self/duplicate errors and blocked
wait behavior. Unprobed errors/lifecycle policy and the context extension
remain explicit assumptions. No nesting counter remains.

## Userspace derivation

Inputs are decrypted 11.00 modules under
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00/system/common/lib/`:

| Module | SHA-256 |
| --- | --- |
| `libkernel_sys.sprx` | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |
| `libmonosgen-2.0.sprx` | `35bbd9e11a5cc4b6863353fa425f096fc5b1dd8d15dc49cadb757894d4afa22a` |

Names/NIDs come from orbdata `f35563c2bf5f`,
`external/ps4libdoc/known-names.json` and
`external/ps4libdoc/system/common/lib/{libkernel_sys,libmonosgen-2.0}.sprx.json`.
`measured/ps4/libkernel/core.json` supplies the regular libkernel addresses
and caller cross-references. Its regular-libkernel stub addresses must not
be confused with the `_sys` module's addresses.

### Actual arguments and errors (READ)

| Public function / NID | `libkernel_sys` entry → stub | Kernel interface |
| --- | --- | --- |
| `pthread_suspend_user_context_np` / `cfjAjVTFG6A` | `+0xf740` → `+0x2c20` | 632: `long tid` in RDI |
| `pthread_resume_user_context_np` / `QRdE7dBfNks` | `+0xf7f0` → `+0x2c40` | 633: `long tid` in RDI |
| `pthread_get_user_context_np` / `YkGOXpJEtO8` | `+0xf880` → `+0x2c60` | 634: `long tid`, output pointer in RSI |
| `pthread_set_user_context_np` / `el9stmu6290` | `+0xf910` → `+0x2c80` | 635: `long tid`, input pointer in RSI; out of scope |

These public functions receive a **pthread pointer**, not a kernel TID.
All look it up and lock it through `+0x34ce0`, then sign-extend its first
32-bit word into RDI. Get/set preserve their second argument through that
lookup, then pass it in RSI. There is no pid, context length, timeout, flags,
or resume-context argument in the inspected paths. No extra register is
given a defined value that reaches those stubs as an argument.

The helper returns EINVAL (22) for a null pthread pointer (`+0x34d43`),
ESRCH (3) for a pointer absent from its hash list or a terminated thread
(`+0x34d17`, `+0x34d9d`…`+0x34dd5`). These are **library-side** errors,
not evidence of the kernel's raw-TID error order. The wrappers return a
positive error number: if the stub returns -1, they fetch `errno`; otherwise
they return its result. The stubs implement ordinary FreeBSD carry/errno
syscalls. Regular `libkernel.sprx` has the same argument flow at
`+0xebd0/+0xec80/+0xed10/+0xeda0`, using stubs
`+0x2130/+0x2150/+0x2170/+0x2190`.

The suspend wrapper holds library thread-list and target locks across the
syscall. It contains no userspace suspend counter or post-syscall polling.
Thus neither nesting nor synchronous acknowledgement can be **READ** from
that wrapper alone.

### Mono sequence and context (READ)

`libmonosgen-2.0 +0x262e70` obtains the pthread pointer from its thread-info
record at `+8`, calls suspend at `+0x262e98`, and aborts on any nonzero
result. Immediately afterward it passes the same pthread and a stack buffer
at RBP minus `0x520` to get-context (`+0x262ecc`). There is no intervening
yield, sleep, or status query. **INFERRED**: a successful suspend followed
by get-context must supply a stable usable snapshot; returning success for
an unacknowledged AST would violate that consumer's assumption.

The runtime installs a callback table at `+0xd617a` through `+0x265960`.
Its get-context consumer is `+0xc9760`, reached from `+0x262f11`; it calls
the converter at `+0x2564c0`. The converter reads all sixteen integer
registers plus RIP from the Sony context and writes Mono's internal register
array. No TLS base, XMM, YMM, or XSAVE field is read by this converter.
The reverse converter at `+0x256570` independently corroborates the offsets.
The resume path calls the public resume at `+0x262f9a` with just the pthread
pointer. Its later internal-context work does not pass a context to 633.

`libkernel_sys +0xd420` (`setcontext`) copies **0x500 bytes** to a local
buffer before its syscall. Its swap-context wrapper also copies 0x500.
The internal save helper `+0x27e14…+0x27eb9` writes the integer fields,
uses FXSAVE at `+0x120`, writes FP format `0x10002` at `+0x110`, FP owner
`0x20001` at `+0x118`, and context length **0x480** at `+0x108`.
The restore helper `+0x3678…+0x370a` reads the same FP tags and uses
FXRSTOR at `+0x120`. Its initial sigprocmask call passes the buffer start.

Offsets below are from the **whole 0x500-byte user context**, not FreeBSD's
native `mcontext_t`. Integer registers are eight bytes each.

| Offset | Meaning | Evidence |
| --- | --- | --- |
| `0x000` | signal-mask prefix; native 16-byte subset copied here | READ restore helper passes buffer start to sigprocmask; subset size ASSUMED |
| `0x010…0x03f` | unestablished prefix | zero |
| `0x040` | on-stack indicator | ASSUMED native-compatible prefix |
| `0x048, 0x050, 0x058, 0x060` | RDI, RSI, RDX, RCX | READ Mono converter |
| `0x068, 0x070, 0x078, 0x080, 0x088` | R8, R9, RAX, RBX, RBP | READ Mono converter |
| `0x090, 0x098, 0x0a0, 0x0a8, 0x0b0, 0x0b8` | R10, R11, R12, R13, R14, R15 | READ Mono converter |
| `0x0c0…0x0df` | trap/segment/flags/error positions | ASSUMED native order; segment selectors copied, diagnostics and flags zero |
| `0x0e0` | RIP | READ Mono converter and save/restore helpers |
| `0x0e8, 0x0f0` | CS, RFLAGS | READ save helper |
| `0x0f8, 0x100` | RSP, SS | READ converter / save helper |
| `0x108` | machine-context length 0x480 | READ save helper |
| `0x110, 0x118` | FP format, FP owner | READ save/restore helpers |
| `0x120…0x31f` | 512-byte FXSAVE area, including XMM0–15 | READ FXSAVE / FXRSTOR |
| `0x320…0x4ff` | unestablished extension/trailer | zero |

**FS base / XSAVE limit:** the inspected userspace paths do not establish
the positions or validity flags for FS/GS bases, YMM high halves, XSAVE
headers, or trailing ucontext fields. It would be incorrect to transplant
FreeBSD's native tail or invent an exact Sony definition. These bytes remain
zero, no native pointer or extended-state flag is exported, and 635 is not
advertised. Native FS/GS bases and the entire native FPU state remain intact
through the stop/resume itself. Mono's observed GPR consumer is covered;
full Sony extended-context compatibility needs a separate userspace oracle.

## Retail own-thread measurements (MEASURED)

Provenance: supervisor-run PS4 11.00 firmware `11008001`, fixture
[`tests/experiments/t2_thread_suspend.c`](../../tests/experiments/t2_thread_suspend.c),
record [`t2_thread_suspend.expected`](../../tests/experiments/t2_thread_suspend.expected).
All **12/12** sequences completed with `rescue 0` and `cleanup 1`. Cases
1/2 use user spin, 3/4 Sony sema, 5/6 evf, 7/8 private umtx WAIT_UINT (15),
9/10 nanosleep (400 ms), and 11/12 self-suspend. Odd cases call pthread
wrappers; even cases issue separate raw calls, with real carry/error results.
Each non-self trial tries a running resume, first suspend, duplicate suspend,
get-context, first resume and second resume. Raw trials signal the object
before resume; wrapper trials signal after resume.

| Observation | Retail result (MEASURED) |
| --- | --- |
| 632, blocked sema/evf/private umtx/nanosleep | 0 in 4–12 microseconds; wait later completes successfully, no EINTR |
| 632, user spin | 0 in 520 / 1151 microseconds; heartbeat does not advance while suspended |
| Second 632 on suspended target | EINVAL (22), cases 1–10, including raw carry=1; no nesting |
| 633 on running target or second resume | EINVAL (22), cases 1–10 |
| 632 on self | EDEADLK (11), wrapper case 11 and raw case 12 |
| Signal sema/evf/umtx before 633 | `returned_before_633 0`; successful wait only after resume, cases 4/6/8 |
| 400 ms nanosleep expires before 633 | no user return before resume; successful elapsed wait 594969 microseconds, case 10 |
| 634 while suspended | 0; guards intact and RSP inside the target's own stack, cases 1–10 |

The record explicitly reports RIP **unclassified**; it does not establish
exact saved RIP semantics, a complete context-extension layout, or enqueue
proof for every individual wait. IPMI is explicitly skipped by this retail
probe. Entry-frame conversion, IPMI/native wait coverage and teardown remain
implementation choices verified in the VM, not additional retail claims.
The prior nested-count and self-EINVAL assumptions are superseded here.

## Implemented semantics

Rows marked **MEASURED** follow the fixture above. Remaining error/lifetime
policy is **ASSUMED**; VM tests measure OpenProspero rather than retail.

| Condition | Result / policy |
| --- | --- |
| Suspend another live thread in this Sony process | exclusive stop; acknowledge a sleeping syscall from its entry snapshot, or a user-running target in AST; blocked/user gating MEASURED |
| Second suspend, same or different caller | EINVAL; leave existing stop/context/owner unchanged; duplicate error MEASURED, different caller policy ASSUMED |
| Resume suspended target | release the one stop; original syscall and frame/FPU continue; gating MEASURED |
| Self suspend | EDEADLK (11), MEASURED |
| Missing, nonpositive, exited, or other-process TID | ESRCH; no global TID lookup or privilege bypass |
| Get running/not-yet-acknowledged thread | EINVAL; never copy a live frame |
| Resume without a stop, including second resume | EINVAL, MEASURED |
| Invalid context output pointer | EFAULT; preserve stop and snapshot |
| Requester interrupted before acknowledgement | native EINTR/ERESTART; roll back that request |
| Another thread cancels pending suspension with resume | ECANCELED; request identity prevents touching a replacement stop |
| Suspending thread exits | release its requests; rejected duplicate callers own nothing |
| Native single-thread stop while 632 is pending | unwind and restart 632 after native stop, old request rolled back |
| Any thread with a published syscall entry | acknowledge immediately, regardless of scheduler state; never abort or replay its syscall |
| User-running thread | schedule AST; acknowledge there or at a subsequent syscall entry |
| Acknowledged syscall completes before resume | park in AST; keep the published entry snapshot until resume |

### Mechanism and unchanged syscall execution

`sce_thread_suspend.c` uses the existing third-party **TDA_MOD3** AST slot
(`ASTR_ASTF_REQUIRED`). Only Sony targets receive it. Native TDA_SUSPEND,
debugger ownership and scheduler suspend counts remain native.

At every Sony syscall entry, after normalizing the fast-entry frame,
`sv_fetch_syscall_args` calls `get_mcontext` **on the current target** outside
PROC_LOCK. It saves its user registers and live FPU state, converts to the
Sony layout, then publishes the entry snapshot and `in_syscall` under
PROC_LOCK. The per-thread OSD state is allocated before dispatch can block.
This also covers the first syscall and targets already sleeping before any
632 request. The native retval helper receives the original error unchanged;
the return hook only clears `in_syscall` under the same lock.

632 holds PROC_LOCK, schedules MOD3 under `thread_lock(target)`, and checks
`in_syscall`. It publishes a copy of that immutable entry frame immediately
and returns, independent of scheduler state: sleeping, enqueuing, running in
kernel, lock waits and yields all retain the same saved user entry context.
The kernel continuation is allowed to finish and release its resources.
The former `TD_IS_INHIBITED` condition was unnecessarily restrictive for a
mechanism that gates only user return. It could miss transitions and defer
acknowledgement to repeated 100 ms polls.
The target need not run, release a resource, or acknowledge an event. No
remote live trapframe/FPU read is necessary. Scheduling AST before testing
the inhibitor closes the sleep-to-return race: even if the target wakes
immediately, it cannot pass the user boundary while suspended.
If it is running, an IPI prompts the remote CPU to check ASTs; timed requester
checks remain for lifecycle/cancellation. If a user-running target enters a
syscall before its AST executes, the entry hook itself publishes the entry
snapshot and wakes the controller before dispatch can wait or take a lock.
The return hook also publishes any pending acknowledgement before clearing
`in_syscall`, serializing all three paths under PROC_LOCK. Kernel paths no
longer depend on sampling a scheduler inhibitor or waiting for another poll.
`kern_sigsuspend` also uses `sv_set_syscall_retval` to prepare EINTR before
waiting, with PROC_LOCK already held. That preparation is not completion:
the hook neither recursively acquires PROC_LOCK nor clears `in_syscall`.

The syscall's kernel continuation may complete while suspended. At return,
MOD3 parks it before user code can execute, retaining the already published
entry snapshot even though the native return frame now contains a result.
An initially user-running target instead captures and publishes its frame
in AST. The snapshot remains immutable across rejected duplicate requests
and signal processing until resume. `ready` (usable snapshot) is separate
from `parked` (actually sleeping in AST).

**No suspend-induced EINTR, timeout extension, duplicate delivery, spurious
CV completion, or double mutex unlock:** the adapter never calls
`sleepq_abort`, `set_mcontext`, or a wait-specific wake, and never changes
syscall errors, return values, RIP or arguments. A condition waiter remains
in its original wait, a timed wait's deadline keeps running, and IPMI can
complete a delivered operation exactly once. Only the user's actual event,
timeout or native signal/exit can finish the wait. Resume of a still-sleeping
target just removes the user-return gate; it does not finish its wait.
Native signal interruptions retain native semantics. The obsolete synthetic
abort/restart and CV-spurious-success machinery from r95 is removed.

Fast syscall entry omits saved R10/R11 slots. Orbis argument fetch normalizes
them from argument four and RFLAGS before snapshot/IRET use; pure user-mode
interrupt frames retain their actual registers. Trap diagnostics remain
zero, following `get_mcontext`, because fast entry does not initialize
`tf_trapno`/`tf_addr`. The 0x500-byte output is zero-initialized before field
assignment, so neither native layout padding nor uninitialized trap metadata
can become part of the Sony result.

Resume takes no context argument, changes no user register, and does not
call `set_mcontext`. The original native trapframe, TLS bases and full FPU
state already remain on the target. Waking it restores execution through
the ordinary native return path; it cannot apply the snapshot to another
thread or use guessed Sony extended-state offsets as input.

### Lifetime, exit, exec and signals

PROC_LOCK protects the suspension flag, acknowledgement, requests and snapshots.
Each admission to 632 has a separately reference-counted request linked into
its owner's outgoing list and its target's incoming list. Both OSD states
are pinned by that request. The lists share one request reference; a still
waiting syscall owns another. An early resume, owner exit, or target exit
can detach a pending request without freeing the waiter's state/channel.
Every wait rechecks process membership and OSD identity; a cancelled request
cannot clear a replacement request or a reused TID.

A target accepts exactly one request, including while its first 632 awaits
acknowledgement. The boolean flag is reserved under PROC_LOCK; any second
632 returns EINVAL without adding a request, changing the owner or touching
the snapshot. There is no nesting/overflow counter. Each owner may still
suspend several distinct targets. Resume removes the single incoming
request, including cross-thread resume (an unmeasured compatibility policy).
**`sv_ontdexit`, under PROC_LOCK before TID removal, releases outgoing
requests and invalidates incoming ones.** This precedes OSD reaping, so an
exiting suspender cannot strand a live target. A caller whose duplicate
request failed has no ownership to release when it exits. The OSD destructor
only frees state after the lists and references drain.

This costs two 0x500-byte snapshots plus request metadata per Sony thread,
and a current-thread context/FPU save at each syscall entry. It trades that
overhead for a fully initialized entry frame before any possible wait.

New threads/fork children inherit no suspend state. Sony `sv_onexec_old`
releases requests and clears the surviving thread's slot and pending MOD3
bit, including exec to a native image. Native SINGLE_EXIT invokes
`sv_ontdexit` for siblings and the last process thread. `imgact_sce`'s
existing unload gate refuses unload while any Sony process exists, so an
active or pending Sony AST cannot outlive the module.

Both wait paths explicitly give native lifecycle machinery priority. A
pending 632 rolls back its own request and returns ERESTART for a temporary
native stop, or unwinds for teardown. In AST, `thread_suspend_check(0)`
handles fork, debugger/process stops and SINGLE_EXIT before another park.
P_WEXIT, P2_WEXIT, P_SINGLE_EXIT and P_ASYNC_EXIT invalidate our requests;
P_ASYNC_EXIT schedules its native AST instead of requeueing a Sony park.
The parked loop repeats the native check after an interrupted sleep as
well as before sleeping, so an interrupted park cannot repeatedly requeue
itself ahead of exit.

Otherwise an interrupted park leaves the published acknowledgement intact
and queues MOD3 again, returning to the AST loop, not userspace. Native signal processing
precedes MOD3; handlers are prepared normally but cannot execute until the
Sony suspension is released. A handler cannot replace the published snapshot during the current stop. Sony sigreturn is outside this change; the signal fixture exits its
thread from its handler instead of returning through syscall 417.

## Supervisor r95 diagnosis and follow-up (historical)

**MEASURED**, `obj/s24/runs/r95-nodraw/stacks.txt:287` places pid 1410,
TID 100471 (`SceShellUIMain`) in **scesusp**. The corresponding kernel stack
in `results.log:490` and `final.txt:139` ends in
`sys_orbis_thr_suspend_ucontext`, not `sce_suspend_ast`. Therefore this is
the **suspender waiting for acknowledgement**, not a suspended main thread
waiting for resume. The target's AST park has a different wchan, `sceuctx`.
No other ShellUI thread in the saved inventory is in `sceuctx`.

The SGen worker (100525) is in `__umtx_op_cv_wait`, as are both Threadpool
workers and many other threads. `trace.txt:54131` records its indefinite
umtx operation 8 entering at 21024 ms; its return is absent. The last
TID-qualified main-thread record is `trace.txt:213534` at 66446 ms. There
are **no 632/633/634 records at all** in this trace: the old script counted
successes only in END aggregates and did not print those calls' entries or
successful returns. The captured output does not contain the END counts.
Thus the exact target TID and previous successful resume history cannot be
recovered from these artifacts. No failing 633 is recorded. For the
outstanding call shown on the main thread's kernel stack, Mono cannot yet
reach either 634 or 633 because 632 has not returned.

**READ**, the same 11.00 Mono image as above: `+0x265c80` selects the async
suspend path and tail-calls `+0x262e70` at `+0x265cd3`; the thread iteration
in `+0x265d20` calls it at `+0x265f86`. That routine calls the library's
suspend at `+0x262e98`, then immediately gets the context at `+0x262ecc`.
Resume dispatch `+0x265ac0` calls `+0x262f70` at `+0x265b62`, which calls
`pthread_resume_user_context_np` at `+0x262f9a`. A GC-triggering mutator can
perform this sequence; it is not necessarily the SGen worker. The kernel
stack identifies the r95 caller as the main thread. It does not identify
which eligible managed thread Mono was scanning when it blocked.

**INFERRED**, and reproduced in the guest regression: excluding indefinite
CV_WAIT from synthetic interruption can leave the collector in 632 forever.
Returning asynchronous success would not fix that consumer: its immediate
634 needs an acknowledged stable frame. Replaying CV_WAIT would release the
mutex twice. The r95 fix unwound the native wait once, returned a tagged spurious
success, and acknowledged the user frame in AST before Mono's get. That
approach is superseded by the passive syscall-entry acknowledgement above.
The guest holds a simulated library thread-list gate across suspend/get/
resume and verifies that the target does not need that gate to acknowledge.
There is no evidence here that nesting semantics caused the r95 hang.

**Teardown evidence limit:** `status.txt` reports a 1221-second timeout,
but `results.log` ends during the `=== trace ===` export. It never prints
`=== cores ===`, `=== teardown ===`, `teardown-left`, or `=== end ===`.
The captured guest script prints those later, and only then starts its
SIGSTOP/SIGKILL cleanup. These artifacts do not establish that an actual
kill/exit attempt hung, nor a specific teardown lock cycle. The new tests
exercise those paths directly instead of attributing the serial-export
failure to a kill that the captured run has not shown reaching.

The revised observation script prints both entry and return of 632/633/634,
including caller TID, target TID, result and errno. This distinguishes an
unacknowledged request from a failed resume in the supervisor's next run.

## Supervisor r96 diagnosis

**MEASURED**, existing `r96-nodraw/trace.txt:187877`: at 54618 ms, caller
100474 (`SceShellUIMain`, pid 1410) enters 632 for target **100579**
(`Threadpool worker`). There is no matching return, get or resume for that
request, and no 633 entry or return anywhere in this trace.
`stacks.txt:287` places the caller in `scesusp`; line 333 places
the target in **sceevf**. The preceding targets 100577/100578 have successful
632 followed immediately by successful 634 (trace lines 187864–187874).
Many earlier targets are already parked in `sceuctx`; the stopped-world
resume phase cannot begin until this outstanding 632 returns. This is a
collector/mutator on the main thread, rather than the SGen worker, which is
still in `ucond` (line 288).

**INFERRED**, the r95 syscall-specific abort policy made 632 wait for natural
completion of this indefinite evf syscall. Extending the whitelist to every
Sony wait would still force unnecessary wake/restart behavior. The revised
policy acknowledges the stable saved entry context while any syscall target
is inhibited and gates only its subsequent user return. This satisfies
Mono's immediate 634, including library locks held across the wrapper, and
does not require the blocked target to acquire any userspace lock.

## Supervisor r97: acknowledgement latency and export timeout

**MEASURED**, existing `r97-nodraw/trace.txt:1578488`: at 335954 ms,
pid 1409 caller **100189** (`SceShellUIMain`) enters 632 for **100611**.
This is the only unmatched suspend in the exported trace. The last exported
timestamp is **336003 ms**, just **49 ms** later. `stacks.txt:355` shows
target 100611 sleeping in **sceevf**, and its user stack at line 475 begins
at libkernel `0x80000224c`, the evf syscall stub. The controller is in
`scesusp` (`stacks.txt:289`; `results.log:490` shows the 632 kernel stack).
It is not waiting on the GPU or another Sony suspend park. The unrelated
running CPU-2 thread is 100581, `SceBgftWatchThread`.

**MEASURED**, earlier 632s for target 100611 return successfully, including
335658→335856 ms (198 ms); the largest completed suspend in this trace is
2559 ms, also for 100611. The final unmatched call has less captured follow-up
than the old 100 ms retry interval. No captured scheduler inhibitor bits or
private `in_syscall` value establish its admission-time state. Thus a
permanent kernel deadlock or a missed 633 cannot be inferred from this final
snapshot. What is reproducible is the old admission predicate's delay when
a kernel continuation is running/enqueuing rather than TDS_INHIBITED; the
state-independent acknowledgement and entry/return publication above close
that gap without exporting a remote mutable frame or interrupting a wait.

**MEASURED**, `status.txt` reports 1222.1 seconds waiting for the script-exit
marker. `results.log` is about 160 MiB and ends **mid-trace export**; there
are no `=== cores ===`, `=== teardown ===`, `teardown-left`, or `=== end ===`
markers. `syscore_guest.sh` at `aab0fe3` exported the entire trace before
issuing its cleanup signals. Hence the recorded timeout does **not** show
an attempted kill/exit hanging: the teardown commands were never reached.
Compressing the existing 150468489-byte exported trace locally yields
8514921 bytes, about 11.4 MB after base64, versus 150.5 MB of raw UART output.
This is analysis of existing evidence, not another S24 run.

The harness now finishes observation and snapshots, collects cores/files,
then freezes/kills/reaps jail clients **before** transferring the trace.
It exports gzip/base64 and the host reconstructs the original `trace.txt`,
including late observer stderr. Invalid, empty or truncated compressed
transport fails the run instead of accepting corrupt evidence. Plaintext
older runs remain readable. No observation probes or retail startup behavior
are changed. The focused VM exercises the actual export commands using
only generated text, without launching S24 or Sony firmware.

The native debugger fixture `thread_suspend_debug_native.c` owns a Sony
child, stops exactly its spinning target LWP using PT_SUSPEND, then continues
the controller. With no target syscall entry/AST available, the controller's
632 is provably still pending after 50 ms (an unexpected return is reported
over a pipe). A third thread triggers exit or exec, or the native parent
sends SIGKILL. All three paths must drain/reap the child. This directly tests
PCATCH rollback, exit1/thread_single and debugger/native suspension rather
than assuming that killing an already acknowledged sleeper covers a pending
632. Native lifecycle handling already had priority; the new tests confirm
it independently of the serial-export failure.

## Validation

`tests/orbis/test_thread_suspend.py` compiles the actual adapter under ASan
and UBSan. Twenty-two deterministic cases exercise duplicate rejection, lifetime,
copy faults, owner/target exit, exec, cancellation/request identity, signal
ASTs, native teardown priority, generic syscall sleepers (including an
unknown syscall), zero target wakeups and unchanged entry context after
completion, running kernel continuations, entry/return acknowledgement,
sigsuspend pre-return locking and pending SINGLE_EXIT rollback.
Duplicates from another caller and during pending acknowledgement
are rejected without stealing ownership. It also builds the Sony guest and
verifies runner selection.

`tests/orbis/images/thread_suspend.c` exercises distinctive spin GPRs and
XMM15, copyout errors, 300 spin/duplicate-error cycles, deferred real signals,
foreign TIDs, normal exit, native fork, rejected competing owners and
exit/exec/SIGKILL.
It tests blocked read and 100 nanosleep cycles without synthetic EINTR.
IPMI receive, evf wait, Sony sema wait, umtx CV wait, kevent,
nanosleep, native usem and retail-style private umtx WAIT_UINT (15) each get
30 suspend/duplicate/get/get/resume/second-resume cycles.
The real event or timeout completes while held, context stays byte-identical,
duplicate 632 returns EINVAL without releasing the stop; one resume allows
progress and the second returns EINVAL. The original result returns once.
Alternate cycles resume before the event/timeout; the
target must remain in its original syscall until that event/timeout occurs.
The CV tests verify release/reacquisition of its mutex.
There are 300 exact Mono sequences plus 500 races with CV/clock/sleep
syscalls. Every wait family also gets suspender exit after duplicate rejection,
process exit, exec, external native kill -9, and SIGSTOP-then-kill -9 tests,
covering both in-syscall acknowledgement and completion-to-AST parking.

The `thread_suspend` runner group has a guest timeout and is wired into
`build.py`, `run.py`, and all three contract records. Focused VM validation
uses a freshly compiled/linked `orbis.ko` and this guest in a private QEMU
overlay of the existing base image; shared object files and `freebsd-src`
are not modified. Native compile commands use the existing cross-build's
FreeBSD headers/options/target flags. Logs and the local reproduction
scripts are under `/private/tmp/op81*`.

**MEASURED**, original implementation validation (before r95):

| Check | Outcome / local log |
| --- | --- |
| `python3 -m unittest discover -s tests/orbis -p 'test_*.py'` | 717 tests, OK, 8 existing prerequisite skips; `/private/tmp/op81-orbis-host.log` |
| `python3 -m unittest discover -s tools/contracts -p 'test_*.py'` | 117 tests, OK; `/private/tmp/op81-contract-host.log` |
| Focused sanitizer host fixture | 2 tests including 10 adapter transition cases, OK; `/private/tmp/op81-host.log` |
| Complete personality module cross-compile and relocatable link | PASS, warnings treated as errors; `/private/tmp/op81-compile.log` |
| `python3 tools/contracts/contracts.py check` | 365 syscalls / 39 structs, OK; `/private/tmp/op81-contracts.log` |
| `git diff --check` | PASS |
| Focused QEMU VM with final module and guest | All fixture checks PASS, exit 0, no panic; `/private/tmp/op81/{results.txt,console.log}`, `/private/tmp/op81-vm.log` |

The final module SHA-256 is
`24dfb878bf8c37265b07ff04106d48311ada1810c75f5e4e1e63139c71d259eb`;
the VM prints and verifies this hash before running the fixture. This was
a focused VM check, not the full merge gate.

**MEASURED**, r95 follow-up validation:

- Complete module cross-compile/link with warnings as errors: PASS.
- Focused VM: all 29 checks PASS, including 800 GC cycles and fifteen
  external kill/reap cases; no panic. The VM verifies module SHA-256
  `03737dbff2d4246fab6d19a946db0d21df15a07c98e8c4be77df0e2ac9d03954`.
- Orbis host suite: 718 tests, OK (8 prerequisite skips).
- Contract host suite: 117 tests, OK. Focused ASan/UBSan fixture includes
  fifteen adapter transition cases. Contracts check: 365 syscalls and
  39 structures, OK. `git diff --check`: PASS.
- The new caller/target entry-and-return DTrace clauses compile in the
  focused guest (`dtrace -e -Z`); this does not execute S24.

Follow-up logs/scripts are `/private/tmp/op81-r95*`, especially
`op81-r95-vm.log`, `op81-r95/results.txt`, `op81-r95/console.log`,
`op81-r95-compile.log`, `op81-r95-orbis-host.log`,
`op81-r95-contract-host.log`, `op81-r95-contracts.log`, and
`op81-r95-trace-compile.log`.

**MEASURED**, r96 follow-up validation:

| Check | Outcome / local log |
| --- | --- |
| Orbis host suite | 718 tests, OK, 8 prerequisite skips; `/private/tmp/op81-r96-orbis-host.log` |
| Contract host suite | 117 tests, OK; `/private/tmp/op81-r96-contract-host.log` |
| Final focused ASan/UBSan adapter and guest compilation | 2 tests, including 17 adapter cases, OK; `/private/tmp/op81-r96-host.log` |
| Full module cross-compile/link, warnings as errors | PASS; `/private/tmp/op81-r96-module.log` |
| Contract generation, syscall-table regeneration and check | 365 syscalls / 39 structs, OK; `/private/tmp/op81-r96-{gen,sysent,contracts}.log`; ABI/generated files unchanged |
| Focused VM, freshly installed module and guest | All 41 checks PASS, exit 0, no panic; `/private/tmp/op81-r96/{results.txt,console.log}`, `/private/tmp/op81-r96-vm.log` |
| `git diff --check` | PASS |

The r96 VM verified module SHA-256
`105565dbedd15c919d4b0d4b06df28d5ab82fe96761dca4be2f4238867efa1ab`.
That prior wait matrix included 210 nested cycles split between completing before
resume and resuming before completion, plus 800 Mono GC cycles, 300 spin
cycles and 100 additional nanosleep cycles. All seven wait families pass
owner-exit, process-exit, exec and both native kill sequences. The focused
VM uses the regular 180-second guest timeout; teardown and VM poweroff finish.

**MEASURED**, retail-alignment validation (current implementation):

- Orbis host suite: **718 tests OK**, 8 prerequisite skips;
  `/private/tmp/op81-retail-orbis-host.log`.
- Contract host suite: **117 tests OK**;
  `/private/tmp/op81-retail-contract-host.log`.
- Focused ASan/UBSan adapter plus guest build: **2 tests OK**, including
  **18** deterministic adapter cases; `/private/tmp/op81-retail-host.log`.
- Full module cross-compile/link with warnings as errors: PASS;
  `/private/tmp/op81-retail-module.log`.
- Contract/syscall-table regeneration and check: **365 syscalls / 39 structs
  OK**; `/private/tmp/op81-retail-{gen,sysent,contracts}.log`.
  The ABI and generated outputs are unchanged.
- Focused VM: **43 checks PASS**, exit 0, no panic, including 240 exclusive
  wait/duplicate cycles across eight wait families, 800 Mono GC cycles,
  duplicate ownership/error cases, guarded 634, 400 ms nanosleep, native
  teardown and clean VM poweroff. Logs:
  `/private/tmp/op81-retail/{results.txt,console.log}` and
  `/private/tmp/op81-retail-vm.log`.
- `git diff --check`: PASS.

The focused VM verifies the current module SHA-256:
`3d53102b6e7eeec67554538016f2f9e6f6cc23431d95eb729d069a0c1bc9a2f9`.
These checks validate compatibility behavior; they do not assert retail
microsecond timings on a TCG VM or expand the retail context-layout evidence.

**MEASURED**, r97 follow-up validation (current implementation):

- Orbis host suite: **719 tests OK**, 8 prerequisite skips;
  `/private/tmp/op81-r97-orbis-host.log`.
- Contract host suite: **117 tests OK**;
  `/private/tmp/op81-r97-contract-host.log`.
- Actual adapter under ASan/UBSan plus guest/helper cross-build: **2 tests
  OK**, including **22** deterministic adapter cases;
  `/private/tmp/op81-r97-host.log`.
- Export/cleanup host checks: **12 tests OK**, including lossless large
  transport, legacy plaintext, empty/truncated/invalid gzip/base64 and
  ordering before export; `/private/tmp/op81-r97-export-host.log`.
- Complete module cross-compile/link with warnings as errors: PASS;
  `/private/tmp/op81-r97-module.log`.
- Contracts check: **365 syscalls / 39 structs OK**;
  `/private/tmp/op81-r97-contracts.log`. Syscall ABI/generated files unchanged.
- Focused VM: **47 checks PASS**, exit 0, no panic. Includes 1000 evf
  timeout/re-entry/completion races, measured retail errors/context stability,
  all previous wait/GC/lifecycle cases, and forced-pending 632 drained by
  exit, exec and SIGKILL under a native debugger. The real FreeBSD export
  pipeline also transports and reconstructs 4.7 MB of generated trace text
  without loss. `/private/tmp/op81-r97/{results.txt,console.log}` and
  `/private/tmp/op81-r97-vm.log`. VM shutdown completes.
- `git diff --check`: PASS.

The VM verifies the current module SHA-256:
`d2b9cb9d12f0d798eec7b7d40e176267aad60fc9c935f2798179867759bc3124`.

**S24 re-run (supervisor, 2026-10-26, r98-nodraw, opgpu no-draw mode).**
Module commit `fa531de`; gate PASS (311 checks). The run completes and the VM
shuts down. In the final snapshot no ShellUI (`eboot.bin`) thread waits in
`scesusp`; `SceShellUIMain` is runnable (`run`, priority 193, 11 min CPU time
over the run) and the Mono `SGen worker` and `Finalizer` threads sleep in
`ucond` and `usem`. ShellUI gets as far as r97 did (PSM.UI `LoadSync` of
the menu scenes up to `SystemErrorDialog`). ShellCore still reports the
ShellUI freeze (10 freeze, 9 heartbeat lines); with stop-the-world no longer
blocking, that is now op-mol.77's question: what the busy main thread is
waiting for.

## FreeBSD source references (READ)

Pinned stable/15 `03d26200a599`: `sys/kern/subr_trap.c` (AST registration,
user frame and handler order), `sys/sys/proc.h` (third-party AST slots),
`sys/kern/kern_thread.c` (`weed_inhib`, SINGLE_BOUNDARY,
`thread_suspend_check`, OSD/thread reclamation), `sys/kern/subr_syscall.c`
(personality return hook), `sys/amd64/amd64/exception.S` (fast entry and
return), `sys/amd64/amd64/exec_machdep.c` (`get_mcontext`/FPU snapshot),
`sys/amd64/amd64/vm_machdep.c` (`cpu_set_syscall_retval` restart),
`sys/kern/kern_time.c`, `sys/kern/sys_generic.c`, `sys/kern/kern_umtx.c`
(ERESTART translations). Sony-specific non-replayable examples are
`sce_umtx.c` CV_WAIT and `sce_ipmi.c` `ipmi_wait`'s explicit prohibition on
replaying an already delivered method.

Additional r97 references: `sys/kern/subr_sleepqueue.c` (sleep admission and
scheduler-state transitions), `sys/kern/subr_smp.c` (`forward_signal`),
`sys/kern/kern_sig.c:kern_sigsuspend` (pre-wait retval preparation under
PROC_LOCK), `sys/kern/sys_process.c` (PT_SUSPEND/CONTINUE), and
`usr.bin/bintrans/uuencode.c` (native `b64encode -r` framing).
