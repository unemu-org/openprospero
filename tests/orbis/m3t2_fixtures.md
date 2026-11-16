# M3t-2 authored suspend fixtures (packet F)

These are clean-room guest sources and fixture metadata, not runtime evidence.
`m3t2_fixtures.py` is packet H's build/selection interface. H owns changes to
`build.py`, `run.py`, the observer, private capture, timeouts and verdicts.
No kernel/runtime build or VM execution was performed for this packet.

## Build and execution allocation

For each entry in `IMAGES`, use its C stem, assembly extras, and `SUPPORT`.
The raw leg uses `sce_crt.S`/`build_image`; the public leg uses the existing
`build_orbsdk_image` staging path and `PUBLIC_DEFINE`, with the same support and
assembly extras. The public functions are `pthread_suspend_user_context_np`,
`pthread_resume_user_context_np`, and `pthread_get_user_context_np`. They receive
the opaque handle produced by `scePthreadCreate`. The child independently obtains
its raw TID with432. No handle layout, library bytes or addresses are copied.

H must exclude `ASSEMBLY_UNITS` from `build.xlate_static_sources()` (these
assembly files are support units, not executables) and add `BUILD_NAMES` to the
fixture classification in `lint_xlate`. Until H integrates that shared build
plumbing, adding these sources alone is not a complete default image build.

Run raw first, public second, with native calibration before interpreter and
actual compiled execution legs. Select `thread_suspend core` only after the own
fixtures. No-argument `thread_suspend` still runs the full original suite;
`thread_suspend full` is equivalent. The other names in `ORIGINAL_SELECTIONS`
select original assertion groups. `lifecycle` includes owner/fork-while-parked;
`owner` selects just same-process owner exit/duplicate and sleeping-owner cases.
`wait-entry-race` retains precondition-only retries. All original assertion
strings and stress counts are retained, including1000 EVF races. Core emits an
explicit full-suite BLOCKED line; its success does not discharge M3t-3.

## What the guest checks

`xlate_suspend_exact` runs1000 accepted cycles in each of two ES modes. The loop
initializes every GPR; RSP/RBP are the saved assembly frame, and all other GPRs
are symbolic constants. At `sf_exact_inc` and `sf_exact_branch`, defined flags
come from CMP(stop,0) with stop0. At `sf_exact_cmp` they come from INC of the
current frozen heartbeat, with CF0. The oracle checks each boundary exactly;
it does not require equal native/translated PCs or iteration numbers.

The fixture seeds nondefault MXCSR, a populated x87 stack, distinct XMM0–15 and
YMM0–15 values when AVX is available, and an authored latent x87 environment.
Before the measured loop, the target calibrates the environment through one
ordinary blocking syscall and FNSTENV in each measured ES mode. Native wide
XSAVE/restore can change latent pointers and legacy selectors; translated syscall completion
retains those latent fields. This baseline is independent of632/634, is never
reconstructed from a suspend snapshot, and is compared in full after633. ES-set
is installed before calibration, with consistent B/ES/IE bits and authored
nonzero pointers. FNCLEX clears the live pending exception before FLDENV reloads
the complete measured baseline. No authored field is reinjected after calibration;
both modes still require their requested control/ES/IE bits. Named
GPR/FP/environment/base/YMM failure markers supplement the final strict result.
The1000-cycle floor for each mode and all held-state assertions are unchanged.
The runner passes `native-calibration` only to the two native exact legs.
Translated execution additionally requires that the ordinary syscall retained
the authored latent environment; calibration cannot excuse its loss there.
The feature and per-cell calibration markers report this distinction, and H
rejects a translated capture announcing the native-only mode.
It checks stopped heartbeat, guards, duplicate632, EFAULT634, repeated complete
1280-byte snapshots, and post633 progress. Assembly records GPRs/flags/FP/YMM
and FNSTENV before a C prologue, then reads through FS/GS bases. Initial and
cleanup guest signal handlers establish/restore GS; raw165 establishes/restores
FS before returning to any public TLS consumer. Checkpoint must not import FP.

`xlate_suspend_rep` requires30 actual partial REP MOVSB stops: RIP must identify
the REP instruction,0<RCX<size, and RSI/RDI must match the completed prefix.
The copied prefix, repeated634, stopped copy counter, and final entire copy are
checked. A stop at another instruction is a precondition miss; a wrong register
or byte at a selected partial REP boundary is a failure.

`xlate_suspend_wait` runs masked read, sigsuspend, and active-altstack-handler
cases. Named assembly return labels plus RAX and original arguments classify
entry. A stage store or delay never establishes active entry. Read completion
and caught-signal posting occur while held; target/handler progress and all634
bytes must remain frozen. Sigsuspend's634 keeps its original all-blocked mask;
after actual EINTR completion/handler417 the old mask must be restored. The
active handler's current mask and onstack/range are checked, then it returns
normally after633. A second signal posted while held must execute a second
handler only after release. Each active handler rejects null417 (EFAULT) and a
bad-length own frame (EINVAL) before its ordinary trampoline return. Actual417
results/commit discrimination remain external observations.

Native `ownedfp` may be FPU0x20001 or PCB0x20002. The guest predicate permits
both; H must separately require translated canonical PCB0x20002. Native XSAVE/
wide-pointer mode must be calibrated. Cross-representation FP comparisons use
defined payload, not reserved padding. Same-request634 comparisons still use
every byte. YMM-high and latent selectors/environment are continuation evidence,
never invented fields in the opaque634 tail. SSE2 feature output cannot satisfy
an AVX-required cell.

## Controlled race/lifecycle victim

Launch `xlate_suspend_races victim COMMAND_FD IDENTITY_FD` with private inherited
pipes (distinct descriptors>=3). The victim writes two signed little-endian
64-bit IDs: main then target. The driver writes one-byte commands from
`DRIVER_COMMANDS`. Each command except X/T writes one signed64-bit response.
No raw IDs or contexts are printed on stdout.

B arms one blocking read. Only observation of `sf_race_read_after` with RAX3,
the pipe arguments, and an active original GUEST entry establishes readiness
preconditions. C writes one byte; N returns the number of actual guest read
continuations. G reads634 twice, checks frozen full bytes and heartbeat, and
returns-999 for a guest assertion failure. A scenario must fail on-999.

O creates a requester which calls632 and exits; its response is a TID, not an
admission acknowledgment. The driver waits for actual admitted request evidence
before early R, requester interruption, target/native debugger release, or
owner/target termination. J waits for requester retirement and returns its exact
632 result (e.g.0, ECANCELED85, EINTR4); it resets the requester for generation
replacement. Never reinterpret an unexpected result as a successful retry.
T joins a released, nonblocked target. X exits while held and emits no pass.
SIGKILL/STOP and debugger orchestration are native outer-driver operations.
The driver must enforce a deadline and kill/reap the whole owned process on
failure; the4096-command bound is not a wall-clock timeout.

For `xlate_suspend_races internal-target COMMAND_FD IDENTITY_FD`, the fixture
first writes its own signed64-bit TID, then reads one signed64-bit candidate
from the command pipe. H must identify a live internal/prepared/revoked native
thread in that same process after launch. All three raw APIs must return ESRCH.
This branch deliberately uses raw APIs: an internal thread has no public handle.

The victim's loop blocks all guest signals and can run with guest_signals0/count0.
Use it for independent suspend notifications, unlike exact/wait fixtures which
deliberately require real guest handlers. `DRIVER_SCENARIOS` names required
request/token/entry/return/lifetime cases. H/K/N/R/U must supply deterministic
rendezvous at the actual boundary. The guest cannot force a host callback or
compiler guard with a stdout marker. Missing rendezvous, actual normal-PC host
return, or executed-tier proof stays NOT EXERCISED. The victim alone does not
prove those cases, nor guest fork while parked.

## Evidence and handoff limits

Markers are `M3T2 1 suspend CELL PHASE` or `M3T2 1 original CELL PHASE`.
`parse_marker` checks names and syntax only. A `return417` marker is intent,
and a pass marker is a guest assertion. H must correlate request, registration,
owner/target, epoch, readiness source, checkpoint, successful host return, actual
634, CpuState, guards, continuation, and actual executed tier without trace loss.
Required three-object proof is K's frozen snapshot plus actual634, acknowledged
runtime CpuState, and post633 continuation/memory. No stdout timing manufactures
causality. Latency capture/distributions belong to H/V; the1000-cycle exact
fixtures supply samples, not a reported timing result.

Successful and rejected417 need K/R/H's independent observations; controlled
callback/guard overlap and lifecycle generation races also need N/U stimuli. Full
fork/exec/debugger suite acceptance remains blocked by M3t-3. This packet neither
enables decoder routes nor changes the runtime, observer, pins or base kernel.

Host verification: `PATH=<Python3.14-bin>:$PATH PYTHONDONTWRITEBYTECODE=1 python3
-m unittest test_m3t2_fixtures test_thread_suspend` from `tests/orbis`. It executes
the real fixture predicates/selection with corrupt inputs and controlled syscall
results, compiles raw/public sources in syntax-only mode, and parses assembly
without producing guest images. The existing suspend tests additionally exercise
the production native adapter and original wait-admission helper. No portable
Rust files are changed by F.


Cycle4 observation allocation: `thread_suspend core` runs a bounded companion
first (4 iterations per stress case/wait family), then the unchanged full-count
core suite. The private observer retains full causal rows only for the
companion and per-case/outcome kernel aggregations for full stress. Actual
completed-loop counters are checked against every original stress requirement;
no original assertion or full-suite count is waived. See
[m3t2/README.md](m3t2/README.md#original-suite-bounded-companion-and-full-stress)
for the v2 transport, consistency checks and fatal drop policy. Full/lifecycle
selection still retains its original behavior and M3t-3 dependency.
